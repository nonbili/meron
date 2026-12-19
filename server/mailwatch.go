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
// only makes new mail slower.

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
	publish      func(user string, line []byte)
	// rejected is told of a session whose password the mail server turned
	// down, to end it: the mailbox's password changed, or it was closed.
	rejected func(s *Session)
	// dial signs in to an account's IMAP server; replaced in tests.
	dial func(ctx context.Context, server Endpoint, user, password string) (imapConn, error)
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
}

func newWatchers(max int, publish func(user string, line []byte)) *Watchers {
	return &Watchers{
		max:     max,
		grace:   watchGrace,
		renew:   idleRenew,
		byUser:  map[string]*watch{},
		publish: publish,
		dial: func(ctx context.Context, server Endpoint, user, password string) (imapConn, error) {
			return dialIMAP(ctx, nil, server, user, password)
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
	if len(w.sessions) == 0 && ws.byUser[w.user] == w {
		ws.end(w)
	}
}

func (ws *Watchers) detach(s *Session, w *watch) {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	if w.sessions[s] > 0 {
		w.sessions[s]--
	}
	if pages(w) > 0 || ws.byUser[w.user] != w {
		return
	}
	var linger *time.Timer
	linger = time.AfterFunc(ws.grace, func() {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		// A page that came and went meanwhile left a newer timer: this
		// one, stopped too late, is stale.
		if w.linger == linger && pages(w) == 0 && ws.byUser[w.user] == w {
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
}

// start starts a watch of s's user, with a connection for each of their
// accounts, as many as there is room for. Called with ws.mu held.
func (ws *Watchers) start(s *Session) *watch {
	w := &watch{user: s.User, sessions: map[*Session]int{}, cancel: func() {}, over: make(chan struct{})}
	ws.connect(w, s.Accounts)
	return w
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
	ws.connect(w, nil)
}

// connect starts a connection for each of w's user's accounts, as many as
// there is room for: fallback's when the gateway doesn't look them up.
// Called with ws.mu held.
func (ws *Watchers) connect(w *watch, fallback []MailAccount) {
	ctx, cancel := context.WithCancel(context.Background())
	w.gen++
	gen := w.gen
	w.cancel = cancel
	select {
	case <-ws.stopped:
		return
	default:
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
	for _, account := range accounts {
		if w.accounts == maxAccountWatches {
			break
		}
		if ws.running >= ws.max {
			log.Printf("mail watch: %d connections already, not watching another", ws.max)
			break
		}
		ws.running++
		w.accounts++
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
			}
		}()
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
		s := ws.session(w)
		if s == nil {
			err = errNoSession
		} else {
			err = ws.idleOnce(ctx, s, account)
		}
		if ctx.Err() != nil {
			return
		}
		if errors.Is(err, errNoIdle) || errors.Is(err, errNoPassword) || errors.Is(err, errNoSecret) {
			log.Printf("mail watch %s: %v; the page polls instead", shortUser(w.user), err)
			return
		}
		if errors.Is(err, errBadCredentials) && account.ID != mailAccount {
			// An added mailbox whose password changed: the user reconnects
			// it, and signs in with another password all the same.
			log.Printf("mail watch %s: %s refused its password; the page polls instead", shortUser(w.user), account.ID)
			return
		}
		if errors.Is(err, errBadCredentials) && s != nil && ws.rejected != nil {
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

func (ws *Watchers) idleOnce(ctx context.Context, s *Session, account MailAccount) error {
	if s.Credentials == nil {
		return errNoPassword
	}
	signIn, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	raw, err := s.Credentials.Secrets(signIn, account.ID)
	if err != nil {
		return err
	}
	var secret struct {
		Password string `json:"password"`
	}
	if err := json.Unmarshal(raw, &secret); err != nil || secret.Password == "" {
		// Not a password account: nothing to sign in with here.
		return errNoPassword
	}
	conn, err := ws.dial(signIn, account.IMAP, account.user(), secret.Password)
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
			if ctx.Err() == nil {
				ws.publish(s.User, line)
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
