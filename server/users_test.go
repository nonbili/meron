package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http/httptest"
	"net/netip"
	"strings"
	"testing"
	"time"
)

func TestUserIDKeepsLocalPartCase(t *testing.T) {
	if userID("Ada@Example.com") != userID(" Ada@example.COM ") {
		t.Error("domain case changed the profile")
	}
	if userID("Ada@example.com") == userID("ada@example.com") {
		t.Error("local parts differing in case share a profile")
	}
}

func TestClientIPTrustsOnlyConfiguredProxies(t *testing.T) {
	s := &Server{cfg: Config{TrustedProxies: []netip.Prefix{netip.MustParsePrefix("10.0.0.0/8")}}}
	cases := []struct{ remote, forwarded, want string }{
		{"192.0.2.7:1234", "203.0.113.9", "192.0.2.7"},
		{"10.0.0.2:1234", "203.0.113.9", "203.0.113.9"},
		{"10.0.0.2:1234", "198.51.100.1, 203.0.113.9, 10.0.0.3", "203.0.113.9"},
		{"10.0.0.2:1234", "", "10.0.0.2"},
		{"10.0.0.2:1234", "203.0.113.9:54321", "203.0.113.9"},
		{"10.0.0.2:1234", "[2001:db8::1]:443", "2001:db8::1"},
		{"10.0.0.2:1234", "not-an-ip, 10.0.0.3", "10.0.0.3"},
		{"10.0.0.2:1234", "203.0.113.9, [10.0.0.3", "10.0.0.2"},
		{"10.0.0.2:1234", "[2001:db8::1]", "2001:db8::1"},
	}
	for _, c := range cases {
		r := httptest.NewRequest("POST", "/sign-in", nil)
		r.RemoteAddr = c.remote
		if c.forwarded != "" {
			r.Header.Set("X-Forwarded-For", c.forwarded)
		}
		if got := s.clientIP(r); got != c.want {
			t.Errorf("%s via %q: %s, want %s", c.remote, c.forwarded, got, c.want)
		}
	}
}

func TestConfigRefusesNonpositiveIdle(t *testing.T) {
	env := map[string]string{
		"MERON_SERVER_DATA": "/tmp/x", "MERON_SERVER_CORE": "/bin/true",
		"MERON_SERVER_IMAP": "127.0.0.1:143:none", "MERON_SERVER_SMTP": "127.0.0.1:25:none",
		"MERON_SERVER_WORKER_IDLE": "0s",
	}
	if _, err := configFromEnv(func(k string) string { return env[k] }); err == nil {
		t.Error("idle 0s accepted")
	}
}

func TestSignOutEndsSession(t *testing.T) {
	sessions := newSessions(time.Hour, nil, nil)
	id := sessions.create("u", "a@b.c", "", nil, "pw")
	session, _ := sessions.get(id)
	sessions.remove(id)
	select {
	case <-session.Ended():
	default:
		t.Error("signed-out session still live")
	}
}

type badCredentials struct{}

func (badCredentials) Secrets(context.Context, string) (json.RawMessage, error) {
	return json.RawMessage{}, nil
}

// A bootstrap never sends an empty account list, which would have the worker
// delete every stored account and its mail; and a session whose secrets
// can't be had fails the start instead of panicking or sending a bad line.
func TestBootstrap(t *testing.T) {
	keys := &Keys{master: make([]byte, 32)}
	w := &worker{pool: &Pool{keys: keys}, user: "u"}
	line, err := w.bootstrap(&Session{})
	if err != nil || strings.Contains(string(line), `"accounts"`) {
		t.Fatalf("no accounts: %s %v", line, err)
	}
	line, err = w.bootstrap(&Session{Accounts: []MailAccount{}})
	if err != nil || strings.Contains(string(line), `"accounts"`) {
		t.Fatalf("empty accounts: %s %v", line, err)
	}
	accounts := signedInAccounts(Config{}, "user1@mail.localhost")
	line, err = w.bootstrap(&Session{Accounts: accounts, Credentials: sessionPassword("pw")})
	if err != nil || !strings.Contains(string(line), `"secrets":{"mail":{"password":"pw"}}`) {
		t.Fatalf("password: %s %v", line, err)
	}
	if _, err := w.bootstrap(&Session{Accounts: accounts}); err == nil {
		t.Fatal("no credentials: want an error")
	}
	if _, err := w.bootstrap(&Session{Accounts: accounts, Credentials: badCredentials{}}); err == nil {
		t.Fatal("empty secrets: want an error")
	}
}

// A request of a session signed out while it ran starts no worker: the
// worker would hold the signed-out password.
func TestSignedOutSessionStartsNoWorker(t *testing.T) {
	pool := newPool(Config{MaxWorkers: 1}, &Keys{master: make([]byte, 32)}, newHub())
	sessions := newSessions(time.Hour, nil, nil)
	id := sessions.create("u", "a@b.c", "", nil, "pw")
	session, _ := sessions.get(id)
	sessions.remove(id)
	if _, err := pool.Call(context.Background(), session, "ping", nil); !errors.Is(err, errSignedOut) {
		t.Fatalf("call: %v, want errSignedOut", err)
	}
	if len(pool.live) != 0 {
		t.Fatal("a worker started for a signed-out session")
	}
}
