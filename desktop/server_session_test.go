package meron

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"testing/fstest"
	"time"
)

// fakeMeronServer is just enough of meron-server: one user's token, the
// commands it lists, /api/call, /api/events, /media/ and /composer/upload,
// and what each request carried.
type fakeMeronServer struct {
	*httptest.Server
	t     *testing.T
	token string

	mu      sync.Mutex
	revoked bool
	// signInPage, set, is where oauth.gmailBegin sends the browser.
	signInPage string
	calls      []string
	params     []map[string]any
	uploads    []string
	cookies    []string
	authSeen   []string
	media      []string
	signOuts   []string
	// chat answers the chat commands it has.
	chat   map[string]any
	events chan string
}

func newFakeMeronServer(t *testing.T) *fakeMeronServer {
	f := &fakeMeronServer{t: t, token: "device-token", events: make(chan string, 8)}
	mux := http.NewServeMux()
	mux.HandleFunc("GET /api/info", func(w http.ResponseWriter, r *http.Request) {
		_ = json.NewEncoder(w).Encode(map[string]any{
			"server": "meron", "api": 1, "name": "Studio mail", "sign_in": "local", "mailbox_hosts": "any",
			"commands": []string{"mail.threadList", "system.check", "composer.attachmentDigest", "account.addPassword",
				"oauth.gmailBegin", "oauth.completeRedirect", "oauth.cancelRedirect", "account.addRSS", "rss.exportOpml"},
		})
	})
	mux.HandleFunc("POST /api/sign-in", func(w http.ResponseWriter, r *http.Request) {
		var body map[string]string
		_ = json.NewDecoder(r.Body).Decode(&body)
		if body["name"] != "ada" || body["password"] != "correct horse" {
			http.Error(w, `{"error":"Wrong name or password."}`, http.StatusUnauthorized)
			return
		}
		_ = json.NewEncoder(w).Encode(map[string]string{"token": f.token, "name": "ada"})
	})
	mux.HandleFunc("POST /api/sign-out", func(w http.ResponseWriter, r *http.Request) {
		f.mu.Lock()
		f.signOuts = append(f.signOuts, strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer "))
		f.mu.Unlock()
		_, _ = io.WriteString(w, `{"ok":true}`)
	})
	mux.HandleFunc("POST /api/call", func(w http.ResponseWriter, r *http.Request) {
		if !f.authorized(w, r) {
			return
		}
		var body struct {
			Method string         `json:"method"`
			Params map[string]any `json:"params"`
		}
		_ = json.NewDecoder(r.Body).Decode(&body)
		f.mu.Lock()
		f.calls = append(f.calls, body.Method)
		f.params = append(f.params, body.Params)
		f.mu.Unlock()
		switch body.Method {
		case "system.check":
			_ = json.NewEncoder(w).Encode(map[string]any{"result": map[string]any{
				"platform": "web", "accounts_locked": true, "database_path": "", "gmail_oauth_configured": false,
			}})
		case "oauth.gmailBegin":
			redirect, _ := body.Params["redirect_uri"].(string)
			f.mu.Lock()
			page := f.signInPage
			f.mu.Unlock()
			if page == "" {
				page = "https://accounts.google.com/o/oauth2/v2/auth"
			}
			_ = json.NewEncoder(w).Encode(map[string]any{"result": map[string]any{
				"url": page + "?redirect_uri=" + redirect, "state": "st-1", "redirect_uri": redirect,
			}})
		case "oauth.completeRedirect":
			address, _ := url.Parse(body.Params["url"].(string))
			if address == nil || address.Query().Get("state") != "st-1" || address.Query().Get("code") != "good" {
				w.WriteHeader(http.StatusUnprocessableEntity)
				_, _ = io.WriteString(w, `{"error":"Sign-in was declined."}`)
				return
			}
			_ = json.NewEncoder(w).Encode(map[string]any{"result": map[string]any{
				"ok": true, "account": map[string]any{"id": "acc-9", "email": "ada@example.com"},
			}})
		case "chat.accounts", "chat.list", "chat.messages":
			f.mu.Lock()
			defer f.mu.Unlock()
			_ = json.NewEncoder(w).Encode(map[string]any{"result": f.chat[body.Method]})
		default:
			_ = json.NewEncoder(w).Encode(map[string]any{"result": map[string]any{"threads": []any{}, "echo": body.Method}})
		}
	})
	mux.HandleFunc("GET /api/events", func(w http.ResponseWriter, r *http.Request) {
		if !f.authorized(w, r) {
			return
		}
		if r.URL.Query().Get("reminders") != "1" {
			f.t.Error("the event stream doesn't say this app shows reminders")
		}
		w.Header().Set("Content-Type", "text/event-stream")
		w.WriteHeader(http.StatusOK)
		w.(http.Flusher).Flush()
		for {
			select {
			case <-r.Context().Done():
				return
			case line, ok := <-f.events:
				if !ok {
					return
				}
				_, _ = io.WriteString(w, line)
				w.(http.Flusher).Flush()
			}
		}
	})
	mux.HandleFunc("GET /media/", func(w http.ResponseWriter, r *http.Request) {
		if !f.authorized(w, r) {
			return
		}
		f.mu.Lock()
		f.media = append(f.media, r.URL.Path)
		f.mu.Unlock()
		if strings.HasSuffix(r.URL.Path, "/slow") {
			w.WriteHeader(http.StatusOK)
			w.(http.Flusher).Flush()
			<-r.Context().Done()
			return
		}
		w.Header().Set("Content-Type", "text/html")
		w.Header().Set("Set-Cookie", "tracker=1")
		_, _ = io.WriteString(w, "bytes of "+strings.TrimPrefix(r.URL.Path, "/media/"))
	})
	mux.HandleFunc("POST /composer/upload", func(w http.ResponseWriter, r *http.Request) {
		if !f.authorized(w, r) {
			return
		}
		data, _ := io.ReadAll(r.Body)
		name := r.URL.Query().Get("name")
		if name == "fail.txt" {
			http.Error(w, `{"error":"no room for files"}`, http.StatusRequestEntityTooLarge)
			return
		}
		f.mu.Lock()
		if r.ContentLength != int64(len(data)) {
			f.t.Errorf("upload of %d bytes said %d", len(data), r.ContentLength)
		}
		f.uploads = append(f.uploads, name+"="+string(data))
		f.mu.Unlock()
		_ = json.NewEncoder(w).Encode(map[string]any{
			"key": "outgoing/server-" + name, "name": name, "mime": r.Header.Get("Content-Type"),
			"size": len(data), "digest": "server-digest",
		})
	})
	f.Server = httptest.NewServer(mux)
	t.Cleanup(func() {
		f.CloseClientConnections()
		f.Close()
	})
	return f
}

func (f *fakeMeronServer) authorized(w http.ResponseWriter, r *http.Request) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.authSeen = append(f.authSeen, r.Header.Get("Authorization"))
	if c := r.Header.Get("Cookie"); c != "" {
		f.cookies = append(f.cookies, c)
	}
	if f.revoked || r.Header.Get("Authorization") != "Bearer "+f.token {
		http.Error(w, `{"error":"signed out"}`, http.StatusUnauthorized)
		return false
	}
	return true
}

func (f *fakeMeronServer) seen() (calls []string, uploads []string, cookies []string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]string(nil), f.calls...), append([]string(nil), f.uploads...), append([]string(nil), f.cookies...)
}

// isolatedMedia points this app's folders at a test's own.
func isolatedMedia(t *testing.T) {
	t.Helper()
	dir := t.TempDir()
	t.Setenv("HOME", dir)
	t.Setenv("XDG_CACHE_HOME", filepath.Join(dir, "cache"))
	t.Setenv("XDG_CONFIG_HOME", filepath.Join(dir, "config"))
	t.Setenv("XDG_RUNTIME_DIR", filepath.Join(dir, "run"))
}

// openTestServerSession opens a session on f's server, as the active
// profile, and closes it with the test.
func openTestServerSession(t *testing.T, f *fakeMeronServer) (*App, *serverSession) {
	t.Helper()
	app, s := openHeldServerSession(t, f, nil)
	if err := s.wait(context.Background()); err != nil {
		t.Fatal(err)
	}
	return app, s
}

// openHeldServerSession opens a session whose token the core gives once
// held closes.
func openHeldServerSession(t *testing.T, f *fakeMeronServer, held chan struct{}) (*App, *serverSession) {
	t.Helper()
	desktopProfilesOnly(t)
	isolatedMedia(t)
	takePageNotice()
	t.Cleanup(func() { takePageNotice() })
	tokens := newMemServerTokens()
	app := &App{servers: newServerProfiles(filepath.Join(appConfigDir(), serverProfilesFileName), tokens)}
	added, err := app.servers.add(f.URL, "ada", f.token, "", "Studio mail", "")
	if err != nil {
		t.Fatal(err)
	}
	if err := app.servers.setActive(added.Profile.ID); err != nil {
		t.Fatal(err)
	}
	tokens.held = held
	app.openServerSession()
	s := currentServerSession()
	if s == nil {
		t.Fatal("no session opened")
	}
	t.Cleanup(s.close)
	return app, s
}

// The page's commands go to the server with the token when it lists them;
// this app's own windows and system stay here; what the server doesn't
// offer is answered as off or refused, and never sent.
func TestServerProfileCommandsGoToTheServer(t *testing.T) {
	f := newFakeMeronServer(t)
	app, _ := openTestServerSession(t, f)

	result, err := app.Invoke("mail.threadList", map[string]any{"account_id": "mail-1"})
	if err != nil {
		t.Fatal(err)
	}
	if m, _ := result.(map[string]any); m["echo"] != "mail.threadList" {
		t.Fatalf("answer: %v", result)
	}
	if served, err := app.Invoke("system.serverMode", nil); err != nil || served != false {
		t.Fatalf("system.serverMode: %v %v", served, err)
	}
	if status, err := app.Invoke("sync.status", nil); err != nil || status.(map[string]any)["enabled"] != false {
		t.Fatalf("sync.status: %v %v", status, err)
	}
	for _, command := range []string{"backup.export", "account.addLocal", "calendar.importIcs"} {
		if _, err := app.Invoke(command, map[string]any{"path": "/home/ada/secret.ics"}); err == nil {
			t.Fatalf("%s answered", command)
		}
	}
	calls, _, _ := f.seen()
	if strings.Join(calls, ",") != "mail.threadList" {
		t.Fatalf("the server got %v", calls)
	}
	if f.params[0]["account_id"] != "mail-1" {
		t.Fatalf("params: %v", f.params[0])
	}
}

// system.check is this app's (its platform), with the server's mail.
func TestServerProfileSystemCheckIsThisAppsWithTheServersMail(t *testing.T) {
	f := newFakeMeronServer(t)
	app, _ := openTestServerSession(t, f)
	app.trayStylePath = filepath.Join(t.TempDir(), "tray.json")
	result, err := app.Invoke("system.check", nil)
	if err != nil {
		t.Fatal(err)
	}
	m := result.(map[string]any)
	if m["platform"] == "web" || m["accounts_locked"] != true || m["database_path"] != "" {
		t.Fatalf("system.check: %v", m)
	}
}

// The server refusing the token signs the profile out: the token goes, the
// profile stays listed, and the app is on this computer's mail again.
func TestARefusedTokenEndsTheServerSession(t *testing.T) {
	f := newFakeMeronServer(t)
	app, s := openTestServerSession(t, f)
	local, err := s.fetchMedia(s.ctx, "media-cache/a.pdf")
	if err != nil {
		t.Fatal(err)
	}
	fetched, _ := mediaFilePath(local)
	f.mu.Lock()
	f.revoked = true
	f.mu.Unlock()
	if _, err := app.Invoke("mail.threadList", nil); err == nil {
		t.Fatal("answered after the token was refused")
	}
	// Its files are of no use without it.
	if _, err := os.Stat(fetched); !os.IsNotExist(err) {
		t.Fatalf("kept: %v", err)
	}
	// Until the main page loads again, the server's page reaches nothing of
	// this computer's: not its mail, not its files.
	if currentServerSession() != s || !s.ended.Load() {
		t.Fatal("the session went before the page")
	}
	calls, _, _ := f.seen()
	for _, command := range []string{"mail.threadList", "mail.delete", "system.check", "mail.saveAttachment"} {
		if _, err := app.Invoke(command, map[string]any{"key": "media-cache/a.pdf"}); err != errProfileClosed {
			t.Fatalf("%s after sign-out: %v", command, err)
		}
	}
	if served, err := app.Invoke("system.serverMode", nil); err != nil || served != false {
		t.Fatalf("the app's own: %v %v", served, err)
	}
	if again, _, _ := f.seen(); len(again) != len(calls) {
		t.Fatalf("asked the server again: %v", again)
	}
	handler := desktopAssetHandlerWithAssets(fstest.MapFS{"index.html": {Data: []byte("app")}})
	rec := httptest.NewRecorder()
	handler.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/media/media-cache/a.pdf", nil))
	if rec.Code != http.StatusServiceUnavailable {
		t.Fatalf("media after sign-out: %d", rec.Code)
	}
	// Loading a page isn't opening one: the page going may load it still.
	handler.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest(http.MethodGet, "/", nil))
	if currentServerSession() != s {
		t.Fatal("loading the page ended it")
	}
	// The page that opens says so.
	opened := httptest.NewRequest(http.MethodGet, profilePagePath+"?main=1&profile=local", nil)
	opened.Header.Set("X-Meron-Request", "1")
	rec = httptest.NewRecorder()
	handler.ServeHTTP(rec, opened)
	if currentServerSession() != nil || !strings.Contains(rec.Body.String(), `"kind":"signed_out"`) {
		t.Fatalf("still on the server: %s", rec.Body.String())
	}
	list := app.servers.list()
	if len(list) != 1 || !list[0].SignedOut {
		t.Fatalf("profiles: %+v", list)
	}
	if notice := takePageNotice(); notice != nil {
		t.Fatalf("told again: %+v", notice)
	}
	// Signed in to again, it opens when chosen, not before.
	if _, err := app.Invoke("profile.addServer", map[string]any{
		"url": f.URL, "user": "ada", "password": "correct horse", "into": list[0].ID,
	}); err != nil {
		t.Fatal(err)
	}
	if listed := app.listProfiles(); listed["active"] != localProfileID {
		t.Fatalf("active: %v", listed["active"])
	}
	if currentServerSession() != nil || openProfileID() != localProfileID {
		t.Fatal("opened before it was chosen")
	}
}

// A sign-out servers.json can't keep still opens this computer's mail, not
// the profile again and again on its refused token.
func TestASignOutThatCantBeSavedDoesntReopen(t *testing.T) {
	if os.Geteuid() == 0 {
		t.Skip("root writes anywhere")
	}
	f := newFakeMeronServer(t)
	app, s := openTestServerSession(t, f)
	dir := filepath.Dir(app.servers.path)
	if err := os.Chmod(dir, 0o500); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Chmod(dir, 0o700) })
	f.mu.Lock()
	f.revoked = true
	f.mu.Unlock()
	if _, err := app.Invoke("mail.threadList", nil); err == nil {
		t.Fatal("answered after the token was refused")
	}
	// The event stream may hear of it first, the page's request then refused
	// while it ends: done, and written, before the folder is writable again.
	select {
	case <-s.ctx.Done():
	case <-time.After(5 * time.Second):
		t.Fatal("still open")
	}
	if openProfileID() != localProfileID {
		t.Fatalf("would open %s", openProfileID())
	}
	openPage(t, "main=1&profile=local")
	if currentServerSession() != nil {
		t.Fatal("opened it again")
	}
}

// /media/ and /composer/upload are the server's, with the token and none of
// the page's cookies; media keeps this app's sandboxing headers, and an
// upload still needs the header a form can't set.
func TestServerProfileFilesComeFromTheServer(t *testing.T) {
	f := newFakeMeronServer(t)
	openTestServerSession(t, f)
	handler := desktopAssetHandlerWithAssets(fstest.MapFS{"index.html": {Data: []byte("app")}})

	req := httptest.NewRequest(http.MethodGet, "/media/media-cache/m1/page.html", nil)
	req.Header.Set("Cookie", "session=page")
	rec := httptest.NewRecorder()
	handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK || rec.Body.String() != "bytes of media-cache/m1/page.html" {
		t.Fatalf("media: %d %q", rec.Code, rec.Body.String())
	}
	if csp := rec.Header().Get("Content-Security-Policy"); !strings.HasPrefix(csp, "sandbox") ||
		rec.Header().Get("X-Content-Type-Options") != "nosniff" || rec.Header().Get("Set-Cookie") != "" {
		t.Fatalf("headers: %v", rec.Header())
	}
	if ct := rec.Header().Get("Content-Type"); strings.HasPrefix(ct, "text/html") {
		t.Fatalf("served as %s", ct)
	}

	for _, withHeader := range []bool{false, true} {
		req = httptest.NewRequest(http.MethodPost, composerUploadPath+"?name=a.txt", strings.NewReader("hello"))
		req.Header.Set("Content-Type", "text/plain")
		if withHeader {
			req.Header.Set(composerUploadHeader, "1")
		}
		rec = httptest.NewRecorder()
		handler.ServeHTTP(rec, req)
		if withHeader != (rec.Code == http.StatusOK) {
			t.Fatalf("upload with header %v: %d %s", withHeader, rec.Code, rec.Body.String())
		}
	}
	if !strings.Contains(rec.Body.String(), `"key":"outgoing/server-a.txt"`) {
		t.Fatalf("upload: %s", rec.Body.String())
	}
	_, uploads, cookies := f.seen()
	if strings.Join(uploads, ",") != "a.txt=hello" || len(cookies) != 0 {
		t.Fatalf("uploads %v, cookies %v", uploads, cookies)
	}

	// The page itself is still this app's.
	rec = httptest.NewRecorder()
	handler.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/", nil))
	if rec.Body.String() != "app" {
		t.Fatalf("index: %q", rec.Body.String())
	}
}

// A file the user picks to attach goes on to the server: the page gets the
// server's key, and nothing stays here.
func TestFilesStagedHereGoToTheServer(t *testing.T) {
	f := newFakeMeronServer(t)
	_, s := openTestServerSession(t, f)
	src := filepath.Join(t.TempDir(), "notes.txt")
	if err := os.WriteFile(src, []byte("my notes"), 0o600); err != nil {
		t.Fatal(err)
	}
	staged, err := stageComposerFile(src, "notes.txt", false)
	if err != nil {
		t.Fatal(err)
	}
	localKey := staged["key"].(string)
	localPath, _ := mediaFilePath(localKey)

	result, err := s.stageOnServer(context.Background(), map[string]any{"files": []any{staged}})
	if err != nil {
		t.Fatal(err)
	}
	file := result.(map[string]any)["files"].([]any)[0].(map[string]any)
	if file["key"] != "outgoing/server-notes.txt" || file["digest"] != "server-digest" || file["name"] != "notes.txt" {
		t.Fatalf("staged: %v", file)
	}
	if _, ok := file[localStagedKey]; ok {
		t.Fatalf("the local key reached the page: %v", file)
	}
	if _, err := os.Stat(localPath); !os.IsNotExist(err) {
		t.Fatalf("left here: %v", err)
	}
	if _, uploads, _ := f.seen(); strings.Join(uploads, ",") != "notes.txt=my notes" {
		t.Fatalf("uploads: %v", uploads)
	}

	// A pasted image, answered as a struct.
	key, dest, err := newComposerMediaKey("paste.png", false)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(dest, []byte("png"), 0o600); err != nil {
		t.Fatal(err)
	}
	pasted, err := s.stageOnServer(context.Background(), clipboardImageResult{Filename: "paste.png", Mime: "image/png", Size: 3, Key: key})
	if err != nil {
		t.Fatal(err)
	}
	if m := pasted.(map[string]any); m["key"] != "outgoing/server-paste.png" || m["filename"] != "paste.png" {
		t.Fatalf("pasted: %v", m)
	}
}

// A server's file to save or open here is fetched into the profile's own
// folder of the cache, once; a key can't reach out of it.
func TestServerFilesAreFetchedToActOnHere(t *testing.T) {
	f := newFakeMeronServer(t)
	_, s := openTestServerSession(t, f)
	local, err := s.fetchMedia(context.Background(), "media-cache/m1/report.pdf")
	if err != nil {
		t.Fatal(err)
	}
	if local != "_server/"+s.profile.TokenKey+"/media-cache/m1/report.pdf" || !strings.HasPrefix(s.profile.TokenKey, s.profile.ID+"-") {
		t.Fatalf("local key %q", local)
	}
	path, _ := mediaFilePath(local)
	if data, err := os.ReadFile(path); err != nil || string(data) != "bytes of media-cache/m1/report.pdf" {
		t.Fatalf("fetched: %q %v", data, err)
	}
	if !strings.HasPrefix(path, mediaDir()) {
		t.Fatalf("outside the cache: %s", path)
	}
	secure, err := s.fetchMedia(context.Background(), "e2ee/m2/a.txt")
	if err != nil || secure != secureMediaPrefix+"_server/"+s.profile.TokenKey+"/m2/a.txt" {
		t.Fatalf("secure: %q %v", secure, err)
	}
	// A remote image this app cached is its own.
	cached := "remote-images/0123abcd.png"
	cachedPath, _ := mediaFilePath(cached)
	if err := os.MkdirAll(filepath.Dir(cachedPath), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(cachedPath, []byte("png"), 0o600); err != nil {
		t.Fatal(err)
	}
	if here, err := s.keyHere(context.Background(), cached); err != nil || here != cached {
		t.Fatalf("cached image: %q %v", here, err)
	}
	if here, err := s.keyHere(context.Background(), "_eml/session/a.png"); err != nil || here != "_eml/session/a.png" {
		t.Fatalf("an .eml file's: %q %v", here, err)
	}
	f.mu.Lock()
	asked := strings.Join(f.media, ",")
	f.mu.Unlock()
	if strings.Contains(asked, "remote-images") {
		t.Fatalf("asked the server for %s", asked)
	}
	for _, bad := range []string{"", "../../config/servers.json", "/etc/passwd", "a\\..\\b"} {
		if _, err := s.fetchMedia(context.Background(), bad); err == nil {
			t.Fatalf("%q fetched", bad)
		}
	}
}

// The server's events reach the page, and its new mail is notified; the
// stream is opened again when it drops.
func TestServerEventsAreRelayed(t *testing.T) {
	f := newFakeMeronServer(t)
	c := newServerClient(f.URL, f.token)
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	got := make(chan string, 4)
	f.events <- ": keep-alive\n\n"
	f.events <- `data: {"event":"mail.synced","detail":{"account":"mail-1"}}` + "\n\n"
	f.events <- "data: not json\n\n"
	f.events <- `data: {"event":"mail.newMessages","detail":{"count":2}}` + "\n\n"
	go func() {
		_ = c.events(ctx, true, func(name string, detail any) { got <- fmt.Sprintf("%s %v", name, detail) })
	}()
	for _, want := range []string{"mail.synced map[account:mail-1]", "mail.newMessages map[count:2]"} {
		select {
		case line := <-got:
			if line != want {
				t.Fatalf("event %q, want %q", line, want)
			}
		case <-ctx.Done():
			t.Fatal("no event")
		}
	}
	f.mu.Lock()
	f.revoked = true
	f.mu.Unlock()
	if err := c.events(ctx, true, func(string, any) {}); err != errSignedOut {
		t.Fatalf("revoked stream: %v", err)
	}
}

// A stream takes up where the last ended, to be sent the reminders lost with it.
func TestServerEventsResume(t *testing.T) {
	var asked []string
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked = append(asked, r.Header.Get("Last-Event-ID"))
		_, _ = io.WriteString(w, "data: {\"event\":\"reminder.due\",\"detail\":{}}\nid: 7\n\n")
	}))
	defer server.Close()
	c := newServerClient(server.URL, "device-token")
	for range 2 {
		if err := c.events(context.Background(), true, func(string, any) {}); err != io.EOF {
			t.Fatal(err)
		}
	}
	// Not shown for a while, they start anew.
	for _, reminds := range []bool{false, true} {
		if err := c.events(context.Background(), reminds, func(string, any) {}); err != io.EOF {
			t.Fatal(err)
		}
	}
	if !slices.Equal(asked, []string{"", "7", "", ""}) {
		t.Fatalf("asked from %q", asked)
	}
}

func TestSigningInToAServer(t *testing.T) {
	f := newFakeMeronServer(t)
	if _, _, err := signInToServer(context.Background(), f.URL, "ada", "wrong", "Laptop"); err == nil {
		t.Fatal("signed in with a wrong password")
	}
	token, name, err := signInToServer(context.Background(), f.URL, "ada", "correct horse", "Laptop")
	if err != nil || token != f.token || name != "ada" {
		t.Fatalf("sign-in: %q %q %v", token, name, err)
	}
	info, err := newServerClient(f.URL, "").info(context.Background())
	if err != nil || info.Name != "Studio mail" || info.SignIn != "local" {
		t.Fatalf("info: %+v %v", info, err)
	}
}

// A redirect is never followed: the token goes only to the profile's server.
func TestTheTokenGoesOnlyToItsServer(t *testing.T) {
	var leaked []string
	var mu sync.Mutex
	elsewhere := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		leaked = append(leaked, r.Header.Get("Authorization"))
		mu.Unlock()
	}))
	defer elsewhere.Close()
	redirecting := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, elsewhere.URL+r.URL.Path, http.StatusTemporaryRedirect)
	}))
	defer redirecting.Close()
	c := newServerClient(redirecting.URL, "device-token")
	if _, err := c.call(context.Background(), "mail.threadList", nil); err == nil {
		t.Fatal("a redirect answered")
	}
	if _, err := c.media(context.Background(), "a.png"); err == nil {
		t.Fatal("a redirected file answered")
	}
	mu.Lock()
	defer mu.Unlock()
	if len(leaked) != 0 {
		t.Fatalf("followed: %v", leaked)
	}
}

// The token is the core's, which may wait for the page as the app starts
// (a store another Meron has open): the app's own commands answer
// meanwhile, and the server's wait for the token.
func TestAServerProfileOpensBeforeTheCoreAnswers(t *testing.T) {
	f := newFakeMeronServer(t)
	held := make(chan struct{})
	app, _ := openHeldServerSession(t, f, held)
	if _, err := app.Invoke("system.serverMode", nil); err != nil {
		t.Fatal(err)
	}
	answered := make(chan error, 1)
	go func() {
		_, err := app.Invoke("mail.threadList", nil)
		answered <- err
	}()
	select {
	case err := <-answered:
		t.Fatalf("answered without a token: %v", err)
	case <-time.After(50 * time.Millisecond):
	}
	close(held)
	if err := <-answered; err != nil {
		t.Fatal(err)
	}
}

// A token the core can't give leaves the profile kept, signed in, for
// later: the app opens on this computer's mail meanwhile.
func TestAProfileWhoseTokenCantBeReadIsntSignedOut(t *testing.T) {
	f := newFakeMeronServer(t)
	held := make(chan struct{})
	app, s := openHeldServerSession(t, f, held)
	app.servers.tokens.(*memServerTokens).failGet = true
	close(held)
	if err := s.wait(context.Background()); err != errProfileClosed {
		t.Fatalf("opened: %v", err)
	}
	if _, err := app.Invoke("mail.threadList", nil); err != errProfileClosed {
		t.Fatalf("answered: %v", err)
	}
	if notice := takePageNotice(); notice == nil || notice.Kind != "could_not_open" {
		t.Fatalf("notice: %+v", notice)
	}
	app.servers.tokens.(*memServerTokens).failGet = false
	if list := app.servers.list(); list[0].SignedOut {
		t.Fatal("signed out")
	}
	// This computer's mail opens, not the profile again, and again.
	if openProfileID() != localProfileID {
		t.Fatalf("would open %s", openProfileID())
	}
	openPage(t, "main=1&profile=local")
	if currentServerSession() != nil {
		t.Fatal("opened it again")
	}
}

func TestOversizedServerFilesArentKept(t *testing.T) {
	f := newFakeMeronServer(t)
	_, s := openTestServerSession(t, f)
	limit := maxServerDownload
	maxServerDownload = 4
	t.Cleanup(func() { maxServerDownload = limit })
	if _, err := s.fetchMedia(context.Background(), "media-cache/big.bin"); err == nil {
		t.Fatal("kept a truncated file")
	}
	local, _ := s.localServerMediaKey("media-cache/big.bin")
	path, _ := mediaFilePath(local)
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("left: %v", err)
	}
}

// A notification's click goes to the page only in the sign-in it came
// from, which the notification itself carries; one that came before the
// page listened is asked as the page takes it.
func TestNotificationClicksStayInTheirSignIn(t *testing.T) {
	f := newFakeMeronServer(t)
	app, s := openTestServerSession(t, f)
	thread := "mail-1#INBOX#42"
	if got := profileNotificationThread(localProfileID, thread); got != thread {
		t.Fatalf("this computer's: %q", got)
	}
	carried := profileNotificationThread(s.profile.TokenKey, thread)
	if signIn, got := notificationProfile(carried); signIn != s.profile.TokenKey || got != thread {
		t.Fatalf("server's: %q %q", signIn, got)
	}
	if signIn, got := notificationProfile(thread); signIn != localProfileID || got != thread {
		t.Fatalf("this computer's: %q %q", signIn, got)
	}
	// Not a sign-in's key: the thread's own id, as it was.
	for _, odd := range []string{"../x|" + thread, s.profile.ID + "|" + thread} {
		if signIn, got := notificationProfile(odd); signIn != localProfileID || got != odd {
			t.Fatalf("odd: %q %q", signIn, got)
		}
	}

	// Clicks before the page listened: the server's, this computer's, and
	// one of the profile's sign-in before this one.
	app.openThreadFromNotification("mail-1", carried)
	app.openThreadFromNotification("mail-1", thread)
	app.openThreadFromNotification("mail-1", profileNotificationThread(s.profile.ID+"-00000000", thread))
	clicks := app.consumePendingNotificationClicks()
	if len(clicks) != 1 || clicks[0]["threadId"] != thread || clicks[0][clickSignIn] != "" {
		t.Fatalf("on the server: %v", clicks)
	}
	// A reminder's: of a task made from mail, and of an event.
	app.notificationClickMu.Lock()
	app.notificationClickListened = false
	app.notificationClickMu.Unlock()
	app.openThreadFromNotification(reminderNotificationAccount, carried)
	app.openThreadFromNotification(reminderNotificationAccount, "calendar")
	if clicks := app.consumePendingNotificationClicks(); len(clicks) != 1 || clicks[0]["threadId"] != thread {
		t.Fatalf("reminders: %v", clicks)
	}
	s.close()
	if _, ok := clickForOpenProfile(map[string]string{"threadId": thread}); !ok {
		t.Fatal("this computer's held back")
	}
	if _, ok := clickForOpenProfile(map[string]string{"threadId": thread, clickSignIn: s.profile.TokenKey}); ok {
		t.Fatal("the server's let through")
	}
}

// A server that doesn't answer is asked once for everyone waiting, and
// again a while later.
func TestAServerThatDoesntAnswerIsAskedOnce(t *testing.T) {
	var asked atomic.Int32
	quiet := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked.Add(1)
		http.Error(w, "down", http.StatusBadGateway)
	}))
	defer quiet.Close()
	isolatedMedia(t)
	s := newServerSession(&App{}, serverProfile{ID: "server-0123456789abcdef"}, newServerClient(quiet.URL, "device-token"))
	defer s.cancel()
	for range 3 {
		if _, err := s.serverTakes("mail.threadList"); err == nil {
			t.Fatal("answered")
		}
	}
	if asked.Load() != 1 {
		t.Fatalf("asked %d times", asked.Load())
	}
	s.infoMu.Lock()
	s.infoRetry = time.Time{}
	s.infoMu.Unlock()
	_, _ = s.serverTakes("mail.threadList")
	if asked.Load() != 2 {
		t.Fatalf("not asked again: %d", asked.Load())
	}
}

// Files go to and come from the server only once it has the token: a
// request without would end the session.
func TestServerFilesWaitForTheToken(t *testing.T) {
	f := newFakeMeronServer(t)
	held := make(chan struct{})
	_, s := openHeldServerSession(t, f, held)
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	if _, err := s.fetchMedia(ctx, "media-cache/a.pdf"); err == nil {
		t.Fatal("fetched without a token")
	}
	if err := s.uploadStaged(ctx, map[string]any{"key": "outgoing/a.txt"}); err == nil {
		t.Fatal("uploaded without a token")
	}
	close(held)
	if _, err := s.fetchMedia(context.Background(), "media-cache/a.pdf"); err != nil {
		t.Fatal(err)
	}
	if s.ended.Load() {
		t.Fatal("ended")
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	for _, auth := range f.authSeen {
		if auth != "Bearer "+f.token {
			t.Fatalf("asked with %q", auth)
		}
	}
}

// The core's own state reaches the page on a server profile: its startup
// questions are the page's to answer.
func TestTheCoresLifecycleReachesAServerProfilesPage(t *testing.T) {
	for _, name := range []string{"ready", "core.inUse", "core.newerSchema", "core.fatal", "core.migrating", "core.keychainWait"} {
		if !isCoreLifecycleEvent(name) {
			t.Fatalf("%s held back", name)
		}
	}
	for _, name := range []string{"mail.newMessages", "mail.synced", "calendar.changed", "sync.status"} {
		if isCoreLifecycleEvent(name) {
			t.Fatalf("%s let through", name)
		}
	}
}

// A batch the server took only part of is let go on the server too.
func TestAPartlyStagedBatchIsReleased(t *testing.T) {
	f := newFakeMeronServer(t)
	_, s := openTestServerSession(t, f)
	var files []any
	for _, name := range []string{"ok.txt", "fail.txt"} {
		src := filepath.Join(t.TempDir(), name)
		if err := os.WriteFile(src, []byte(name), 0o600); err != nil {
			t.Fatal(err)
		}
		staged, err := stageComposerFile(src, name, false)
		if err != nil {
			t.Fatal(err)
		}
		files = append(files, staged)
	}
	if _, err := s.stageOnServer(context.Background(), map[string]any{"files": files}); err == nil || !strings.Contains(err.Error(), "no room") {
		t.Fatalf("staged: %v", err)
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	last := len(f.calls) - 1
	if last < 0 || f.calls[last] != "composer.releaseFiles" || fmt.Sprint(f.params[last]["keys"]) != "[outgoing/server-ok.txt]" {
		t.Fatalf("calls %v %v", f.calls, f.params)
	}
}

// Signing in again starts another folder of fetched files: what the server
// gives may have changed with the sign-in.
func TestASignInHasItsOwnFetchedFiles(t *testing.T) {
	f := newFakeMeronServer(t)
	app, s := openTestServerSession(t, f)
	first, _ := s.localServerMediaKey("media-cache/a.pdf")
	added, err := app.servers.add(f.URL, "ada", "other-token", "", "", s.profile.ID)
	if err != nil {
		t.Fatal(err)
	}
	again := newServerSession(app, added.Profile, newServerClient(f.URL, "other-token"))
	t.Cleanup(again.cancel)
	second, _ := again.localServerMediaKey("media-cache/a.pdf")
	if added.Profile.ID != s.profile.ID || first == second {
		t.Fatalf("%s: %q, %q", added.Profile.ID, first, second)
	}
}

// A transfer through the page's /media/ stops as the session ends.
func TestRelayedTransfersEndWithTheSession(t *testing.T) {
	f := newFakeMeronServer(t)
	_, s := openTestServerSession(t, f)
	handler := desktopAssetHandlerWithAssets(fstest.MapFS{"index.html": {Data: []byte("app")}})
	done := make(chan struct{})
	go func() {
		defer close(done)
		handler.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest(http.MethodGet, "/media/media-cache/slow", nil))
	}()
	for {
		f.mu.Lock()
		asked := len(f.media)
		f.mu.Unlock()
		if asked > 0 {
			break
		}
		time.Sleep(5 * time.Millisecond)
	}
	s.close()
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		t.Fatal("the transfer went on")
	}
}

// A feed account's OPML is the server's: it is asked for before any dialog.
func TestExportsTheServersFeeds(t *testing.T) {
	f := newFakeMeronServer(t)
	a, s := openTestServerSession(t, f)
	_, err := a.invokeOnServer(context.Background(), s, "rss.exportOpml", map[string]any{"account": "rss-1"})
	if err == nil || err.Error() != "no feeds to export" {
		t.Fatalf("export: %v", err)
	}
	if calls, _, _ := f.seen(); !slices.Contains(calls, "rss.exportOpml") {
		t.Fatalf("the server was asked for %v", calls)
	}
}
