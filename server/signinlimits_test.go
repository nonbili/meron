package main

import (
	"fmt"
	"net/http/httptest"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestClientNetworks(t *testing.T) {
	for ip, want := range map[string][2]string{
		"192.0.2.7":               {"192.0.2.7", ""},
		"::ffff:192.0.2.7":        {"192.0.2.7", ""},
		"2001:db8:1:2:3:4:5:6":    {"2001:db8:1:2::/64", "2001:db8:1::/48"},
		"fe80::1%eth0":            {"fe80::/64", "fe80::/48"},
		"not an address, somehow": {"not an address, somehow", ""},
	} {
		if client, site := clientNetworks(ip); client != want[0] || site != want[1] {
			t.Errorf("%s: %q %q, want %q", ip, client, site, want)
		}
	}
}

// Moving about in a /64 gives a client no more tries, nor in a /48 many more.
func TestIPv6ClientsAreLimitedByNetwork(t *testing.T) {
	try := func(address func(i int) string) int {
		g := newGateway(t, "/nonexistent")
		admitted := 0
		for i := range 1000 {
			r := httptest.NewRequest("POST", "/sign-in", nil)
			r.RemoteAddr = "[" + address(i) + "]:1"
			if _, ok := g.srv.admitAttempt(r, fmt.Sprintf("name%d", i), false); ok {
				admitted++
			}
		}
		return admitted
	}
	if got := try(func(i int) string { return fmt.Sprintf("2001:db8::%x", i+1) }); got != maxClientSignIns {
		t.Errorf("one /64: %d tries, want %d", got, maxClientSignIns)
	}
	if got := try(func(i int) string { return fmt.Sprintf("2001:db8:0:%x::1", i) }); got != maxSiteSignIns {
		t.Errorf("one /48: %d tries, want %d", got, maxSiteSignIns)
	}
}

// A browser is known by the gateway's own mark only, for its name and time.
func TestKnownBrowser(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	later := time.Now().Add(time.Hour).Unix()
	mark := g.keys.knownMark("imap:Ada@example.com", later)
	_, mac, _ := strings.Cut(mark, ".")
	for name, c := range map[string]struct {
		value string
		want  bool
	}{
		"its own":        {mark, true},
		"another name's": {g.keys.knownMark("imap:grace@example.com", later), false},
		"another case's": {g.keys.knownMark("imap:ada@example.com", later), false},
		"a local user's": {g.keys.knownMark("local:Ada@example.com", later), false},
		"expired":        {g.keys.knownMark("imap:Ada@example.com", time.Now().Unix()-1), false},
		"extended":       {strconv.FormatInt(later+1, 10) + "." + mac, false},
		"made up":        {"9999999999.", false},
		"empty":          {"", false},
	} {
		r := httptest.NewRequest("POST", "/sign-in", nil)
		r.Header.Set("Cookie", knownCookie+"="+c.value)
		if got := g.srv.knownBrowser(r, "Ada@EXAMPLE.com"); got != c.want {
			t.Errorf("%s: %v", name, got)
		}
	}
}

// Failures at a mailbox on a server of someone's own don't count against the
// user who signs in by that name; on the sign-in server they do.
func TestMailboxFailuresApartFromSignIns(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	r := httptest.NewRequest("POST", "/api/call", nil)
	r.RemoteAddr = "192.0.2.1:1"
	account := MailAccount{Email: "ada@example.com", IMAP: Endpoint{Host: "evil.example", Port: 993, Security: "tls"}}
	_ = g.srv.checkMailbox(r, account, "wrong")
	if got := failures(g.srv.failedByEmail, "ada@example.com"); got != 0 {
		t.Fatalf("a server of someone's own: %d failures at the sign-in", got)
	}
	account.IMAP = g.cfg.IMAP
	_ = g.srv.checkMailbox(r, account, "wrong")
	if got := failures(g.srv.failedByEmail, "ada@example.com"); got != 1 {
		t.Fatalf("the sign-in server: %d failures at the sign-in", got)
	}
}

func failures(l *limiter, key string) int {
	l.mu.Lock()
	defer l.mu.Unlock()
	if w := l.counts[key]; w != nil {
		return w.count
	}
	return 0
}

// A client past its own limit uses up none of its site's, which others share.
func TestRefusedAttemptsLeaveTheSiteAlone(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	from := func(ip, name string) bool {
		r := httptest.NewRequest("POST", "/sign-in", nil)
		r.RemoteAddr = "[" + ip + "]:1"
		_, ok := g.srv.admitAttempt(r, name, false)
		return ok
	}
	for i := range 2 * maxSiteSignIns {
		from("2001:db8::1", fmt.Sprintf("name%d", i))
	}
	if !from("2001:db8:0:1::1", "ada") {
		t.Fatal("one client used up its site's attempts")
	}
}

// However many arrive at once, no more get past the first limit than it has
// room for, each client's few aside; one refused is no failure.
func TestManyFailuresCountAttemptsAtOnce(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	var admitted atomic.Int64
	var all sync.WaitGroup
	for client := range 20 {
		for range maxClientNameSignIns {
			all.Go(func() {
				r := httptest.NewRequest("POST", "/sign-in", nil)
				r.RemoteAddr = fmt.Sprintf("192.0.2.%d:1", client)
				if _, ok := g.srv.admitAttempt(r, "ada", false); ok {
					admitted.Add(1)
				}
			})
		}
	}
	all.Wait()
	if got := admitted.Load(); got > manyFailures+20*maxWaryNameSignIns {
		t.Fatalf("%d admitted", got)
	}
	if got := failures(g.srv.failedByEmail, "ada"); int64(got) != admitted.Load() {
		t.Fatalf("%d failures of %d tried", got, admitted.Load())
	}
}
