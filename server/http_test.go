package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"net/netip"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

type gateway struct {
	t      *testing.T
	keys   *Keys
	cfg    Config
	users  *Users
	pool   *Pool
	srv    *Server
	server *httptest.Server
}

// newGateway runs a gateway whose sign-in takes password "user1password" for
// any address, and whose workers run core (skipped when it isn't built).
func newGateway(t *testing.T, core string, options ...func(*Config)) *gateway {
	t.Helper()
	cfg := Config{
		Data:            t.TempDir(),
		Cache:           t.TempDir(),
		MediaCap:        100 << 20,
		WorkerMemory:    defaultWorkerMemory,
		Core:            core,
		IMAP:            Endpoint{Host: "127.0.0.1", Port: 9, Security: "none"},
		SMTP:            Endpoint{Host: "127.0.0.1", Port: 9, Security: "none"},
		MaxWorkers:      4,
		WorkerIdle:      200 * time.Millisecond,
		InsecureCookies: true,
	}
	for _, option := range options {
		option(&cfg)
	}
	keys, err := loadKeys(filepath.Join(cfg.Data, "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	events := newHub()
	pool := newPool(cfg, keys, events)
	users := newUsers(cfg.Data, keys)
	users.iterations = 1000
	pool.accounts = users.accountsOf
	sessions := newSessions(time.Hour, nil, nil)
	sessions.credentials = func(user, password string) Credentials { return users.credentials(user, password) }
	srv := newServer(cfg, sessions, users, pool, events)
	srv.devices = newSessions(time.Hour, nil, nil)
	srv.devices.credentials = sessions.credentials
	srv.watchers.accounts = users.accountsOf
	srv.login = func(_ context.Context, _, password string) error {
		if password != "user1password" {
			return errBadCredentials
		}
		return nil
	}
	srv.checkAccount = func(_ context.Context, _ MailAccount, password string) error {
		if password != "user1password" {
			return errBadCredentials
		}
		return nil
	}
	srv.enableMCP(keys)
	server := httptest.NewServer(srv.routes())
	t.Cleanup(func() {
		server.Close()
		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		pool.Close(ctx)
	})
	return &gateway{t: t, keys: keys, cfg: cfg, users: users, pool: pool, srv: srv, server: server}
}

// userID is the id of the user signing in as email leads to.
func (g *gateway) userID(email string) string {
	g.t.Helper()
	user, err := g.users.signIn(g.cfg, email)
	if err != nil {
		g.t.Fatal(err)
	}
	return user.ID
}

func (g *gateway) client() *http.Client {
	jar, _ := cookiejar.New(nil)
	return &http.Client{
		Jar: jar,
		CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
}

func (g *gateway) signIn(client *http.Client, email, password string) *http.Response {
	g.t.Helper()
	request, _ := http.NewRequest("POST", g.server.URL+"/sign-in", strings.NewReader(url.Values{
		"email": {email}, "password": {password},
	}.Encode()))
	request.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	request.Header.Set("Origin", g.server.URL)
	response, err := client.Do(request)
	if err != nil {
		g.t.Fatal(err)
	}
	_ = response.Body.Close()
	return response
}

// call posts method as the page does, with header edits from tweak.
func (g *gateway) call(client *http.Client, method string, tweak func(*http.Request)) (int, map[string]json.RawMessage) {
	g.t.Helper()
	body, _ := json.Marshal(map[string]any{"method": method, "params": map[string]any{}})
	request, _ := http.NewRequest("POST", g.server.URL+"/api/call", strings.NewReader(string(body)))
	request.Header.Set("Content-Type", "application/json")
	request.Header.Set("X-Meron-Request", "1")
	request.Header.Set("Origin", g.server.URL)
	if tweak != nil {
		tweak(request)
	}
	response, err := client.Do(request)
	if err != nil {
		g.t.Fatal(err)
	}
	defer func() { _ = response.Body.Close() }()
	var out map[string]json.RawMessage
	_ = json.NewDecoder(response.Body).Decode(&out)
	return response.StatusCode, out
}

func TestSignIn(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	if response := g.signIn(client, "user1@mail.localhost", "wrong"); response.StatusCode != http.StatusUnauthorized {
		t.Fatalf("wrong password: %d", response.StatusCode)
	}
	response := g.signIn(client, "user1@mail.localhost", "user1password")
	if response.StatusCode != http.StatusSeeOther || response.Header.Get("Location") != "/" {
		t.Fatalf("sign-in: %d %q", response.StatusCode, response.Header.Get("Location"))
	}
	var cookie *http.Cookie
	for _, c := range response.Cookies() {
		if c.Name == sessionCookie {
			cookie = c
		}
	}
	if cookie == nil || !cookie.HttpOnly || cookie.SameSite != http.SameSiteLaxMode {
		t.Fatalf("session cookie: %+v", cookie)
	}

	// Another site's form can't sign anyone in.
	request, _ := http.NewRequest("POST", g.server.URL+"/sign-in", strings.NewReader("email=a%40b.c&password=user1password"))
	request.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	request.Header.Set("Origin", "https://evil.example")
	cross, err := g.client().Do(request)
	if err != nil {
		t.Fatal(err)
	}
	_ = cross.Body.Close()
	if cross.StatusCode != http.StatusForbidden {
		t.Fatalf("cross-site sign-in: %d", cross.StatusCode)
	}
}

func TestSignInIsRateLimited(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	var last int
	for range 11 {
		last = g.signIn(client, "user2@mail.localhost", "wrong").StatusCode
	}
	if last != http.StatusTooManyRequests {
		t.Fatalf("11th attempt: %d", last)
	}
}

// Someone else failing to sign in as a user, from elsewhere, doesn't lock the
// user out, nor does failing from many places: each place then has fewer
// tries. Failing a great many times keeps out only browsers that never signed
// in as the user.
func TestSignInLimitsResistLockout(t *testing.T) {
	g := newGateway(t, "/nonexistent", func(cfg *Config) {
		cfg.TrustedProxies = []netip.Prefix{netip.MustParsePrefix("127.0.0.1/32")}
	})
	signInWith := func(client *http.Client, ip, password string) int {
		request, _ := http.NewRequest("POST", g.server.URL+"/sign-in", strings.NewReader(url.Values{
			"email": {"user2@mail.localhost"}, "password": {password},
		}.Encode()))
		request.Header.Set("Content-Type", "application/x-www-form-urlencoded")
		request.Header.Set("Origin", g.server.URL)
		request.Header.Set("X-Forwarded-For", ip)
		response, err := client.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		_ = response.Body.Close()
		return response.StatusCode
	}
	signInFrom := func(ip, password string) int { return signInWith(g.client(), ip, password) }
	known := g.client()
	if got := signInWith(known, "198.51.100.6", "user1password"); got != http.StatusSeeOther {
		t.Fatalf("the user's browser: %d", got)
	}
	for range 12 {
		signInFrom("203.0.113.9", "wrong")
	}
	if got := signInFrom("203.0.113.9", "wrong"); got != http.StatusTooManyRequests {
		t.Fatalf("the guesser: %d", got)
	}
	if got := signInFrom("198.51.100.7", "user1password"); got != http.StatusSeeOther {
		t.Fatalf("the user, elsewhere: %d", got)
	}
	for i := range 50 {
		signInFrom(fmt.Sprintf("192.0.2.%d", i), "wrong")
	}
	if got := signInFrom("198.51.100.8", "user1password"); got != http.StatusSeeOther {
		t.Fatalf("after failures from many places: %d", got)
	}
	for i := range 4 {
		want := http.StatusUnauthorized
		if i == maxWaryNameSignIns {
			want = http.StatusTooManyRequests
		}
		if got := signInFrom("198.51.100.9", "wrong"); got != want {
			t.Fatalf("a new place's guess %d: %d, want %d", i+1, got, want)
		}
	}
	for g.srv.failedByEmail.allow("user2@mail.localhost") {
	}
	if got := signInFrom("198.51.100.10", "user1password"); got != http.StatusTooManyRequests {
		t.Fatalf("a new browser after a great many failures: %d", got)
	}
	if got := signInWith(known, "198.51.100.11", "user1password"); got != http.StatusSeeOther {
		t.Fatalf("the user's browser after a great many failures: %d", got)
	}
	// Known, a browser still has no more tries than any client.
	last := 0
	for range maxClientNameSignIns + 1 {
		last = signInWith(known, "198.51.100.12", "wrong")
	}
	if last != http.StatusTooManyRequests {
		t.Fatalf("the user's browser guessing: %d", last)
	}
}

func TestCallNeedsSessionAndSameOrigin(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	if status, _ := g.call(client, "ping", nil); status != http.StatusUnauthorized {
		t.Fatalf("signed out: %d", status)
	}
	g.signIn(client, "user1@mail.localhost", "user1password")
	cases := map[string]func(*http.Request){
		"no header":    func(r *http.Request) { r.Header.Del("X-Meron-Request") },
		"cross origin": func(r *http.Request) { r.Header.Set("Origin", "https://evil.example") },
		"cross site": func(r *http.Request) {
			r.Header.Del("Origin")
			r.Header.Set("Sec-Fetch-Site", "cross-site")
		},
	}
	for name, tweak := range cases {
		if status, _ := g.call(client, "ping", tweak); status != http.StatusForbidden {
			t.Errorf("%s: %d", name, status)
		}
	}
	// Nor may another site change the user's accounts.
	cross := func(r *http.Request) { r.Header.Set("Origin", "https://evil.example") }
	for _, method := range []string{"account.addPassword", "account.remove"} {
		if status, _ := g.call(client, method, cross); status != http.StatusForbidden {
			t.Errorf("cross-site %s: %d", method, status)
		}
	}
}

// The page starts with system.check, which no worker answers; the rest of
// what it may call is listed, and nothing else gets through.
func TestCallAnswersSystemCheckAndAllowsListedCommands(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	if status, _ := g.call(client, "system.check", nil); status != http.StatusUnauthorized {
		t.Fatalf("signed out system.check: %d", status)
	}
	g.signIn(client, "user1@mail.localhost", "user1password")
	status, out := g.call(client, "system.check", nil)
	if status != http.StatusOK {
		t.Fatalf("system.check: %d %s", status, out["error"])
	}
	var check struct {
		Platform       string `json:"platform"`
		MailEngine     string `json:"mail_engine"`
		AccountsLocked bool   `json:"accounts_locked"`
		Addable        bool   `json:"mailboxes_addable"`
		Gmail          bool   `json:"gmail_oauth_configured"`
	}
	if err := json.Unmarshal(out["result"], &check); err != nil {
		t.Fatal(err)
	}
	if check.Platform != "web" || check.MailEngine != "meron_mail" || !check.AccountsLocked || !check.Addable || check.Gmail {
		t.Fatalf("system.check = %s", out["result"])
	}
	// Passed on to the worker, which this gateway can't start.
	for _, method := range []string{"account.list", "mail.folderList", "mail.threadList", "mail.search", "mail.threadRead", "mail.markRead", "mail.markStarred", "mail.sync", "mail.send", "mail.saveDraft", "mail.discardDraft", "mail.delete", "mail.move", "mail.copy", "mail.archive", "mail.setTags", "mail.setMuted", "mail.tagList", "mail.replaceTag", "mail.rules", "mail.parseRule", "mail.ruleSource", "mail.setRules", "mail.ruleMatches", "mail.runRule", "mail.ruleStatus", "mail.stopRule", "mail.folderCreate", "mail.folderDelete", "mail.folderRename", "mail.emptyFolder", "mail.markAllRead", "mail.starredItems", "tasks.lists", "tasks.create", "app.prefsGet", "app.prefsSet", "mail.contactThreads", "mail.people", "mail.markPeopleRead", "mail.movePerson", "mail.personMessages", "contacts.noteSet", "calendar.events", "invite.respond", "search.parse", "search.build", "mail.allocateIdentity", "account.setName", "account.setSignature", "account.setAliases", "avatar.resolve", "account.addRSS", "account.setRSSSyncInterval", "account.setRSSRetention", "rss.addFeed", "rss.removeFeed", "rss.moveFeed", "rss.renameFeed", "rss.setFeedFolder", "rss.feedSettings", "rss.importOpml", "rss.exportOpml"} {
		if status, _ := g.call(client, method, nil); status == http.StatusForbidden || status == http.StatusOK {
			t.Errorf("%s: %d, want it passed to the worker", method, status)
		}
	}
	for _, method := range []string{"mail.folderSetNotify", "system.serverMode", "scheduled.create", "calendar.importIcs", "calendar.exportIcs", "rss.thread", "account.addRss", "account.reorder", "account.setPaused", "account.setProxy", "account.setCertPin", "account.probeCert", "account.setAliasSmtp", "account.autodiscover"} {
		if status, _ := g.call(client, method, nil); status != http.StatusForbidden {
			t.Errorf("%s: %d, want refused", method, status)
		}
	}
}

func TestSignedOutPagesGoToSignIn(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	// The app asking whether it is signed in.
	head, err := g.client().Head(g.server.URL + "/")
	if err != nil {
		t.Fatal(err)
	}
	_ = head.Body.Close()
	if head.StatusCode != http.StatusUnauthorized {
		t.Fatalf("HEAD /: %d", head.StatusCode)
	}
	request, _ := http.NewRequest("GET", g.server.URL+"/", nil)
	request.Header.Set("Accept", "text/html,application/xhtml+xml")
	response, err := g.client().Do(request)
	if err != nil {
		t.Fatal(err)
	}
	_ = response.Body.Close()
	if response.StatusCode != http.StatusSeeOther || response.Header.Get("Location") != "/sign-in" {
		t.Fatalf("/: %d %q", response.StatusCode, response.Header.Get("Location"))
	}
}

// coreBinary is the meron-core the worker tests run: MERON_TEST_CORE, which
// must be there (CI sets it, so that they never pass by being skipped), or
// the release build, without which they are skipped.
func coreBinary(t *testing.T) string {
	t.Helper()
	if core := os.Getenv("MERON_TEST_CORE"); core != "" {
		if _, err := os.Stat(core); err != nil {
			t.Fatalf("MERON_TEST_CORE: %v", err)
		}
		return core
	}
	core, _ := filepath.Abs("../meron-core/target/release/meron-core")
	if _, err := os.Stat(core); err != nil {
		t.Skip("meron-core isn't built: cargo build --release in meron-core")
	}
	return core
}

// Two users, each with a worker on a store of their own holding the one
// account the gateway provides; each worker exits once idle.
func TestWorkersPerUser(t *testing.T) {
	g := newGateway(t, coreBinary(t))
	emails := []string{"user1@mail.localhost", "user2@mail.localhost"}
	for _, email := range emails {
		client := g.client()
		g.signIn(client, email, "user1password")
		status, out := g.call(client, "account.list", nil)
		if status != http.StatusOK {
			t.Fatalf("%s account.list: %d %s", email, status, out["error"])
		}
		var result struct {
			Accounts []struct {
				ID    string `json:"id"`
				Email string `json:"email"`
			} `json:"accounts"`
		}
		if err := json.Unmarshal(out["result"], &result); err != nil {
			t.Fatal(err)
		}
		if len(result.Accounts) != 1 || result.Accounts[0].ID != mailAccount || result.Accounts[0].Email != email {
			t.Fatalf("%s accounts: %+v", email, result.Accounts)
		}
		if _, err := os.Stat(filepath.Join(workerHome(profileDir(g.cfg.Data, g.userID(email))), "meron.db")); err != nil {
			t.Fatalf("%s store: %v", email, err)
		}
	}
	deadline := time.Now().Add(5 * time.Second)
	for {
		g.pool.mu.Lock()
		live := len(g.pool.live)
		g.pool.mu.Unlock()
		if live == 0 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("%d workers still running after their idle time", live)
		}
		time.Sleep(20 * time.Millisecond)
	}

	// A worker started again finds the store it left, under the same key.
	client := g.client()
	g.signIn(client, emails[0], "user1password")
	if status, out := g.call(client, "account.list", nil); status != http.StatusOK {
		t.Fatalf("second worker: %d %s", status, out["error"])
	}
}

func TestAppPageIsMarkedAsTheGateways(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	static := t.TempDir()
	for name, body := range map[string]string{
		"index.html": "<!doctype html><html><head><title>Meron</title></head></html>",
		"app.js":     "console.log(1)",
	} {
		if err := os.WriteFile(filepath.Join(static, name), []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	g.cfg.Static = static
	srv := newServer(g.cfg, newSessions(time.Hour, nil, nil), g.users, g.pool, newHub())
	srv.login = func(context.Context, string, string) error { return nil }
	server := httptest.NewServer(srv.routes())
	defer server.Close()
	g.server = server
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	id := g.userID("user1@mail.localhost")
	for path, want := range map[string]string{
		"/":           `<meta name="meron-gateway" content="` + id + `">`,
		"/index.html": `<meta name="meron-gateway" content="` + id + `">`,
		"/thread/abc": `<meta name="meron-gateway" content="` + id + `">`,
		"/app.js":     "console.log(1)",
	} {
		response, err := client.Get(server.URL + path)
		if err != nil {
			t.Fatal(err)
		}
		body, _ := io.ReadAll(response.Body)
		_ = response.Body.Close()
		if !strings.Contains(string(body), want) {
			t.Errorf("%s: %s", path, body)
		}
	}
}

// A mail's frame has an origin of its own and so no session: it gets its
// script, and nothing else of the app.
func TestMailFrameScriptNeedsNoSession(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	static := t.TempDir()
	if err := os.MkdirAll(filepath.Join(static, "assets", "mail-frame-dir.js"), 0o700); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"index.html", "assets/index-1a2b.js", "assets/mail-frame-1a2b.js", "assets/mail-frame-1a2b.js.map"} {
		if err := os.WriteFile(filepath.Join(static, name), []byte("of "+name), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	g.cfg.Static = static
	server := httptest.NewServer(newServer(g.cfg, newSessions(time.Hour, nil, nil), g.users, g.pool, newHub()).routes())
	defer server.Close()
	get := func(path string) (*http.Response, string) {
		response, err := http.Get(server.URL + path)
		if err != nil {
			t.Fatal(err)
		}
		body, _ := io.ReadAll(response.Body)
		_ = response.Body.Close()
		return response, string(body)
	}
	response, body := get("/assets/mail-frame-1a2b.js")
	if response.StatusCode != http.StatusOK || body != "of assets/mail-frame-1a2b.js" ||
		!strings.HasPrefix(response.Header.Get("Content-Type"), "text/javascript") {
		t.Errorf("the script: %d %s %q", response.StatusCode, response.Header.Get("Content-Type"), body)
	}
	for _, path := range []string{
		"/assets/index-1a2b.js",
		"/assets/mail-frame-1a2b.js.map",
		"/assets/mail-frame-gone.js",
		"/assets/mail-frame-dir.js",
		"/assets/mail-frame-/../index-1a2b.js",
		"/assets/mail-frame-%2f..%2findex-1a2b.js",
	} {
		if response, body := get(path); response.StatusCode != http.StatusUnauthorized || strings.Contains(body, "of ") {
			t.Errorf("%s: %d %q", path, response.StatusCode, body)
		}
	}
}

func TestSendsWaitForTheCore(t *testing.T) {
	if got := callTimeout("mail.send"); got < 10*time.Minute {
		t.Fatalf("mail.send waits %s, want long enough for SMTP", got)
	}
	if got := callTimeout("invite.respond"); got < 10*time.Minute {
		t.Fatalf("invite.respond waits %s, want long enough for SMTP", got)
	}
	if got := callTimeout("mail.react"); got < 10*time.Minute {
		t.Fatalf("mail.react waits %s, want long enough for SMTP", got)
	}
	if got := callTimeout("mail.threadList"); got != 2*time.Minute {
		t.Fatalf("mail.threadList waits %s", got)
	}
}

// Signing out stops the user's worker at once, rather than leaving it, and
// the password it holds, until it goes idle.
func TestSignOutStopsTheWorker(t *testing.T) {
	g := newGateway(t, coreBinary(t), func(cfg *Config) { cfg.WorkerIdle = time.Hour })
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	if status, out := g.call(client, "account.list", nil); status != http.StatusOK {
		t.Fatalf("account.list: %d %s", status, out["error"])
	}
	request, _ := http.NewRequest("POST", g.server.URL+"/sign-out", nil)
	request.Header.Set("Origin", g.server.URL)
	response, err := client.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	_ = response.Body.Close()
	deadline := time.Now().Add(5 * time.Second)
	for {
		g.pool.mu.Lock()
		live := len(g.pool.live)
		g.pool.mu.Unlock()
		if live == 0 {
			return
		}
		if time.Now().After(deadline) {
			t.Fatal("worker still running after sign-out")
		}
		time.Sleep(20 * time.Millisecond)
	}
}

// With every slot taken by idle workers, a user with a request doesn't wait
// out their idle time: the longest idle makes room.
func TestIdleWorkersMakeRoom(t *testing.T) {
	g := newGateway(t, coreBinary(t), func(cfg *Config) {
		cfg.MaxWorkers = 1
		cfg.WorkerIdle = time.Hour
	})
	first := g.client()
	g.signIn(first, "user1@mail.localhost", "user1password")
	if status, out := g.call(first, "account.list", nil); status != http.StatusOK {
		t.Fatalf("first user: %d %s", status, out["error"])
	}
	second := g.client()
	g.signIn(second, "user2@mail.localhost", "user1password")
	start := time.Now()
	if status, out := g.call(second, "account.list", nil); status != http.StatusOK {
		t.Fatalf("second user: %d %s", status, out["error"])
	}
	if waited := time.Since(start); waited > 10*time.Second {
		t.Fatalf("second user waited %s", waited)
	}
}

func TestSameOriginChecksSchemeAndSite(t *testing.T) {
	for _, c := range []struct {
		name, origin, site string
		tls, want          bool
	}{
		{"same https", "https://192.0.2.1:12002", "same-origin", true, true},
		{"http page against https", "http://192.0.2.1:12002", "", true, false},
		{"cross-site with matching origin host", "https://192.0.2.1:12002", "cross-site", true, false},
		{"behind a proxy", "https://mail.example.com", "", false, true},
		{"other host", "https://evil.example", "", true, false},
	} {
		r := httptest.NewRequest("POST", "https://192.0.2.1:12002/sign-in", nil)
		if c.name == "behind a proxy" {
			r.Host = "mail.example.com"
		}
		if !c.tls {
			r.TLS = nil
		}
		r.Header.Set("Origin", c.origin)
		if c.site != "" {
			r.Header.Set("Sec-Fetch-Site", c.site)
		}
		if got := sameOrigin(r); got != c.want {
			t.Errorf("%s: sameOrigin = %v, want %v", c.name, got, c.want)
		}
	}
}

// A password the mail server no longer takes signs the session out at the
// next check.
func TestRefusedPasswordSignsOut(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	if status, _ := g.call(client, "ping", nil); status == http.StatusUnauthorized {
		t.Fatal("not signed in")
	}
	// The password changed on the mail server, and a day went by.
	g.srv.login = func(context.Context, string, string) error { return errBadCredentials }
	g.srv.sessions.mu.Lock()
	for _, session := range g.srv.sessions.byID {
		session.checked = time.Now().Add(-recheckEvery)
	}
	g.srv.sessions.mu.Unlock()
	g.call(client, "ping", nil)
	waitFor(t, "the sign-out", func() bool {
		status, _ := g.call(client, "ping", nil)
		return status == http.StatusUnauthorized
	})
}

// Too many requests of one user at once, or event streams, are refused.
func TestPerUserLimits(t *testing.T) {
	p := newPerUser(2)
	a, _ := p.take("u")
	p.take("u")
	if _, ok := p.take("u"); ok {
		t.Fatal("a third at once was let through")
	}
	if _, ok := p.take("v"); !ok {
		t.Fatal("another user was held up")
	}
	a()
	a()
	if _, ok := p.take("u"); !ok {
		t.Fatal("a finished one wasn't counted out")
	}
	h := newHub()
	for range maxUserStreams {
		if _, ok := h.subscribe("u"); !ok {
			t.Fatal("refused under the limit")
		}
	}
	if _, ok := h.subscribe("u"); ok {
		t.Fatal("a stream past the limit")
	}
}

// Every path the sandbox must keep out of reach is told to the worker, or
// the gateway doesn't start: none is left out unchecked.
func TestPrivatePathsAreAllOrNothing(t *testing.T) {
	cfg := Config{MasterKey: "/etc/meron/master.key", Data: "data", Cache: "/dev/shm/meron"}
	got, err := privatePaths(cfg)
	if err != nil || len(got) != 4 || !filepath.IsAbs(got[1]) || got[3] != filepath.Join(got[1], "users") {
		t.Fatalf("%q %v", got, err)
	}
	// A link then "..": where opening it leads, not where cleaning says.
	// Resolved, as privatePaths' answers are (TMPDIR may be a link).
	dir, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(dir, "real", "keys"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "real", "master.key"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(dir, "real", "keys"), filepath.Join(dir, "link")); err != nil {
		t.Fatal(err)
	}
	linked := cfg
	linked.MasterKey = dir + "/link/../master.key" // not Join, which cleans
	// The data folder as the gateway reaches it, cleaned (filepath.Join):
	// dir/data here, not dir/real/data, where the link then ".." would lead.
	for _, folder := range []string{"data", "real/data"} {
		if err := os.MkdirAll(filepath.Join(dir, folder), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	linked.Data = dir + "/link/../data"
	if got, err := privatePaths(linked); err != nil || !strings.HasSuffix(got[0], "/real/master.key") || got[1] != filepath.Join(dir, "data") {
		t.Fatalf("%q %v", got, err)
	}
	cfg.TLSKey = "/etc/meron/tls\nkey.pem"
	if _, err := privatePaths(cfg); err == nil {
		t.Fatal("a path with a line break")
	}
	cfg.NoWorkerSandbox = true
	if _, err := privatePaths(cfg); err != nil {
		t.Fatal(err)
	}
}

// A worker writes its own folder only, not the profile with the gateway's
// records; what it kept in the profile before moves there, once.
func TestWorkerFilesMoveOutOfTheGatewaysRecords(t *testing.T) {
	profile := t.TempDir()
	files := map[string]string{
		"meron.db": "store", "meron.db-wal": "wal", "archive.db": "archive",
		"meron.db.bak-20261220-1": "a backup", "archive.db.old": "the administrator's",
		"user.json": "{}", "vault.json": "{}", "push.json": "{}", "background.json": "{}",
	}
	for name, body := range files {
		if err := os.WriteFile(filepath.Join(profile, name), []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.MkdirAll(filepath.Join(profile, "config", "meron"), 0o700); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := moveWorkerFiles(profile); err != nil {
			t.Fatal(err)
		}
	}
	home := workerHome(profile)
	for name, body := range files {
		in := profile
		if workerFamily(name) != "" {
			in = home
		}
		if got, err := os.ReadFile(filepath.Join(in, name)); err != nil || string(got) != body {
			t.Errorf("%s in %s: %q %v", name, in, got, err)
		}
	}
	if info, err := os.Stat(filepath.Join(home, "config", "meron")); err != nil || !info.IsDir() {
		t.Errorf("config: %v", err)
	}
	env, err := workerEnv(home, t.TempDir(), Config{Data: filepath.Dir(profile)})
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"HOME=" + home, "MERON_CORE_DB=" + filepath.Join(home, "meron.db")} {
		if !slices.Contains(env, want) {
			t.Errorf("no %s in %q", want, env)
		}
	}
}

// A database already in the worker's folder keeps its own companions: the
// profile's family stays whole beside it, never half moved. One whose move
// was cut short is finished.
func TestWorkerDatabasesMoveWhole(t *testing.T) {
	profile := t.TempDir()
	home := workerHome(profile)
	write := func(path, body string) {
		t.Helper()
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	write(filepath.Join(home, "meron.db"), "new")
	write(filepath.Join(profile, "meron.db"), "old")
	write(filepath.Join(profile, "meron.db-wal"), "old wal")
	// Cut short: the companion moved, not the archive itself.
	write(filepath.Join(home, "archive.db-wal"), "archive wal")
	write(filepath.Join(profile, "archive.db"), "archive")
	if err := moveWorkerFiles(profile); err != nil {
		t.Fatal(err)
	}
	for path, want := range map[string]string{
		filepath.Join(home, "meron.db"):        "new",
		filepath.Join(profile, "meron.db"):     "old",
		filepath.Join(profile, "meron.db-wal"): "old wal",
		filepath.Join(home, "archive.db"):      "archive",
		filepath.Join(home, "archive.db-wal"):  "archive wal",
	} {
		if got, err := os.ReadFile(path); err != nil || string(got) != want {
			t.Errorf("%s: %q %v, want %q", path, got, err, want)
		}
	}
	if _, err := os.Stat(filepath.Join(home, "meron.db-wal")); err == nil {
		t.Error("another database's journal moved beside the worker's")
	}
}

// A link where the worker's folder goes (left by a worker from before, which
// could write the profile) moves nothing through it.
func TestWorkerHomeIsNoLink(t *testing.T) {
	profile, elsewhere := t.TempDir(), t.TempDir()
	if err := os.WriteFile(filepath.Join(profile, "meron.db"), []byte("store"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(elsewhere, workerHome(profile)); err != nil {
		t.Fatal(err)
	}
	if err := moveWorkerFiles(profile); err == nil {
		t.Fatal("moved through a link")
	}
	if entries, _ := os.ReadDir(elsewhere); len(entries) != 0 {
		t.Errorf("elsewhere now holds %v", entries)
	}
	if _, err := os.Stat(filepath.Join(profile, "meron.db")); err != nil {
		t.Error(err)
	}
}

// prefsCore answers every request, but refuses to write the setting
// "refused", drops a write of "late" as older than one it has, and writes
// show_real_avatars in mobile's spelling too.
const prefsCore = `#!/bin/sh
IFS= read -r bootstrap
echo '{"event":"ready"}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"key":"refused"'*)
      echo "{\"id\":$id,\"error\":{\"message\":\"no\"}}" ;;
    *'"key":"late"'*)
      echo "{\"id\":$id,\"result\":{\"ok\":true,\"stale\":true}}" ;;
    *'"key":"show_real_avatars"'*)
      echo "{\"id\":$id,\"result\":{\"ok\":true,\"paired\":\"mobile.app.show_sender_images_v1\"}}" ;;
    *)
      echo "{\"id\":$id,\"result\":{\"ok\":true}}" ;;
  esac
done
`

// A setting written from one page or device is announced to the user's
// others, in both apps' spellings where they share it, with the session
// that wrote it; one the core refuses or drops as
// stale isn't, nor where a page is.
func TestPrefWriteIsAnnounced(t *testing.T) {
	core := filepath.Join(t.TempDir(), "core.sh")
	if err := os.WriteFile(core, []byte(prefsCore), 0o700); err != nil {
		t.Fatal(err)
	}
	g := newGateway(t, core)
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	events, _ := g.srv.events.subscribe(g.userID("user1@mail.localhost"))
	announced := func() []string {
		var lines []string
		for {
			select {
			case line := <-events:
				if strings.Contains(string(line), prefChangedEvent) {
					lines = append(lines, string(line))
				}
			default:
				return lines
			}
		}
	}

	if status, out := g.callWith(client, "app.prefsSet", map[string]any{"key": "show_real_avatars", "value": true, "seq": 1, "session": "tab-1"}); status != http.StatusOK {
		t.Fatalf("prefsSet: %d %s", status, out["error"])
	}
	want := `{"detail":{"keys":["show_real_avatars","mobile.app.show_sender_images_v1"],"session":"tab-1"},"event":"gateway.prefsChanged"}`
	if lines := announced(); len(lines) != 1 || lines[0] != want {
		t.Fatalf("announced: %v", lines)
	}
	if status, _ := g.callWith(client, "app.prefsSet", map[string]any{"key": "session_folder", "value": "inbox", "seq": 1, "session": "tab-1"}); status != http.StatusOK {
		t.Fatalf("a page's own place: %d", status)
	}
	if status, _ := g.callWith(client, "app.prefsSet", map[string]any{"key": "late", "value": true, "seq": 1, "session": "tab-1"}); status != http.StatusOK {
		t.Fatalf("a stale write: %d", status)
	}
	if status, _ := g.callWith(client, "app.prefsSet", map[string]any{"key": "refused", "value": true}); status != http.StatusUnprocessableEntity {
		t.Fatalf("a refused write: %d", status)
	}
	if status, _ := g.callWith(client, "app.prefsGet", map[string]any{"keys": []string{"show_real_avatars"}}); status != http.StatusOK {
		t.Fatalf("prefsGet: %d", status)
	}
	if lines := announced(); len(lines) != 0 {
		t.Fatalf("announced for a page's place, a stale or refused write, or a read: %v", lines)
	}
}
