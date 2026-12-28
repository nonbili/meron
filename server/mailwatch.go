package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"strings"
	"sync"
	"time"
)

// Workers watch no folder, so the gateway does it for them: while a page of
// a session is open (its event stream), one IMAP connection per mail account
// of the session idles on INBOX, and when messages arrive or go the page is
// told (gateway.mailChanged) to sync that account. The page still polls each
// minute, so a mail server without IDLE, or a watcher that can't connect,
// only makes new mail slower. A user with devices to push new mail to is
// watched all the time (keep), with the secrets the gateway keeps for
// background work when no session of theirs is around.

const (
	// watchGrace keeps a watcher through a page reload, when the stream
	// closes and opens again.
	watchGrace = 30 * time.Second
	// idleRenew ends IDLE and starts it again before servers drop it (RFC
	// 2177 asks clients to within 29 minutes).
	idleRenew = 25 * time.Minute
	// changeQuiet gathers a burst of changes into one event.
	changeQuiet = 2 * time.Second
	// watchRetryMin and watchRetryMax bound the wait before reconnecting.
	watchRetryMin = 5 * time.Second
	watchRetryMax = 5 * time.Minute
	// watchHealthy is how long a connection must last for the next failure
	// to retry from watchRetryMin again.
	watchHealthy = time.Minute
	// maxAccountWatches is how many of one session's accounts are watched.
	maxAccountWatches = 5
)

// mailChangedEvent is what the page gets, in a worker event's shape.
const mailChangedEvent = "gateway.mailChanged"

// Watchers runs a watch for every user with a page open, in any of their
// sessions: one connection per account, however many sessions and pages.
type Watchers struct {
	mu      sync.Mutex
	max     int
	running int
	// grace is watchGrace; renew is idleRenew. Shorter in tests.
	grace, renew time.Duration
	byUser       map[string]*watch
	// sharedBy is the watch that has the connection to each shared mailbox:
	// one is enough for everyone in it, who are all told of its changes.
	sharedBy map[string]*watch
	publish  func(user string, line []byte)
	// rejected is told of a session whose password the mail server turned
	// down, to end it: the mailbox's password changed, or it was closed.
	rejected func(s *Session)
	// changed is told of a change in the INBOX of user's account; nil
	// publishes it to the user's pages.
	changed func(user, account string)
	// background gives the secrets kept for user's background work, which a
	// kept watch signs in with when no session of theirs is around.
	background func(user string) Credentials
	// connected is told of each connection that starts idling on the INBOX
	// of user's account: what arrived while none was is still to be synced.
	connected func(user, account string)
	// signInRefused is told of a user whose kept password for the mailbox
	// they sign in with, refused, the mail server refused.
	signInRefused func(user string, refused json.RawMessage)
	// dial signs in to an account's IMAP server; replaced in tests.
	dial func(ctx context.Context, server Endpoint, user string, secret imapSecret) (imapConn, error)
	// accessToken is a fresh access token for user's OAuth mailbox, and who
	// it signs in as, from the user's worker, started if need be with creds,
	// ending with s (nil: never); nil watches no OAuth mailbox.
	accessToken func(ctx context.Context, user string, s *Session, creds Credentials, account string) (login, token string, err error)
	// accounts is a user's mail accounts as their record has them now; nil
	// takes the session's.
	accounts func(user string) ([]MailAccount, error)
	// stopped closes once the gateway shuts down.
	stopped chan struct{}
	once    sync.Once
	all     sync.WaitGroup
}

// watch is one user's: the open pages of each of their sessions, and the
// cancel of their accounts' connections.
type watch struct {
	user string
	// sessions counts each session's open pages; a session stays, with 0,
	// until it ends.
	sessions map[*Session]int
	linger   *time.Timer
	// cancel stops the connections of generation gen; reload starts the
	// next generation's on the user's accounts as they are now.
	cancel context.CancelFunc
	gen    int
	// over closes once the watch ends.
	over chan struct{}
	// accounts is how many connections it counts against max; ended, once
	// end has taken them all back.
	accounts int
	ended    bool
	// kept: the user has devices to push new mail to, so the watch goes on
	// with no session or page.
	kept bool
	// ctx is generation gen's; live, its accounts with a connection, and
	// gaveUp those whose connection gave up on its own (no IDLE, a password
	// refused), which fill doesn't start again: reload does.
	ctx     context.Context
	live    map[string]bool
	gaveUp  map[string]bool
	limited bool
	// refused are the accounts whose kept password the server refused: not
	// tried again, by a watch or a poll, until a sign-in brings a new one.
	refused map[string]bool
}

func newWatchers(max int, publish func(user string, line []byte)) *Watchers {
	return &Watchers{
		max:    max,
		grace:  watchGrace,
		renew:  idleRenew,
		byUser: map[string]*watch{},

		sharedBy: map[string]*watch{},

		publish: publish,
		dial: func(ctx context.Context, server Endpoint, user string, secret imapSecret) (imapConn, error) {
			return dialIMAP(ctx, nil, server, user, secret)
		},
		stopped: make(chan struct{}),
	}
}

// attach counts an open page of s, starting its user's watch with the first;
// the returned func counts it closed.
func (ws *Watchers) attach(s *Session) (detach func()) {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	select {
	case <-ws.stopped:
		// Shutting down: no new watch, nothing to count closed.
		return func() {}
	default:
	}
	w := ws.byUser[s.User]
	if w == nil {
		w = ws.start(s)
		ws.byUser[s.User] = w
	}
	if _, known := w.sessions[s]; !known {
		w.sessions[s] = 0
		ws.all.Add(1)
		go ws.forgetWhenEnded(s, w)
	}
	w.sessions[s]++
	if w.linger != nil {
		w.linger.Stop()
		w.linger = nil
	}
	var once sync.Once
	return func() { once.Do(func() { ws.detach(s, w) }) }
}

// forgetWhenEnded drops s from w once it is signed out or expires; the last
// of the user's sessions to go takes the watch with it.
func (ws *Watchers) forgetWhenEnded(s *Session, w *watch) {
	defer ws.all.Done()
	select {
	case <-s.Ended():
	case <-w.over:
		return
	}
	ws.mu.Lock()
	defer ws.mu.Unlock()
	delete(w.sessions, s)
	if len(w.sessions) == 0 && !w.kept && ws.byUser[w.user] == w {
		ws.end(w)
	}
}

func (ws *Watchers) detach(s *Session, w *watch) {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	if w.sessions[s] > 0 {
		w.sessions[s]--
	}
	ws.lingerEnd(w)
}

// lingerEnd ends w once its user has had no page open for the grace
// period, unless it is kept. Called with ws.mu held.
func (ws *Watchers) lingerEnd(w *watch) {
	if pages(w) > 0 || w.kept || ws.byUser[w.user] != w {
		return
	}
	var linger *time.Timer
	linger = time.AfterFunc(ws.grace, func() {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		// A page that came and went meanwhile left a newer timer: this
		// one, stopped too late, is stale.
		if w.linger == linger && pages(w) == 0 && !w.kept && ws.byUser[w.user] == w {
			ws.end(w)
		}
	})
	w.linger = linger
}

func pages(w *watch) int {
	n := 0
	for _, open := range w.sessions {
		n += open
	}
	return n
}

// end stops w's connections. Called with ws.mu held.
func (ws *Watchers) end(w *watch) {
	w.cancel()
	close(w.over)
	w.ended = true
	if w.linger != nil {
		w.linger.Stop()
	}
	delete(ws.byUser, w.user)
	ws.running -= w.accounts
	if ws.release(w) {
		ws.offer(w)
	}
}

// release gives up the shared mailboxes w has the connection to, and
// reports whether there were any: offer then has the others in them take
// those up. Called with ws.mu held.
func (ws *Watchers) release(w *watch) bool {
	left := false
	for id, holder := range ws.sharedBy {
		if holder == w {
			delete(ws.sharedBy, id)
			left = true
		}
	}
	return left
}

// offer has every watch but w take up the shared mailboxes nobody has the
// connection to. Called with ws.mu held.
func (ws *Watchers) offer(w *watch) {
	for _, other := range ws.byUser {
		if other != w {
			ws.fill(other, nil)
		}
	}
}

// start starts a watch of s's user, with a connection for each of their
// accounts, as many as there is room for. Called with ws.mu held.
func (ws *Watchers) start(s *Session) *watch {
	w := &watch{user: s.User, sessions: map[*Session]int{}, cancel: func() {}, over: make(chan struct{})}
	ws.connect(w, s.Accounts)
	return w
}

// keep has user's mail watched with no page or session around, while they
// have devices to push it to, or no longer: then the watch goes the way of
// any, once the user has no page open.
func (ws *Watchers) keep(user string, on bool) {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	select {
	case <-ws.stopped:
		return
	default:
	}
	w := ws.byUser[user]
	if !on {
		if w == nil || !w.kept {
			return
		}
		w.kept = false
		if len(w.sessions) == 0 {
			ws.end(w)
			return
		}
		ws.lingerEnd(w)
		return
	}
	if w == nil {
		w = &watch{user: user, sessions: map[*Session]int{}, cancel: func() {}, over: make(chan struct{}), kept: true}
		ws.byUser[user] = w
		ws.connect(w, nil)
		return
	}
	w.kept = true
	if w.linger != nil {
		w.linger.Stop()
		w.linger = nil
	}
}

// reload restarts the connections of user's watch, if they have one, on
// their accounts as their record has them now: after they added or removed
// one.
func (ws *Watchers) reload(user string) {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	w := ws.byUser[user]
	if w == nil {
		return
	}
	w.cancel()
	ws.running -= w.accounts
	w.accounts = 0
	released := ws.release(w)
	ws.connect(w, nil)
	if released {
		// Those it is no longer in; the others it has again.
		ws.offer(w)
	}
}

// connect starts a new generation of w's connections, one for each of its
// user's accounts, as many as there is room for: fallback's when the gateway
// doesn't look them up. Called with ws.mu held.
func (ws *Watchers) connect(w *watch, fallback []MailAccount) {
	ctx, cancel := context.WithCancel(context.Background())
	w.gen++
	w.cancel = cancel
	w.ctx = ctx
	w.live = map[string]bool{}
	w.gaveUp = map[string]bool{}
	w.refused = map[string]bool{}
	w.limited = false
	ws.fill(w, fallback)
}

// fill starts a connection for each of w's user's accounts that has none,
// as many as there is room for. Called with ws.mu held.
func (ws *Watchers) fill(w *watch, fallback []MailAccount) {
	select {
	case <-ws.stopped:
		return
	default:
	}
	if w.ended || w.ctx == nil {
		return
	}
	accounts := fallback
	if ws.accounts != nil {
		current, err := ws.accounts(w.user)
		if err != nil {
			log.Printf("mail watch %s: %v", shortUser(w.user), err)
			return
		}
		accounts = current
	}
	ctx, gen := w.ctx, w.gen
	for _, account := range accounts {
		if w.live[account.ID] || w.gaveUp[account.ID] {
			continue
		}
		shared := account.Shared != nil
		if shared && ws.sharedBy[account.ID] != nil {
			continue
		}
		if w.accounts == maxAccountWatches {
			if !w.limited {
				w.limited = true
				log.Printf("mail watch %s: watching %d mailboxes, not the others", shortUser(w.user), maxAccountWatches)
			}
			break
		}
		if ws.running >= ws.max {
			log.Printf("mail watch: %d connections already, not watching another", ws.max)
			break
		}
		ws.running++
		w.accounts++
		w.live[account.ID] = true
		if shared {
			ws.sharedBy[account.ID] = w
		}
		ws.all.Add(1)
		go func() {
			defer ws.all.Done()
			ws.watchAccount(ctx, w, account)
			// Given up on its own (no IDLE, no password): its room goes to
			// other users. Once ended or reloaded, it was taken back.
			ws.mu.Lock()
			defer ws.mu.Unlock()
			if !w.ended && w.gen == gen {
				w.accounts--
				ws.running--
				delete(w.live, account.ID)
				if ctx.Err() == nil {
					w.gaveUp[account.ID] = true
				}
			}
		}()
	}
}

// refuse marks account of user's kept watch refused, its password turned
// down by a worker's sync: not polled until a sign-in.
func (ws *Watchers) refuse(user, account string) {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	if w := ws.byUser[user]; w != nil && w.kept && w.refused != nil {
		w.refused[account] = true
	}
}

// signedIn has the refused accounts of user's watch tried again: a sign-in
// that just worked may follow a lockout since lifted.
func (ws *Watchers) signedIn(user string) {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	w := ws.byUser[user]
	if w == nil || len(w.refused) == 0 {
		return
	}
	for account := range w.refused {
		delete(w.refused, account)
		delete(w.gaveUp, account)
	}
	ws.fill(w, nil)
}

// uncovered are the accounts of each kept watch with no connection idling:
// over the per-user limit, with no room yet, or on a server without IDLE.
// Their mail is polled for instead.
func (ws *Watchers) uncovered() map[string][]string {
	ws.mu.Lock()
	var kept []*watch
	for _, w := range ws.byUser {
		if w.kept && !w.ended {
			kept = append(kept, w)
		}
	}
	ws.mu.Unlock()
	out := map[string][]string{}
	for _, w := range kept {
		if ws.accounts == nil {
			continue
		}
		accounts, err := ws.accounts(w.user)
		if err != nil {
			continue
		}
		ws.mu.Lock()
		for _, account := range accounts {
			live := w.live[account.ID]
			if holder := ws.sharedBy[account.ID]; holder != nil {
				live = holder.live[account.ID]
			}
			if !live && !w.refused[account.ID] {
				out[w.user] = append(out[w.user], account.ID)
			}
		}
		ws.mu.Unlock()
	}
	return out
}

// retry starts the connections kept watches have no room for yet: a page
// polls, but a device waiting for pushes has only these. Each minute.
func (ws *Watchers) retry() {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	for _, w := range ws.byUser {
		if w.kept {
			ws.fill(w, nil)
		}
	}
}

// stop closes every connection and waits for them, as the gateway shuts down.
func (ws *Watchers) stop() {
	ws.once.Do(func() { close(ws.stopped) })
	ws.mu.Lock()
	for _, w := range ws.byUser {
		ws.end(w)
	}
	ws.mu.Unlock()
	ws.all.Wait()
}

// credentials are what w signs in with: a session's, which is s, or with
// none of the user's around, for a kept watch, the secrets kept for
// background work. Nil when there are neither.
func (ws *Watchers) credentials(w *watch) (creds Credentials, s *Session) {
	s = ws.session(w)
	ws.mu.Lock()
	kept := w.kept
	ws.mu.Unlock()
	if s != nil && s.Credentials != nil {
		if kept && ws.background != nil {
			return fallbackCredentials{first: s.Credentials, then: ws.background(w.user)}, s
		}
		return s.Credentials, s
	}
	if kept && ws.background != nil {
		return ws.background(w.user), nil
	}
	return nil, s
}

// session picks one of w's sessions still signed in, preferring one with a
// page open, to sign in with; nil if none is left.
func (ws *Watchers) session(w *watch) *Session {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	var pick *Session
	for s, open := range w.sessions {
		select {
		case <-s.Ended():
			continue
		default:
		}
		if pick == nil || open > 0 {
			pick = s
		}
		if open > 0 {
			break
		}
	}
	return pick
}

// watchAccount keeps a connection idling on account's INBOX until ctx ends,
// reconnecting after failures. A session whose password is refused is ended
// and another of the user's tried; a server without IDLE, or an account
// without a password, ends it: the page's polling is all that is left.
func (ws *Watchers) watchAccount(ctx context.Context, w *watch, account MailAccount) {
	retry := watchRetryMin
	for {
		started := time.Now()
		// No session live this moment: one ending, which ends the watch once
		// it is the user's last, or one another page of the user's is about
		// to bring. Wait and look again; the watch's end stops this.
		var err error
		creds, s := ws.credentials(w)
		switch {
		case creds == nil && s != nil:
			err = errNoPassword
		case creds == nil:
			err = errNoSession
		default:
			err = ws.idleOnce(ctx, w.user, s, creds, account)
		}
		if ctx.Err() != nil {
			return
		}
		if errors.Is(err, errNoIdle) || errors.Is(err, errNoPassword) || errors.Is(err, errNoSecret) {
			log.Printf("mail watch %s: %v; the page polls instead", shortUser(w.user), err)
			return
		}
		if errors.Is(err, errBadCredentials) && s == nil && creds != nil {
			// The secrets kept for the background are out of date: the user's
			// next sign-in brings them up to date, and the watch with them.
			log.Printf("mail watch %s: %s refused the kept password; waiting for a sign-in", shortUser(w.user), account.ID)
			ws.mu.Lock()
			if w.refused != nil {
				w.refused[account.ID] = true
			}
			ws.mu.Unlock()
			if account.ID == mailAccount && ws.signInRefused != nil {
				// The password their devices signed in with no longer works:
				// none of their mail goes to them any more.
				if refused, err := creds.Secrets(ctx, mailAccount); err == nil {
					go ws.signInRefused(w.user, refused)
				}
			}
			return
		}
		if errors.Is(err, errBadCredentials) && account.ID != mailAccount {
			// An added mailbox whose password changed: the user reconnects
			// it, and signs in with another password all the same.
			log.Printf("mail watch %s: %s refused its password; the page polls instead", shortUser(w.user), account.ID)
			return
		}
		if errors.Is(err, errBadCredentials) && ws.rejected != nil {
			ws.rejected(s)
		}
		if time.Since(started) >= watchHealthy {
			retry = watchRetryMin
		}
		select {
		case <-ctx.Done():
			return
		case <-time.After(retry):
		}
		retry = min(retry*2, watchRetryMax)
	}
}

var errNoPassword = errors.New("the account has no password to sign in with")

var errNoSession = errors.New("no session of the user is signed in")

var errNoIdle = errors.New("the mail server doesn't offer IDLE")

// imapConn is the part of an IMAP connection a watch uses.
type imapConn interface {
	commandLines(command string) ([]string, error)
	watch(ctx context.Context, renew time.Duration, changed func()) error
	close()
}

// renewBefore is how long before it expires an OAuth access token is
// renewed rather than signed in with.
const renewBefore = 5 * time.Minute

func (ws *Watchers) idleOnce(ctx context.Context, user string, s *Session, creds Credentials, account MailAccount) error {
	signIn, cancel := context.WithTimeout(ctx, time.Minute)
	defer cancel()
	raw, err := creds.Secrets(signIn, account.ID)
	if err != nil {
		return err
	}
	var secret struct {
		Password       string `json:"password"`
		AccessToken    string `json:"access_token"`
		RefreshToken   string `json:"refresh_token"`
		TokenExpiresAt int64  `json:"token_expires_at"`
	}
	if err := json.Unmarshal(raw, &secret); err != nil {
		return errNoPassword
	}
	login, with := account.user(), imapSecret{password: secret.Password}
	switch {
	case account.Auth != "" && ws.accessToken != nil && secret.RefreshToken != "":
		// An OAuth mailbox: its token, renewed by a worker (which keeps the
		// renewed one) once about to expire.
		with = imapSecret{bearer: secret.AccessToken}
		if secret.AccessToken == "" || time.Until(time.Unix(secret.TokenExpiresAt, 0)) < renewBefore {
			if login, with.bearer, err = ws.accessToken(signIn, user, s, creds, account.ID); err != nil {
				return err
			}
		}
	case account.Auth != "" || secret.Password == "":
		// Nothing to sign in with here.
		return errNoPassword
	}
	conn, err := ws.dial(signIn, account.IMAP, login, with)
	if err != nil {
		return err
	}
	defer conn.close()
	// Cancelled while the server is slow to answer: close rather than wait.
	stop := context.AfterFunc(ctx, conn.close)
	defer stop()
	capabilities, err := conn.commandLines("CAPABILITY")
	if err != nil {
		return err
	}
	if !hasCapability(capabilities, "IDLE") {
		return errNoIdle
	}
	// Read-only: watching marks nothing seen, nor clears \Recent.
	if _, err := conn.commandLines("EXAMINE INBOX"); err != nil {
		return err
	}
	cancel()
	if ws.connected != nil {
		// What arrived while no connection idled, a restart's worth say,
		// sent no change: the INBOX is synced now.
		ws.connected(user, account.ID)
	}
	line, _ := json.Marshal(map[string]any{
		"event":  mailChangedEvent,
		"detail": map[string]string{"account_id": account.ID},
	})
	// A burst of changes (a delivery of several messages, a move of many)
	// is one event, sent once the burst has been quiet for changeQuiet.
	var mu sync.Mutex
	var quiet *time.Timer
	changed := func() {
		mu.Lock()
		defer mu.Unlock()
		if quiet != nil {
			quiet.Stop()
		}
		quiet = time.AfterFunc(changeQuiet, func() {
			if ctx.Err() != nil {
				return
			}
			if ws.changed != nil {
				ws.changed(user, account.ID)
			} else {
				ws.publish(user, line)
			}
		})
	}
	defer func() {
		mu.Lock()
		defer mu.Unlock()
		if quiet != nil {
			quiet.Stop()
		}
	}()
	return conn.watch(ctx, ws.renew, changed)
}

func hasCapability(lines []string, name string) bool {
	for _, line := range lines {
		fields := strings.Fields(strings.ToUpper(line))
		if len(fields) < 2 || fields[1] != "CAPABILITY" {
			continue
		}
		for _, field := range fields[2:] {
			if field == name {
				return true
			}
		}
	}
	return false
}

func shortUser(user string) string {
	if len(user) > 8 {
		return user[:8]
	}
	return user
}

// watch idles on the selected mailbox until ctx ends or the connection
// fails, calling changed when messages arrive or go. Each IDLE is ended and
// started again after renew. It always returns an error: ctx's, or the
// connection's.
func (s *imapSession) watch(ctx context.Context, renew time.Duration, changed func()) error {
	_ = s.conn.SetDeadline(time.Time{})
	// One reader for the connection's lifetime: the loop below waits on its
	// lines, the renewal timer and ctx at once.
	lines := make(chan string)
	failed := make(chan error, 1)
	quit := make(chan struct{})
	go func() {
		for {
			line, err := s.line()
			if err != nil {
				failed <- err
				return
			}
			select {
			case lines <- line:
			case <-quit:
				return
			}
		}
	}()
	// Returning closes the connection, which ends a read that waits on the
	// server, and quit ends a reader with a line no one will take. ctx's end
	// closes it too: that is what stops a read on a silent server.
	defer close(quit)
	defer func() { _ = s.conn.Close() }()
	stop := context.AfterFunc(ctx, func() { _ = s.conn.Close() })
	defer stop()

	timer := time.NewTimer(0)
	defer timer.Stop()
	<-timer.C
	for {
		tag := s.nextTag()
		if _, err := fmt.Fprintf(s.conn, "%s IDLE\r\n", tag); err != nil {
			return err
		}
		// A server that doesn't answer IDLE, or then DONE, within a minute
		// is a dead connection.
		timer.Reset(time.Minute)
		idling, done := false, false
		for ended := false; !ended; {
			select {
			case <-ctx.Done():
				return ctx.Err()
			case err := <-failed:
				return err
			case <-timer.C:
				if !idling || done {
					return errors.New("the mail server stopped answering")
				}
				done = true
				if _, err := fmt.Fprint(s.conn, "DONE\r\n"); err != nil {
					return err
				}
				timer.Reset(time.Minute)
			case line := <-lines:
				switch {
				case strings.HasPrefix(line, "+") && !idling:
					idling = true
					timer.Stop()
					select {
					case <-timer.C:
					default:
					}
					timer.Reset(renew)
				case strings.HasPrefix(line, tag+" "):
					if !strings.HasPrefix(strings.ToUpper(strings.TrimPrefix(line, tag+" ")), "OK") {
						return fmt.Errorf("mail server refused IDLE: %s", line)
					}
					// Ended, by DONE or by the server: start the next.
					ended = true
				case strings.HasPrefix(strings.ToUpper(line), "* BYE"):
					return fmt.Errorf("mail server closed the connection: %s", line)
				case isMailboxChange(line):
					changed()
				}
			}
		}
		timer.Stop()
		select {
		case <-timer.C:
		default:
		}
	}
}

// isMailboxChange reports whether an untagged line says messages arrived or
// went: "* 12 EXISTS", "* 3 EXPUNGE".
func isMailboxChange(line string) bool {
	fields := strings.Fields(strings.ToUpper(line))
	return len(fields) == 3 && fields[0] == "*" && (fields[2] == "EXISTS" || fields[2] == "EXPUNGE")
}

func (s *imapSession) close() {
	_ = s.conn.Close()
}
