package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log"
	"maps"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"time"
)

// Mail to send later waits in the user's store, which only their worker
// reads, and workers come and go: so the gateway keeps when each user's
// outbox is due next, and has a worker of theirs send what is due then,
// whether or not a session of theirs is around, with the credentials it keeps
// for background work (background.go). Those are kept from before the first
// message is queued until the last has gone, signed out or not.
//
// The time is noted before the worker is asked to queue a message, and asked
// of the worker once it has: cut short in between, the gateway asks a worker
// too early, never too late or not at all.

// schedules are the commands that leave a message waiting to be sent, taken
// only where the gateway may work for the user in the background.
var schedules = map[string]bool{
	"scheduled.create":     true,
	"scheduled.reschedule": true,
	"scheduled.sendNow":    true,
}

// mailsGuests are the commands that leave mail to an event's guests waiting
// to be sent, when it has any the app invites itself: only their answer says
// (`mailed`).
var mailsGuests = map[string]bool{
	"calendar.create":  true,
	"calendar.update":  true,
	"calendar.delete":  true,
	"calendar.restore": true,
}

// changesOutbox reports whether method may change when the outbox is due.
func changesOutbox(method string) bool {
	return schedules[method] || method == "scheduled.cancel" || method == "scheduled.dismiss"
}

const (
	// outboxRun and outboxNext are the worker's commands for the outbox
	// (meron-core/src/sidecar/dispatch/scheduled.rs), never a client's: to
	// send the message due first, and to say when the next is.
	outboxRun  = "worker.outboxRun"
	outboxNext = "worker.outboxNext"
	// outboxCheck bounds how long the scheduler sleeps, so that a clock set
	// anew, or a machine that was suspended, delays no mail for long.
	outboxCheck = time.Minute
	// outboxPause is the least time between two messages of one user's.
	outboxPause = time.Second
	// outboxUnsure is how long a change a worker didn't answer in time is
	// taken to be under way.
	outboxUnsure = 10 * time.Minute
)

// outboxRetry is how long until an outbox is tended again after the nth
// failure in a row to (a full pool, a worker that doesn't start).
func outboxRetry(failures int) time.Duration {
	return min(30*time.Second<<min(failures, 5), 15*time.Minute)
}

// Outbox keeps when each user's mail is due, in memory and in
// users/<id>/outbox.json, sealed under the record key for a purpose of its
// own (outbox:<id>).
type Outbox struct {
	data string
	keys *Keys
	mu   sync.Mutex
	// byUser has the users with mail waiting, or about to have.
	byUser map[string]*outboxState
	// wake has the scheduler look again.
	wake chan struct{}
}

type outboxState struct {
	// due is when the outbox is to be tended next, in Unix seconds.
	due int64
	// changes counts the requests to change the outbox begun and ended, and
	// open those under way: what a worker said before one is out of date.
	changes uint64
	open    int
	// unsure is until when a change the worker never answered may still be
	// under way there, unseen in what it says.
	unsure time.Time
	// busy is set while the outbox is tended.
	busy bool
	// idle is set while there are no credentials to send with: until the
	// user signs in.
	idle bool
	// failures in a row to tend it, and when to try again.
	failures int
	after    time.Time
}

// outboxFile is outbox.json, opened.
type outboxFile struct {
	Due int64 `json:"due"`
}

func newOutbox(data string, keys *Keys) *Outbox {
	return &Outbox{data: data, keys: keys, byUser: map[string]*outboxState{}, wake: make(chan struct{}, 1)}
}

func (o *Outbox) path(user string) string {
	return filepath.Join(profileDir(o.data, user), "outbox.json")
}

// load reads whose outboxes have mail, as the gateway starts. One whose file
// can't be read is due at once: its worker knows better.
func (o *Outbox) load() error {
	paths, err := userFiles(o.data, "outbox.json")
	if err != nil {
		return err
	}
	o.mu.Lock()
	defer o.mu.Unlock()
	for _, path := range paths {
		user := filepath.Base(filepath.Dir(path))
		var file outboxFile
		sealed, err := os.ReadFile(path)
		if err == nil {
			var plain []byte
			if plain, err = o.keys.open(sealed, "outbox:"+user); err == nil {
				err = json.Unmarshal(plain, &file)
			}
		}
		if err != nil {
			log.Printf("outbox of %s: %v; asking its worker", shortUser(user), err)
			file = outboxFile{}
		}
		o.byUser[user] = &outboxState{due: file.Due}
	}
	return nil
}

// save writes when user's outbox is due. Called with o.mu held.
func (o *Outbox) save(user string, due int64) error {
	plain, err := json.Marshal(outboxFile{Due: due})
	if err != nil {
		return err
	}
	sealed, err := o.keys.seal(plain, "outbox:"+user)
	if err != nil {
		return err
	}
	return writeFileAtomic(o.path(user), sealed)
}

func (o *Outbox) nudge() {
	select {
	case o.wake <- struct{}{}:
	default:
	}
}

// users are the users with mail waiting.
func (o *Outbox) users() []string {
	o.mu.Lock()
	defer o.mu.Unlock()
	return slices.Sorted(maps.Keys(o.byUser))
}

// has reports whether user's outbox has mail waiting, or is about to.
func (o *Outbox) has(user string) bool {
	if o == nil {
		return false
	}
	o.mu.Lock()
	defer o.mu.Unlock()
	return o.byUser[user] != nil
}

// begin notes that a message of user's is about to wait until due, before
// it does.
func (o *Outbox) begin(user string, due int64) error {
	o.mu.Lock()
	defer o.mu.Unlock()
	state, known := o.byUser[user]
	if !known {
		state = &outboxState{due: due}
	}
	due = min(due, state.due)
	if !known || due != state.due {
		if err := o.save(user, due); err != nil {
			return err
		}
	}
	state.due = due
	state.changes++
	state.open++
	state.idle = false
	o.byUser[user] = state
	return nil
}

// end is a change begun having ended, well or not; unanswered, the worker may
// be at it still.
func (o *Outbox) end(user string, unanswered bool) {
	o.mu.Lock()
	defer o.mu.Unlock()
	if state := o.byUser[user]; state != nil {
		state.changes++
		state.open--
		if unanswered {
			state.unsure = time.Now().Add(outboxUnsure)
		}
	}
}

// revive has user's outbox tended again, as they signed in with credentials
// to send with.
func (o *Outbox) revive(user string) {
	o.mu.Lock()
	defer o.mu.Unlock()
	if state := o.byUser[user]; state != nil {
		state.idle, state.failures, state.after = false, 0, time.Time{}
		o.nudge()
	}
}

// next is when the scheduler has something to do at the latest, and whose
// outboxes are to be tended now.
func (o *Outbox) next(now time.Time) (wait time.Duration, due []string) {
	o.mu.Lock()
	defer o.mu.Unlock()
	wait = outboxCheck
	for user, state := range o.byUser {
		if state.busy || state.idle || state.open > 0 {
			// Tended already, once they sign in, or as the change ends.
			continue
		}
		at := time.Unix(state.due, 0)
		if state.after.After(at) {
			at = state.after
		}
		if !at.After(now) {
			due = append(due, user)
			continue
		}
		wait = min(wait, at.Sub(now))
	}
	return wait, due
}

// tend marks user's outbox as being tended, and returns whether mail is due
// in it and how often it has changed, for settle; false if it has none.
func (o *Outbox) tend(user string, now time.Time) (due bool, changes uint64, ok bool) {
	o.mu.Lock()
	defer o.mu.Unlock()
	state := o.byUser[user]
	if state == nil {
		return false, 0, false
	}
	state.busy = true
	return state.due <= now.Unix(), state.changes, true
}

// settle takes up what a worker said of user's outbox: when it is due next,
// nil for never. What it said before a change since is left for the tending
// after that change. It reports whether nothing waits any more.
func (o *Outbox) settle(user string, changes uint64, next *int64) (empty bool, err error) {
	o.mu.Lock()
	defer o.mu.Unlock()
	defer o.nudge()
	state := o.byUser[user]
	if state == nil {
		return true, nil
	}
	state.busy = false
	// A moment between two messages, and between tries should the time not be
	// saved below: never a loop as fast as it goes.
	state.failures, state.after = 0, time.Now().Add(outboxPause)
	if state.open > 0 || state.changes != changes {
		return false, nil
	}
	if time.Now().Before(state.unsure) {
		// Asked again until it is sure to say all there is.
		if soon := time.Now().Add(outboxCheck).Unix(); next == nil || *next > soon {
			next = &soon
		}
	}
	if next == nil {
		if err := os.Remove(o.path(user)); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return false, err
		}
		delete(o.byUser, user)
		return true, nil
	}
	if *next == state.due {
		return false, nil
	}
	if err := o.save(user, *next); err != nil {
		return false, err
	}
	state.due = *next
	return false, nil
}

// failed has user's outbox tended again later; idle, once they sign in.
func (o *Outbox) failed(user string, idle bool) {
	o.mu.Lock()
	defer o.mu.Unlock()
	if state := o.byUser[user]; state != nil {
		state.busy = false
		state.idle = idle
		state.after = time.Now().Add(outboxRetry(state.failures))
		state.failures++
	}
	o.nudge()
}

// runOutbox has workers send the mail that is due, until ctx ends.
func (s *Server) runOutbox(ctx context.Context) {
	if s.outbox == nil || !s.cfg.Background {
		return
	}
	for {
		wait, due := s.outbox.next(time.Now())
		for _, user := range due {
			s.tendOutbox(user)
		}
		if len(due) > 0 {
			// Each is busy by the time it is looked at again, or done.
			wait = time.Second
		}
		timer := time.NewTimer(wait)
		select {
		case <-ctx.Done():
			timer.Stop()
			return
		case <-s.outbox.wake:
			timer.Stop()
		case <-timer.C:
		}
	}
}

// tendOutbox has user's worker send the message due first, if one is, and
// say when the next is: one at a time for a user, in the background.
func (s *Server) tendOutbox(user string) {
	s.syncs.run("outbox\x00"+user, func() { s.tendOutboxOnce(user) })
}

func (s *Server) tendOutboxOnce(user string) {
	due, changes, ok := s.outbox.tend(user, time.Now())
	if !ok {
		return
	}
	allowed, err := s.users.backgroundAllowed(user, s.cfg.Background)
	if err == nil && (!allowed || !s.background.has(user)) {
		// Nothing to send with, till they sign in.
		s.outbox.failed(user, true)
		return
	}
	var next *int64
	if err == nil {
		next, err = s.askOutbox(user, due)
	}
	if err != nil {
		log.Printf("outbox of %s: %v; trying again", shortUser(user), err)
		s.outbox.failed(user, false)
		return
	}
	lock := s.lifecycle(user)
	lock.Lock()
	defer lock.Unlock()
	empty, err := s.outbox.settle(user, changes, next)
	if err != nil {
		log.Printf("outbox of %s: %v", shortUser(user), err)
	}
	if empty && !s.pushes.has(user) {
		s.endBackground(user)
	}
}

// askOutbox has user's worker send the message due first, if send, and
// returns when the next is due, nil for never.
func (s *Server) askOutbox(user string, send bool) (*int64, error) {
	method := outboxNext
	if send {
		method = outboxRun
		delivered, err := s.pool.takeDelivery(context.Background(), user)
		if err != nil {
			return nil, err
		}
		defer delivered()
	}
	ctx, cancel := context.WithTimeout(context.Background(), callTimeout(method))
	defer cancel()
	session := &Session{User: user, Credentials: s.background.credentials(user), ended: s.neverEnded}
	raw, err := s.pool.Call(ctx, session, method, nil)
	if err != nil {
		return nil, err
	}
	var answer struct {
		Next json.RawMessage `json:"next"`
	}
	// Its absence isn't an empty outbox: only a null says that.
	if err := json.Unmarshal(raw, &answer); err != nil || len(answer.Next) == 0 {
		return nil, fmt.Errorf("%s: unexpected answer", method)
	}
	var next *int64
	if err := json.Unmarshal(answer.Next, &next); err != nil {
		return nil, fmt.Errorf("%s: %w", method, err)
	}
	return next, nil
}

// errNoBackgroundWork refuses to keep mail for a user the gateway may not
// work for in the background.
var errNoBackgroundWork = &userError{"sending later is off on this server"}

// errNoGuestMail refuses to invite anyone from where nothing could send it.
var errNoGuestMail = &userError{"this server can't send invitations or changes to an event's participants for this calendar, as its background work is off"}

// invitesByMail reports whether a calendar request may leave mail to an
// event's guests: it invites someone, or changes, deletes or brings back an
// event whose guests were invited, and it is the app that mails them rather
// than the calendar's own server.
func (s *Server) invitesByMail(ctx context.Context, session *Session, params json.RawMessage) bool {
	var request struct {
		EventID  string            `json:"event_id"`
		Calendar string            `json:"calendar"`
		SendFrom string            `json:"send_from"`
		Guests   []json.RawMessage `json:"guests"`
		Restore  struct {
			CancelledBy string `json:"cancelled_by"`
		} `json:"restore"`
	}
	// One that can't be read the core answers.
	if json.Unmarshal(params, &request) != nil {
		return false
	}
	// Its guests were told it is off, or were about to be.
	if request.Restore.CancelledBy != "" {
		return true
	}
	if len(request.Guests) == 0 && request.EventID == "" {
		return false
	}
	ask, err := json.Marshal(map[string]string{
		"event_id": request.EventID, "calendar": request.Calendar, "send_from": request.SendFrom,
	})
	if err != nil {
		return false
	}
	raw, err := s.pool.Call(ctx, session, "calendar.guestSender", ask)
	if err != nil {
		// Nobody could invite them: the core says why.
		return false
	}
	var sender struct {
		Server  bool `json:"server"`
		Invited bool `json:"invited"`
	}
	if json.Unmarshal(raw, &sender) != nil {
		return false
	}
	return sender.Invited || len(request.Guests) > 0 && !sender.Server
}

// beginGuestMail readies the gateway to mail an event's guests before the
// event is saved (beginSchedule): all such mail is sent in the background.
func (s *Server) beginGuestMail(ctx context.Context, session *Session) error {
	err := s.beginSchedule(ctx, session, nil)
	if errors.Is(err, errNoBackgroundWork) {
		return errNoGuestMail
	}
	return err
}

// mailGuests has the mail a calendar command left for an event's guests sent
// where none was expected (invitesByMail), if its answer says it left any, or
// none came and it may have: the event changed in between, say.
func (s *Server) mailGuests(ctx context.Context, session *Session, result json.RawMessage, unanswered bool) {
	var answer struct {
		Mailed int `json:"mailed"`
	}
	_ = json.Unmarshal(result, &answer)
	if s.outbox == nil || answer.Mailed == 0 && !unanswered {
		return
	}
	if err := s.beginSchedule(ctx, session, nil); err != nil {
		log.Printf("outbox of %s: mail to guests waits: %v", shortUser(session.User), err)
		return
	}
	s.endSchedule(session.User, unanswered)
}

// beginSchedule readies the gateway to send a message session's user is
// about to leave in their outbox, with method's params: their credentials are
// kept and the time is noted. The caller ends it (endSchedule) once the
// worker answered.
func (s *Server) beginSchedule(ctx context.Context, session *Session, params json.RawMessage) error {
	if s.outbox == nil {
		return errNoBackgroundWork
	}
	if allowed, err := s.users.backgroundAllowed(session.User, s.cfg.Background); err != nil {
		return err
	} else if !allowed {
		return errNoBackgroundWork
	}
	var request struct {
		SendAt int64 `json:"send_at"`
	}
	// One that can't be read the core refuses; due at once, it is asked.
	_ = json.Unmarshal(params, &request)

	lock := s.lifecycle(session.User)
	lock.Lock()
	defer lock.Unlock()
	select {
	case <-session.Ended():
		return errSignedOut
	default:
	}
	if err := s.checkSignInPassword(ctx, session); err != nil {
		return err
	}
	changed, err := s.keepBackground(ctx, session)
	if err != nil {
		return err
	}
	if err := s.outbox.begin(session.User, request.SendAt); err != nil {
		if !s.needsBackground(session.User) {
			s.endBackground(session.User)
		}
		return err
	}
	if changed && s.pushes.has(session.User) {
		s.pool.Stop(session.User)
		s.watchers.reload(session.User)
	}
	return nil
}

// endSchedule ends what beginSchedule began, and asks the worker when the
// outbox is due now; unanswered, it may still be at the change.
func (s *Server) endSchedule(user string, unanswered bool) {
	s.outbox.end(user, unanswered)
	s.tendOutbox(user)
}

// needsBackground reports whether the gateway has work to do for user while
// none of their sessions is around: pushes, or mail to send later.
func (s *Server) needsBackground(user string) bool {
	return s.pushes.has(user) || s.outbox.has(user)
}

// scheduleError answers a request to keep mail that beginSchedule refused.
func scheduleError(w http.ResponseWriter, user string, err error) {
	var refused *userError
	switch {
	case errors.As(err, &refused):
		apiError(w, http.StatusForbidden, refused.Error())
	case errors.Is(err, errSignedOut):
		apiError(w, http.StatusUnauthorized, "signed out")
	default:
		log.Printf("outbox of %s: %v", shortUser(user), err)
		apiError(w, http.StatusBadGateway, "the message can't be kept to send later right now: try again")
	}
}
