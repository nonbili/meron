package main

import (
	"net/http/httptest"
	"net/netip"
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
	sessions := newSessions(time.Hour)
	id := sessions.create("u", "a@b.c", "pw")
	session, _ := sessions.get(id)
	sessions.remove(id)
	select {
	case <-session.Ended():
	default:
		t.Error("signed-out session still live")
	}
}
