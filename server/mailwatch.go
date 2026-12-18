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

// Watchers runs the watches of every session with an open page.
type Watchers struct {
	mu      sync.Mutex
	max     int
	running int
	// grace is watchGrace; renew is idleRenew. Shorter in tests.
	grace, renew time.Duration
	bySess       map[*Session]*watch
	publish      func(user string, line []byte)
	// dial signs in to an account's IMAP server; replaced in tests.
	dial func(ctx context.Context, server Endpoint, user, password string) (imapConn, error)
	// stopped closes once the gateway shuts down.
	stopped chan struct{}
	once    sync.Once
	all     sync.WaitGroup
}

// watch is one session's: its open pages, and the cancel of its accounts'
// connections.
type watch struct {
	pages  int
	linger *time.Timer
	cancel context.CancelFunc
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
		bySess:  map[*Session]*watch{},
		publish: publish,
		dial: func(ctx context.Context, server Endpoint, user, password string) (imapConn, error) {
			return dialIMAP(ctx, server, user, password)
		},
		stopped: make(chan struct{}),
	}
}

// attach counts an open page of s, starting its watch with the first; the
// returned func counts it closed.
func (ws *Watchers) attach(s *Session) (detach func()) {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	w := ws.bySess[s]
	if w == nil {
		w = ws.start(s)
		ws.bySess[s] = w
	}
	w.pages++
	if w.linger != nil {
		w.linger.Stop()
		w.linger = nil
	}
	var once sync.Once
	return func() { once.Do(func() { ws.detach(s, w) }) }
}

func (ws *Watchers) detach(s *Session, w *watch) {
	ws.mu.Lock()
	defer ws.mu.Unlock()
	w.pages--
	if w.pages > 0 || ws.bySess[s] != w {
		return
	}
	var linger *time.Timer
	linger = time.AfterFunc(ws.grace, func() {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		// A page that came and went meanwhile left a newer timer: this
		// one, stopped too late, is stale.
		if w.linger == linger && w.pages == 0 && ws.bySess[s] == w {
			ws.end(s, w)
		}
	})
	w.linger = linger
}

// end stops w's connections. Called with ws.mu held.
func (ws *Watchers) end(s *Session, w *watch) {
	w.cancel()
	w.ended = true
	delete(ws.bySess, s)
	ws.running -= w.accounts
}

// start starts a connection for each of s's accounts, as many as there is
// room for. Called with ws.mu held.
func (ws *Watchers) start(s *Session) *watch {
	ctx, cancel := context.WithCancel(context.Background())
	w := &watch{cancel: cancel}
	select {
	case <-ws.stopped:
		return w
	default:
	}
	for _, account := range s.Accounts {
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
			ws.watchAccount(ctx, s, account)
			// Given up on its own (a refused password, no IDLE): its room
			// goes to other sessions.
			ws.mu.Lock()
			defer ws.mu.Unlock()
			if !w.ended {
				w.accounts--
				ws.running--
			}
		}()
	}
	// A session signed out or expired takes its connections with it.
	go func() {
		select {
		case <-s.Ended():
		case <-ws.stopped:
		case <-ctx.Done():
			return
		}
		ws.mu.Lock()
		defer ws.mu.Unlock()
		if ws.bySess[s] == w {
			ws.end(s, w)
		}
	}()
	return w
}

// stop closes every connection and waits for them, as the gateway shuts down.
func (ws *Watchers) stop() {
	ws.once.Do(func() { close(ws.stopped) })
	ws.mu.Lock()
	for s, w := range ws.bySess {
		if w.linger != nil {
			w.linger.Stop()
		}
		ws.end(s, w)
	}
	ws.mu.Unlock()
	ws.all.Wait()
}

// watchAccount keeps a connection idling on account's INBOX until ctx ends,
// reconnecting after failures. A refused password or a server without IDLE
// ends it: the page's polling is all that is left.
func (ws *Watchers) watchAccount(ctx context.Context, s *Session, account MailAccount) {
	retry := watchRetryMin
	for {
		started := time.Now()
		err := ws.idleOnce(ctx, s, account)
		if ctx.Err() != nil {
			return
		}
		if errors.Is(err, errBadCredentials) || errors.Is(err, errNoIdle) {
			log.Printf("mail watch %s: %v; the page polls instead", shortUser(s.User), err)
			return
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

var errNoIdle = errors.New("the mail server doesn't offer IDLE")

// imapConn is the part of an IMAP connection a watch uses.
type imapConn interface {
	commandLines(command string) ([]string, error)
	watch(ctx context.Context, renew time.Duration, changed func()) error
	close()
}

func (ws *Watchers) idleOnce(ctx context.Context, s *Session, account MailAccount) error {
	if s.Credentials == nil {
		return errBadCredentials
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
		return errBadCredentials
	}
	conn, err := ws.dial(signIn, account.IMAP, account.Email, secret.Password)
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
