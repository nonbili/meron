package main

import (
	"bufio"
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"net"
	"strings"
	"sync"
	"testing"
	"time"
)

// idleServer is a scripted IMAP server for one account: it takes the password
// "secret", offers IDLE unless noIdle, and lets a test push untagged lines
// into an IDLE.
type idleServer struct {
	t      *testing.T
	ln     net.Listener
	noIdle bool
	mu     sync.Mutex
	idles  int
	dones  int
	push   chan string
	conns  int
	// logins counts LOGIN commands; refusedTokens XOAUTH2 sign-ins refused.
	logins        int
	refusedTokens int
}

func newIdleServer(t *testing.T) *idleServer {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	f := &idleServer{t: t, ln: ln, push: make(chan string, 16)}
	t.Cleanup(func() { _ = ln.Close() })
	go func() {
		for {
			conn, err := ln.Accept()
			if err != nil {
				return
			}
			f.mu.Lock()
			f.conns++
			f.mu.Unlock()
			go f.serve(conn)
		}
	}()
	return f
}

func (f *idleServer) endpoint() Endpoint {
	addr := f.ln.Addr().(*net.TCPAddr)
	return Endpoint{Host: "127.0.0.1", Port: addr.Port, Security: "none"}
}

func (f *idleServer) count() (idles, dones, conns int) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.idles, f.dones, f.conns
}

func (f *idleServer) serve(conn net.Conn) {
	defer func() { _ = conn.Close() }()
	r := bufio.NewReader(conn)
	write := func(format string, args ...any) { _, _ = fmt.Fprintf(conn, format+"\r\n", args...) }
	write("* OK fake ready")
	for {
		line, err := r.ReadString('\n')
		if err != nil {
			return
		}
		line = strings.TrimRight(line, "\r\n")
		tag, command, _ := strings.Cut(line, " ")
		switch {
		case strings.HasPrefix(command, "LOGIN"):
			f.mu.Lock()
			f.logins++
			f.mu.Unlock()
			_, password, _ := loginArgs(strings.TrimPrefix(command, "LOGIN "))
			if password != "secret" {
				write("%s NO wrong", tag)
				continue
			}
			write("%s OK signed in", tag)
		case strings.HasPrefix(command, "AUTHENTICATE XOAUTH2 "):
			response, _ := base64.StdEncoding.DecodeString(strings.TrimPrefix(command, "AUTHENTICATE XOAUTH2 "))
			if string(response) != "user=ada.lovelace@gmail.com\x01auth=Bearer good-token\x01\x01" {
				f.mu.Lock()
				f.refusedTokens++
				f.mu.Unlock()
				write("+ eyJzdGF0dXMiOiI0MDAifQ==")
				_, _ = r.ReadString('\n')
				write("%s NO [AUTHENTICATIONFAILED] Invalid credentials", tag)
				continue
			}
			write("%s OK signed in", tag)
		case command == "CAPABILITY":
			if f.noIdle {
				write("* CAPABILITY IMAP4rev1")
			} else {
				write("* CAPABILITY IMAP4rev1 IDLE")
			}
			write("%s OK", tag)
		case command == "EXAMINE INBOX":
			write("* 4 EXISTS")
			write("%s OK [READ-ONLY] examined", tag)
		case command == "IDLE":
			f.mu.Lock()
			f.idles++
			f.mu.Unlock()
			write("+ idling")
			lines := make(chan string)
			go func() {
				l, _ := r.ReadString('\n')
				lines <- strings.TrimRight(l, "\r\n")
			}()
		idle:
			for {
				select {
				case pushed := <-f.push:
					write("%s", pushed)
				case l := <-lines:
					if l == "DONE" {
						f.mu.Lock()
						f.dones++
						f.mu.Unlock()
						write("%s OK idle done", tag)
					}
					break idle
				}
			}
		case command == "LOGOUT":
			write("* BYE")
			write("%s OK", tag)
			return
		default:
			write("%s BAD unknown", tag)
		}
	}
}

type published struct {
	mu    sync.Mutex
	lines []string
}

func (p *published) add(user string, line []byte) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.lines = append(p.lines, user+" "+string(line))
}

func (p *published) count() int {
	p.mu.Lock()
	defer p.mu.Unlock()
	return len(p.lines)
}

func watchSession(f *idleServer, password string) *Session {
	return &Session{
		User:        "u1",
		Email:       "user1@mail.localhost",
		Accounts:    []MailAccount{{ID: "mail", Email: "user1@mail.localhost", IMAP: f.endpoint()}},
		Credentials: sessionPassword(password),
		ended:       make(chan struct{}),
	}
}

func waitFor(t *testing.T, what string, ok func() bool) {
	t.Helper()
	deadline := time.Now().Add(10 * time.Second)
	for !ok() {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
		time.Sleep(10 * time.Millisecond)
	}
}

// New mail arriving while a page is open reaches the page as one event per
// burst, and IDLE is renewed on time.
func TestWatchTellsThePageOfNewMail(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(10, got.add)
	ws.renew = 300 * time.Millisecond
	defer ws.stop()
	detach := ws.attach(watchSession(f, "secret"))
	defer detach()

	waitFor(t, "IDLE", func() bool { idles, _, _ := f.count(); return idles > 0 })
	f.push <- "* 5 EXISTS"
	f.push <- "* 6 EXISTS"
	f.push <- "* 3 FETCH (FLAGS (\\Seen))"
	waitFor(t, "the event", func() bool { return got.count() > 0 })
	time.Sleep(changeQuiet + 200*time.Millisecond)
	if n := got.count(); n != 1 {
		t.Fatalf("a burst of arrivals made %d events", n)
	}
	var line struct {
		Event  string
		Detail struct {
			AccountID string `json:"account_id"`
		}
	}
	if err := json.Unmarshal([]byte(strings.TrimPrefix(got.lines[0], "u1 ")), &line); err != nil ||
		line.Event != mailChangedEvent || line.Detail.AccountID != "mail" {
		t.Fatalf("event: %s", got.lines[0])
	}
	waitFor(t, "a renewed IDLE", func() bool { idles, dones, _ := f.count(); return dones >= 1 && idles >= 2 })
	if _, _, conns := f.count(); conns != 1 {
		t.Fatalf("renewal opened %d connections", conns)
	}
}

// Closing the last page lets the watch go after the grace; reopening within
// it keeps the connection.
func TestWatchEndsAfterThePageCloses(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(10, got.add)
	ws.grace = 200 * time.Millisecond
	defer ws.stop()
	s := watchSession(f, "secret")

	ws.attach(s)()
	again := ws.attach(s)
	waitFor(t, "IDLE", func() bool { idles, _, _ := f.count(); return idles > 0 })
	time.Sleep(400 * time.Millisecond)
	if _, _, conns := f.count(); conns != 1 {
		t.Fatalf("a reload made %d connections", conns)
	}
	again()
	waitFor(t, "the watch to end", func() bool {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		return len(ws.byUser) == 0 && ws.running == 0
	})
}

// A session signed out takes its watch with it, page open or not.
func TestWatchEndsWithTheSession(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(10, got.add)
	defer ws.stop()
	s := watchSession(f, "secret")
	defer ws.attach(s)()
	waitFor(t, "IDLE", func() bool { idles, _, _ := f.count(); return idles > 0 })
	close(s.ended)
	waitFor(t, "the watch to end", func() bool {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		return len(ws.byUser) == 0 && ws.running == 0
	})
}

// A refused password or a server without IDLE ends the watch without
// retrying: the page polls instead.
func TestWatchGivesUpWithoutRetrying(t *testing.T) {
	for _, c := range []struct {
		name     string
		password string
		noIdle   bool
	}{{"wrong password", "changed", false}, {"no IDLE", "secret", true}} {
		t.Run(c.name, func(t *testing.T) {
			f := newIdleServer(t)
			f.noIdle = c.noIdle
			var got published
			ws := newWatchers(10, got.add)
			// A refused password ends the session, as the gateway does.
			ws.rejected = func(s *Session) { close(s.ended) }
			defer ws.stop()
			defer ws.attach(watchSession(f, c.password))()
			waitFor(t, "a connection", func() bool { _, _, conns := f.count(); return conns > 0 })
			time.Sleep(watchRetryMin + time.Second)
			if idles, _, conns := f.count(); conns != 1 || idles != 0 {
				t.Fatalf("connections %d, idles %d", conns, idles)
			}
			ws.mu.Lock()
			running := ws.running
			ws.mu.Unlock()
			if running != 0 {
				t.Fatalf("a watch that gave up still counts: %d", running)
			}
		})
	}
}

// The limit holds: a session past it isn't watched, and a watch ended frees
// its room.
func TestWatchLimit(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(1, got.add)
	ws.grace = 0
	defer ws.stop()
	first := ws.attach(watchSession(f, "secret"))
	other := watchSession(f, "secret")
	other.User = "u2"
	second := ws.attach(other)
	waitFor(t, "IDLE", func() bool { idles, _, _ := f.count(); return idles > 0 })
	time.Sleep(200 * time.Millisecond)
	if _, _, conns := f.count(); conns != 1 {
		t.Fatalf("%d connections past a limit of 1", conns)
	}
	second()
	first()
	waitFor(t, "room again", func() bool {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		return ws.running == 0
	})
	defer ws.attach(watchSession(f, "secret"))()
	waitFor(t, "a new watch", func() bool { _, _, conns := f.count(); return conns == 2 })
}

func TestStopEndsEveryWatch(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(10, got.add)
	ws.attach(watchSession(f, "secret"))
	waitFor(t, "IDLE", func() bool { idles, _, _ := f.count(); return idles > 0 })
	finished := make(chan struct{})
	go func() { ws.stop(); close(finished) }()
	select {
	case <-finished:
	case <-time.After(5 * time.Second):
		t.Fatal("stop didn't end the watch")
	}
	// Attached after stop: watches nothing.
	ws.attach(watchSession(f, "secret"))
	time.Sleep(100 * time.Millisecond)
	if _, _, conns := f.count(); conns != 1 {
		t.Fatalf("a watch started after stop")
	}
}

// A user's sessions share one connection; one signed out leaves it to the
// others.
func TestWatchIsPerUser(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(10, got.add)
	defer ws.stop()
	phone, laptop := watchSession(f, "secret"), watchSession(f, "secret")
	defer ws.attach(phone)()
	defer ws.attach(laptop)()
	waitFor(t, "IDLE", func() bool { idles, _, _ := f.count(); return idles > 0 })
	time.Sleep(200 * time.Millisecond)
	if _, _, conns := f.count(); conns != 1 {
		t.Fatalf("two sessions of one user made %d connections", conns)
	}
	close(phone.ended)
	time.Sleep(200 * time.Millisecond)
	ws.mu.Lock()
	watching := len(ws.byUser)
	ws.mu.Unlock()
	if watching != 1 {
		t.Fatal("signing one session out ended the user's watch")
	}
	close(laptop.ended)
	waitFor(t, "the watch to end", func() bool {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		return len(ws.byUser) == 0 && ws.running == 0
	})
}

// An OAuth mailbox is watched with its access token, renewed through a
// worker once about to expire; one its provider refuses is watched no more.
func TestWatchSignsInToOAuthMailboxesWithTheirToken(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(10, got.add)
	defer ws.stop()
	ws.grace = time.Millisecond
	ended := func() bool {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		return ws.byUser["u1"] == nil
	}
	var mu sync.Mutex
	asked := 0
	ws.accessToken = func(_ context.Context, user string, s *Session, creds Credentials, account string) (string, string, error) {
		mu.Lock()
		defer mu.Unlock()
		asked++
		if user != "u1" || s == nil || creds == nil || account != "mail-gmail" {
			t.Errorf("asked for %s %v %s", user, s, account)
		}
		return "ada.lovelace@gmail.com", "good-token", nil
	}
	gmail := MailAccount{ID: "mail-gmail", Email: "ada.lovelace@gmail.com", IMAP: f.endpoint(), Auth: authGmail}
	session := func(secret string) *Session {
		s := watchSession(f, "secret")
		s.Accounts = []MailAccount{gmail}
		s.Credentials = rawSecrets{"mail-gmail": secret}
		return s
	}
	fresh := fmt.Sprintf(`{"access_token":"good-token","refresh_token":"r","token_expires_at":%d}`, time.Now().Add(time.Hour).Unix())
	detach := ws.attach(session(fresh))
	waitFor(t, "IDLE with the kept token", func() bool { idles, _, _ := f.count(); return idles == 1 })
	detach()
	waitFor(t, "the watch to end", ended)
	mu.Lock()
	if asked != 0 {
		t.Fatalf("a fresh token renewed: %d", asked)
	}
	mu.Unlock()

	expired := `{"access_token":"old-token","refresh_token":"r","token_expires_at":1}`
	detach = ws.attach(session(expired))
	waitFor(t, "IDLE with a renewed token", func() bool { idles, _, _ := f.count(); return idles == 2 })
	detach()
	waitFor(t, "the watch to end", ended)

	refused := fmt.Sprintf(`{"access_token":"revoked","refresh_token":"r","token_expires_at":%d}`, time.Now().Add(time.Hour).Unix())
	defer ws.attach(session(refused))()
	waitFor(t, "the refused mailbox given up", func() bool {
		f.mu.Lock()
		refused := f.refusedTokens
		f.mu.Unlock()
		ws.mu.Lock()
		defer ws.mu.Unlock()
		return refused == 1 && ws.running == 0
	})
	if idles, _, _ := f.count(); idles != 2 {
		t.Fatalf("idles: %d", idles)
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.logins != 0 {
		t.Fatalf("LOGIN tried before XOAUTH2: %d", f.logins)
	}
}

// rawSecrets gives each account its secret as is.
type rawSecrets map[string]string

func (r rawSecrets) Secrets(_ context.Context, account string) (json.RawMessage, error) {
	secret, ok := r[account]
	if !ok {
		return nil, errNoSecret
	}
	return json.RawMessage(secret), nil
}
