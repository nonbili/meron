package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"slices"
	"sync"
	"time"
)

// Reminders of the user's tasks and events are planned by the core, in the
// user's store. The gateway keeps when each user's next is due, has a worker
// of theirs claim what is, and hands it to whoever can show it: devices and
// browsers registered for pushes (push.go), and open apps that say they show
// reminders (/api/events?reminders=1). With neither, nothing is claimed: what
// falls due waits a day for one, as in the desktop app's web version.
//
// An app that is asleep, or off its network, has a stream that looks open for a
// while yet: each reminder sent on one has an id, which the app names as it
// opens its next (Last-Event-ID) to be sent those since.
//
// Nothing is kept on disk: as the gateway starts, or an app opens, a worker
// is asked.

const (
	// remindersDue is the worker's command (meron-core/src/reminders.rs,
	// take_due), never a client's: it claims the reminders due and says when
	// the next is.
	remindersDue = "worker.reminders"
	// reminderEvent is what apps get for each, in a worker event's shape.
	reminderEvent = "reminder.due"
	// remindersStill is the worker's command that says which of some reminders
	// sent before still stand.
	remindersStill = "worker.remindersStill"
	// stillWait is how long it may take to: the app's events wait for it.
	stillWait = 20 * time.Second
	// remindersCheck is how often a user's plan is asked for again with
	// nothing due sooner: it covers a month.
	remindersCheck = 12 * time.Hour
	// remindersSettle is how long after a change to a user's tasks, events or
	// settings their plan is asked for: a burst of them is one, and an app
	// just opened listens by then.
	remindersSettle = 2 * time.Second
	// maxRemindersAsked bounds how many users' workers are asked at once: at
	// nine in the morning, or as the gateway starts, it is everyone's.
	maxRemindersAsked = 4
	// maxReminderText bounds a title or a place, for a push to carry both.
	maxReminderText = 300
	// remindersKept is how long, and maxRemindersKept how many of a user's, the
	// reminders sent are kept for a stream that dropped with them.
	remindersKept    = 24 * time.Hour
	maxRemindersKept = 64
)

// Reminders keeps whose reminders are shown, and when each is to be asked for.
type Reminders struct {
	mu     sync.Mutex
	byUser map[string]*reminderState
	// wake has the scheduler look again; turns are maxRemindersAsked.
	wake  chan struct{}
	turns chan struct{}
	// settle is remindersSettle; shorter in tests.
	settle time.Duration
	// sent are each user's sent lately, and lastID the last one's id.
	sent   map[string][]sentReminder
	lastID int64
}

// sentReminder is an event sent to a user's streams.
type sentReminder struct {
	// id is when it was, in Unix nanoseconds, so that ids grow across
	// restarts too.
	id int64
	// key is the reminder's.
	key  string
	line []byte
}

type reminderState struct {
	// at is when the user's worker is to be asked next.
	at time.Time
	// busy is set while it is; changed, if something changed meanwhile.
	busy, changed bool
	failures      int
	// showing counts each session's open apps that show reminders.
	showing map[*Session]int
}

func newReminders() *Reminders {
	return &Reminders{
		byUser: map[string]*reminderState{},
		wake:   make(chan struct{}, 1),
		turns:  make(chan struct{}, maxRemindersAsked),
		settle: remindersSettle,
		sent:   map[string][]sentReminder{},
	}
}

// send has publish send line, an event, to user's streams, with its id, and
// keeps it for those that miss it.
func (r *Reminders) send(user, key string, line []byte, publish func(user string, line []byte)) {
	r.mu.Lock()
	defer r.mu.Unlock()
	now := time.Now()
	r.lastID = max(now.UnixNano(), r.lastID+1)
	// The stream's id field follows its data on a line of its own.
	line = fmt.Appendf(line, "\nid: %d", r.lastID)
	r.sent[user] = append(r.sent[user], sentReminder{r.lastID, key, line})
	old := now.Add(-remindersKept).UnixNano()
	for user, sent := range r.sent {
		sent = slices.DeleteFunc(sent, func(s sentReminder) bool { return s.id < old })
		if len(sent) == 0 {
			delete(r.sent, user)
			continue
		}
		r.sent[user] = sent[max(0, len(sent)-maxRemindersKept):]
	}
	// With the lock held: a stream opening hears it or missed it, never both.
	publish(user, line)
}

// missed are the events sent to user's streams since the one named last, by an
// app whose stream dropped, and the id its new stream starts from; none for
// an app just opened, which names none. subscribe opens the new stream: those
// sent from then on are heard there.
func (r *Reminders) missed(user string, last int64, subscribe func()) (at int64, missed []sentReminder) {
	r.mu.Lock()
	defer r.mu.Unlock()
	subscribe()
	if last <= 0 {
		return max(time.Now().UnixNano(), r.lastID), nil
	}
	last = max(last, time.Now().Add(-remindersKept).UnixNano())
	for _, sent := range r.sent[user] {
		if sent.id > last {
			missed = append(missed, sent)
		}
	}
	return last, missed
}

// stillDue are the missed reminders of session's user that still stand, as
// their worker says: not of a task done since, or an event that is over. All,
// if it can't say.
func (s *Server) stillDue(session *Session, missed []sentReminder) []sentReminder {
	keys := make([]string, len(missed))
	for i, sent := range missed {
		keys[i] = sent.key
	}
	params, _ := json.Marshal(map[string]any{"keys": keys})
	ctx, cancel := context.WithTimeout(context.Background(), stillWait)
	defer cancel()
	raw, err := s.pool.Call(ctx, session, remindersStill, params)
	var answer struct {
		Keys *[]string `json:"keys"`
	}
	if err == nil {
		err = json.Unmarshal(raw, &answer)
	}
	if err != nil || answer.Keys == nil {
		if err != nil && !errors.Is(err, errSignedOut) {
			log.Printf("reminders of %s: %v; sending those missed again unchecked", shortUser(session.User), err)
		}
		return missed
	}
	return slices.DeleteFunc(missed, func(sent sentReminder) bool { return !slices.Contains(*answer.Keys, sent.key) })
}

func (r *Reminders) nudge() {
	select {
	case r.wake <- struct{}{}:
	default:
	}
}

// state is user's, made if there is none. Called with r.mu held.
func (r *Reminders) state(user string) *reminderState {
	state := r.byUser[user]
	if state == nil {
		state = &reminderState{showing: map[*Session]int{}}
		r.byUser[user] = state
	}
	return state
}

// ask has user's worker asked soon.
func (r *Reminders) ask(user string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	state := r.state(user)
	state.failures = 0
	if state.busy {
		state.changed = true
		return
	}
	at := time.Now().Add(r.settle)
	if state.at.IsZero() || at.Before(state.at) {
		state.at = at
	}
	r.nudge()
}

// attach counts an open app of s that shows reminders; the returned func
// counts it closed.
func (r *Reminders) attach(s *Session) (detach func()) {
	r.mu.Lock()
	r.state(s.User).showing[s]++
	r.mu.Unlock()
	r.ask(s.User)
	return func() {
		r.mu.Lock()
		defer r.mu.Unlock()
		state := r.byUser[s.User]
		if state == nil {
			return
		}
		if state.showing[s]--; state.showing[s] <= 0 {
			delete(state.showing, s)
		}
	}
}

// session is one of user's sessions with an app open that shows reminders,
// nil with none.
func (r *Reminders) session(user string) *Session {
	r.mu.Lock()
	defer r.mu.Unlock()
	state := r.byUser[user]
	if state == nil {
		return nil
	}
	for s := range state.showing {
		select {
		case <-s.Ended():
		default:
			return s
		}
	}
	return nil
}

// next is when the scheduler has something to do at the latest, and the users
// whose workers are to be asked now, marked as being asked.
func (r *Reminders) next(now time.Time) (wait time.Duration, due []string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	// Bounded, for a clock set anew or a machine that was suspended.
	wait = time.Minute
	for user, state := range r.byUser {
		if state.busy {
			continue
		}
		if !state.at.After(now) {
			state.busy = true
			due = append(due, user)
			continue
		}
		wait = min(wait, state.at.Sub(now))
	}
	return wait, due
}

// asked takes up when user's next reminder is due, nil for none.
func (r *Reminders) asked(user string, next *int64) {
	r.mu.Lock()
	defer r.mu.Unlock()
	defer r.nudge()
	state := r.byUser[user]
	if state == nil {
		return
	}
	now := time.Now()
	at := now.Add(remindersCheck)
	if next != nil {
		if due := time.Unix(*next, 0); due.Before(at) {
			at = due
		}
	}
	// Never again at once, whatever the worker says.
	soonest := now.Add(r.settle)
	if state.changed || at.Before(soonest) {
		at = soonest
	}
	state.at, state.busy, state.changed, state.failures = at, false, false, 0
}

// failed has user's worker asked again later.
func (r *Reminders) failed(user string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	defer r.nudge()
	if state := r.byUser[user]; state != nil {
		state.busy, state.changed = false, false
		state.at = time.Now().Add(outboxRetry(state.failures))
		state.failures++
	}
}

// unseen forgets user, with nowhere to show their reminders, unless an app
// of theirs opened meanwhile.
func (r *Reminders) unseen(user string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	state := r.byUser[user]
	if state == nil {
		return
	}
	if state.changed {
		state.busy, state.changed = false, false
		state.at = time.Now().Add(r.settle)
		r.nudge()
		return
	}
	if len(state.showing) == 0 {
		delete(r.byUser, user)
		return
	}
	// Sessions that ended, whose apps are about to go.
	state.busy = false
	state.at = time.Now().Add(remindersCheck)
}

// runReminders shows reminders as they fall due, until ctx ends.
func (s *Server) runReminders(ctx context.Context) {
	if s.pushes != nil {
		for _, user := range s.pushes.users() {
			s.remindersChanged(user)
		}
	}
	for {
		wait, due := s.reminders.next(time.Now())
		for _, user := range due {
			go func() {
				select {
				case s.reminders.turns <- struct{}{}:
				case <-ctx.Done():
					return
				}
				defer func() { <-s.reminders.turns }()
				s.remind(user)
			}()
		}
		timer := time.NewTimer(wait)
		select {
		case <-ctx.Done():
			timer.Stop()
			return
		case <-s.reminders.wake:
			timer.Stop()
		case <-timer.C:
		}
	}
}

// remindersChanged has user's reminders asked for again, after something that
// may move them, if there is somewhere to show them.
func (s *Server) remindersChanged(user string) {
	if s.reminderSession(user) != nil {
		s.reminders.ask(user)
	}
}

// reminderSession is what user's worker is asked for reminders as: an open app
// of theirs that shows them, or the background's with a device to push them
// to; nil with neither.
func (s *Server) reminderSession(user string) *Session {
	if session := s.reminders.session(user); session != nil {
		return session
	}
	if s.pusher == nil || !s.pushes.reminds(user) || !s.background.has(user) {
		return nil
	}
	return &Session{User: user, Credentials: s.background.credentials(user), ended: s.neverEnded}
}

// reminder is one due, as the core has it (meron-core/src/reminders.rs).
type reminder struct {
	// Key names it: an app shows one of a key at a time, however it hears.
	Key string `json:"key"`
	// Kind is "calendar" or "tasks".
	Kind  string `json:"kind"`
	Title string `json:"title"`
	// Body is an event's place.
	Body string `json:"body"`
	At   int64  `json:"at"`
	// ThreadID is the mail a task was made from, which its click opens.
	ThreadID string `json:"thread_id,omitempty"`
}

// remind has user's worker claim the reminders due, shows them, and notes
// when the next is.
func (s *Server) remind(user string) {
	session := s.reminderSession(user)
	if session == nil {
		s.reminders.unseen(user)
		return
	}
	due, next, err := s.dueReminders(session)
	if err != nil {
		if !errors.Is(err, errBusy) && !errors.Is(err, errSignedOut) {
			log.Printf("reminders of %s: %v; trying again", shortUser(user), err)
		}
		s.reminders.failed(user)
		return
	}
	s.reminders.asked(user, next)
	for _, r := range due {
		r.Title, r.Body = truncateRunes(r.Title, maxReminderText), truncateRunes(r.Body, maxReminderText)
		detail, err := json.Marshal(r)
		if err != nil {
			continue
		}
		line, _ := json.Marshal(map[string]any{"event": reminderEvent, "detail": json.RawMessage(detail)})
		s.reminders.send(user, r.Key, line, s.events.publish)
		if s.pusher != nil && s.pushes.reminds(user) {
			go s.pushEvent(user, reminderEvent, detail, func(reg pushRegistration) bool { return reg.Reminders })
		}
	}
}

func (s *Server) dueReminders(session *Session) ([]reminder, *int64, error) {
	ctx, cancel := context.WithTimeout(context.Background(), callTimeout(remindersDue))
	defer cancel()
	raw, err := s.pool.Call(ctx, session, remindersDue, nil)
	if err != nil {
		return nil, nil, err
	}
	var answer struct {
		Due  []reminder `json:"due"`
		Next *int64     `json:"next"`
	}
	if err := json.Unmarshal(raw, &answer); err != nil {
		return nil, nil, fmt.Errorf("%s: %w", remindersDue, err)
	}
	return answer.Due, answer.Next, nil
}

// movesReminders reports whether a worker's event, or its end of a sync, may
// have changed its user's reminders. A sync says nothing of the invitations it
// put in the calendar.
func movesReminders(event string) bool {
	switch event {
	case "tasks.changed", "calendar.changed", "mail.synced", "mail.newMessages":
		return true
	}
	return false
}

// reminderPrefs are the settings that move reminders: how long before an
// event its alert comes, and whether this device's events alert at all.
var reminderPrefs = map[string]bool{
	"reminder_lead_minutes":  true,
	"reminder_all_day_days":  true,
	"local_calendar_enabled": true,
}
