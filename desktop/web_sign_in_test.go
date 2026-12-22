package meron

import (
	"bufio"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"
)

func (s *webSignIn) sessionValid(value string, now time.Time) bool {
	_, ok := s.session(value, now)
	return ok
}

func TestWebSignInKeepsPasswordAsHashOnly(t *testing.T) {
	path := filepath.Join(t.TempDir(), "web-sign-in.json")
	s, err := newWebSignIn("correct horse battery")
	if err != nil {
		t.Fatal(err)
	}
	if err := s.save(path); err != nil {
		t.Fatal(err)
	}
	loaded, err := loadWebSignIn(path)
	if err != nil {
		t.Fatal(err)
	}
	if !loaded.passwordMatches("correct horse battery") || loaded.passwordMatches("wrong horse battery") {
		t.Fatal("password check is off")
	}
	if !loaded.sessionValid(s.newSession(time.Now()), time.Now()) {
		t.Fatal("a session from before saving should still be valid")
	}
}

func TestWebSignInNeedsPassword(t *testing.T) {
	if _, err := loadWebSignIn(filepath.Join(t.TempDir(), "missing.json")); err != errNoWebPassword {
		t.Fatalf("got %v, want errNoWebPassword", err)
	}
	for _, short := range []string{"", "eleven char"} {
		if _, err := newWebSignIn(short); err == nil {
			t.Fatalf("password %q is too short but was accepted", short)
		}
	}
}

func TestNewPasswordSignsEveryoneOut(t *testing.T) {
	before, _ := newWebSignIn("the first password")
	after, _ := newWebSignIn("the second password")
	if after.sessionValid(before.newSession(time.Now()), time.Now()) {
		t.Fatal("a session from the old password is still valid")
	}
	for _, forged := range []string{"", "abc", "abc.", ".abc", "abc.def", "abc.1.def"} {
		if after.sessionValid(forged, time.Now()) {
			t.Fatalf("forged session %q is valid", forged)
		}
	}
}

func TestSessionsExpire(t *testing.T) {
	s, _ := newWebSignIn("a long enough password")
	signedIn := time.Now()
	session := s.newSession(signedIn)
	if !s.sessionValid(session, signedIn.Add(sessionLifetime-time.Minute)) {
		t.Fatal("session expired too early")
	}
	if s.sessionValid(session, signedIn.Add(sessionLifetime)) {
		t.Fatal("session outlived its lifetime")
	}
	if s.sessionValid(session, signedIn.Add(-time.Hour)) {
		t.Fatal("session from the future is valid")
	}
	// The sign-in time can't be changed without breaking the signature.
	id, issued, _ := strings.Cut(session, ".")
	_, signature, _ := strings.Cut(issued, ".")
	moved := id + "." + strconv.FormatInt(signedIn.Add(time.Hour).Unix(), 10) + "." + signature
	if s.sessionValid(moved, signedIn.Add(2*time.Hour)) {
		t.Fatal("session with a changed sign-in time is valid")
	}
}

func TestSignInGate(t *testing.T) {
	s, _ := newWebSignIn("secret password")
	gate := &signInGate{signIn: s, signedOut: &signedOutSessions{ids: map[string]bool{}}, next: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte("app"))
	})}
	serve := func(r *http.Request) *httptest.ResponseRecorder {
		w := httptest.NewRecorder()
		gate.ServeHTTP(w, r)
		return w
	}

	page := httptest.NewRequest(http.MethodGet, "/", nil)
	page.Header.Set("Accept", "text/html")
	if w := serve(page); w.Code != http.StatusSeeOther || w.Header().Get("Location") != signInPath {
		t.Fatalf("page: got %d to %q, want the sign-in page", w.Code, w.Header().Get("Location"))
	}
	for _, path := range []string{"/wails/events", "/wails/stream/ws", "/wails/runtime", "/media/x"} {
		if w := serve(httptest.NewRequest(http.MethodGet, path, nil)); w.Code != http.StatusUnauthorized {
			t.Fatalf("%s: got %d, want 401", path, w.Code)
		}
	}
	if w := serve(httptest.NewRequest(http.MethodGet, "/health", nil)); w.Body.String() != "app" {
		t.Fatal("/health should answer without signing in")
	}
	// Asked for by a mail's frame, whose origin has no session.
	if w := serve(httptest.NewRequest(http.MethodGet, "/assets/mail-frame-1a2b.js", nil)); w.Body.String() != "app" {
		t.Fatal("the mail frames' script should be served without signing in")
	}
	for _, path := range []string{"/assets/index-1a2b.js", "/assets/mail-frame-/../index.js", "/assets/mail-frame-1a2b.html"} {
		if w := serve(httptest.NewRequest(http.MethodGet, path, nil)); w.Code != http.StatusUnauthorized {
			t.Fatalf("%s: got %d, want 401", path, w.Code)
		}
	}

	signIn := func(password, site string) *httptest.ResponseRecorder {
		r := httptest.NewRequest(http.MethodPost, signInPath, strings.NewReader(url.Values{"password": {password}}.Encode()))
		r.Header.Set("Content-Type", "application/x-www-form-urlencoded")
		if site != "" {
			r.Header.Set("Sec-Fetch-Site", site)
		}
		return serve(r)
	}
	gate.checking.Lock()
	if w := signIn("secret password", "same-origin"); w.Code != http.StatusTooManyRequests {
		t.Fatalf("sign-in during another check: got %d, want 429", w.Code)
	}
	gate.checking.Unlock()
	if w := signIn("wrong", "same-origin"); w.Code != http.StatusUnauthorized || len(w.Result().Cookies()) != 0 {
		t.Fatalf("wrong password: got %d with cookies %v", w.Code, w.Result().Cookies())
	}
	if w := signIn("secret password", "cross-site"); w.Code != http.StatusForbidden {
		t.Fatalf("sign-in from another site: got %d, want 403", w.Code)
	}
	w := signIn("secret password", "same-origin")
	cookies := w.Result().Cookies()
	if w.Code != http.StatusSeeOther || len(cookies) != 1 || !cookies[0].HttpOnly {
		t.Fatalf("right password: got %d with cookies %v", w.Code, cookies)
	}

	events := httptest.NewRequest(http.MethodGet, "/wails/events", nil)
	events.AddCookie(cookies[0])
	if w := serve(events); w.Body.String() != "app" {
		t.Fatalf("signed in: got %d %q, want the app", w.Code, w.Body.String())
	}
}

func TestSignOut(t *testing.T) {
	path := filepath.Join(t.TempDir(), "web-signed-out.json")
	signedOut, err := loadSignedOutSessions(path)
	if err != nil {
		t.Fatal(err)
	}
	s, _ := newWebSignIn("secret password")
	// The app keeps a connection open, as Wails's events do, until it's closed.
	app := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		conn, rw, err := http.NewResponseController(w).Hijack()
		if err != nil {
			t.Error(err)
			return
		}
		defer func() { _ = conn.Close() }()
		_, _ = rw.WriteString("HTTP/1.1 101 Switching Protocols\r\nUpgrade: test\r\nConnection: Upgrade\r\n\r\n")
		_ = rw.Flush()
		_, _ = io.Copy(io.Discard, rw)
	})
	gate := &signInGate{signIn: s, signedOut: signedOut, next: app}
	server := httptest.NewServer(gate)
	defer server.Close()
	cookie := &http.Cookie{Name: sessionCookieName, Value: s.newSession(time.Now())}

	conn, err := net.Dial("tcp", server.Listener.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = conn.Close() }()
	_, _ = io.WriteString(conn, "GET /wails/events HTTP/1.1\r\nHost: x\r\nUpgrade: test\r\nConnection: Upgrade\r\nCookie: "+cookie.String()+"\r\n\r\n")
	opened, err := http.ReadResponse(bufio.NewReader(conn), nil)
	if err != nil || opened.StatusCode != http.StatusSwitchingProtocols {
		t.Fatalf("open connection: %v %v", opened, err)
	}

	signOut := func(method, site string) *http.Response {
		r, _ := http.NewRequest(method, server.URL+signOutPath, nil)
		r.AddCookie(cookie)
		if site != "" {
			r.Header.Set("Sec-Fetch-Site", site)
		}
		resp, err := (&http.Client{CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}).Do(r)
		if err != nil {
			t.Fatal(err)
		}
		_ = resp.Body.Close()
		return resp
	}
	if resp := signOut(http.MethodGet, ""); resp.StatusCode != http.StatusMethodNotAllowed {
		t.Fatalf("GET: got %d, want 405", resp.StatusCode)
	}
	if resp := signOut(http.MethodPost, "cross-site"); resp.StatusCode != http.StatusForbidden {
		t.Fatalf("from another site: got %d, want 403", resp.StatusCode)
	}
	resp := signOut(http.MethodPost, "same-origin")
	if resp.StatusCode != http.StatusSeeOther || resp.Header.Get("Location") != signInPath {
		t.Fatalf("sign out: got %d to %q", resp.StatusCode, resp.Header.Get("Location"))
	}
	if c := resp.Cookies(); len(c) != 1 || c[0].MaxAge >= 0 {
		t.Fatalf("sign out should drop the cookie, got %v", c)
	}
	if got := resp.Header.Get("Clear-Site-Data"); got != `"cache"` {
		t.Fatalf("sign out should clear the browser's cache, got %q", got)
	}

	_ = conn.SetReadDeadline(time.Now().Add(5 * time.Second))
	if _, err := conn.Read(make([]byte, 1)); err != io.EOF {
		t.Fatalf("open connection should be closed, got %v", err)
	}
	// A copy of the cookie no longer lets anyone in, after a restart too.
	again, err := loadSignedOutSessions(path)
	if err != nil {
		t.Fatal(err)
	}
	for _, list := range []*signedOutSessions{signedOut, again} {
		r := httptest.NewRequest(http.MethodGet, "/wails/runtime", nil)
		r.AddCookie(cookie)
		w := httptest.NewRecorder()
		(&signInGate{signIn: s, signedOut: list, next: app}).ServeHTTP(w, r)
		if w.Code != http.StatusUnauthorized {
			t.Fatalf("signed-out cookie: got %d, want 401", w.Code)
		}
	}
}

func TestSignedOutSessionsDropRunOutOnes(t *testing.T) {
	s, _ := newWebSignIn("secret password")
	now := time.Now()
	old, _ := s.session(s.newSession(now.Add(-sessionLifetime)), now.Add(-sessionLifetime))
	recent, _ := s.session(s.newSession(now), now)
	l := &signedOutSessions{ids: map[string]bool{}}
	_ = l.add(old, now.Add(-time.Hour))
	_ = l.add(recent, now)
	if l.has(old) || !l.has(recent) {
		t.Fatalf("list should hold only sessions that haven't run out: %v", l.ids)
	}
}

func TestWebFrontProxyKeepsHost(t *testing.T) {
	var gotHost, gotPath string
	backend := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotHost, gotPath = r.Host, r.URL.RequestURI()
	}))
	defer backend.Close()

	r := httptest.NewRequest(http.MethodGet, "http://mail.example.com/wails/events?clientId=1", nil)
	webFrontProxy(strings.TrimPrefix(backend.URL, "http://")).ServeHTTP(httptest.NewRecorder(), r)
	if gotHost != "mail.example.com" || gotPath != "/wails/events?clientId=1" {
		t.Fatalf("got host %q path %q", gotHost, gotPath)
	}
}

func TestBoundToName(t *testing.T) {
	for host, want := range map[string]bool{
		"": false, "localhost": false, "0.0.0.0": false, "192.168.1.2": false, "[::]": false, "::1": false,
		"nas.local": true, "mail.example.com": true,
	} {
		if got := boundToName(host); got != want {
			t.Errorf("boundToName(%q) = %v, want %v", host, got, want)
		}
	}
}

func TestPublicWebAddress(t *testing.T) {
	env := map[string]string{}
	getenv := func(k string) string { return env[k] }
	if got := publicWebAddress(getenv); got != "localhost:8080" {
		t.Fatalf("got %q", got)
	}
	env["WAILS_SERVER_HOST"], env["WAILS_SERVER_PORT"] = "0.0.0.0", "9000"
	if got := publicWebAddress(getenv); got != "0.0.0.0:9000" {
		t.Fatalf("got %q", got)
	}
}
