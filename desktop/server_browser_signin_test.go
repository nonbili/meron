package meron

import (
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"
)

// newBrowserServer is a server whose users sign in through the browser: its
// one code is "good", for the challenge the app last sent.
func newBrowserServer(t *testing.T, asked *url.Values) (*httptest.Server, chan string) {
	t.Helper()
	signOuts := make(chan string, 4)
	mux := http.NewServeMux()
	mux.HandleFunc("GET /api/info", func(w http.ResponseWriter, _ *http.Request) {
		_ = json.NewEncoder(w).Encode(map[string]any{"server": "meron", "api": 1, "name": "Studio mail", "sign_in": "oidc", "mailbox_hosts": "any"})
	})
	mux.HandleFunc("POST /api/sign-in/code", func(w http.ResponseWriter, r *http.Request) {
		var body map[string]string
		_ = json.NewDecoder(r.Body).Decode(&body)
		sum := sha256.Sum256([]byte(body["code_verifier"]))
		if body["code"] != "good" || base64.RawURLEncoding.EncodeToString(sum[:]) != asked.Get("code_challenge") {
			http.Error(w, `{"error":"This sign-in expired. Try again."}`, http.StatusBadRequest)
			return
		}
		_ = json.NewEncoder(w).Encode(map[string]string{"token": "device-token", "name": "ada@example.com"})
	})
	mux.HandleFunc("POST /api/sign-out", func(_ http.ResponseWriter, r *http.Request) {
		signOuts <- r.Header.Get("Authorization")
	})
	server := httptest.NewServer(mux)
	t.Cleanup(server.Close)
	return server, signOuts
}

// browse has visit act as the user's browser.
func browse(t *testing.T, visit func(address string)) {
	t.Helper()
	before := openInBrowser
	openInBrowser = func(_ *App, address string) error { go visit(address); return nil }
	t.Cleanup(func() { openInBrowser = before })
}

func visitLoopback(t *testing.T, asked url.Values, state, code string) (int, string) {
	t.Helper()
	response, err := http.Get(asked.Get("redirect_uri") + "/?" + url.Values{"state": {state}, "code": {code}}.Encode())
	if err != nil {
		t.Error(err)
		return 0, ""
	}
	defer func() { _ = response.Body.Close() }()
	body, _ := io.ReadAll(response.Body)
	return response.StatusCode, string(body)
}

func TestSigningInToAServerThroughTheBrowser(t *testing.T) {
	var asked url.Values
	server, _ := newBrowserServer(t, &asked)
	app := newProfilesApp(t)
	code := "good"
	pages := make(chan string, 4)
	browse(t, func(address string) {
		u, _ := url.Parse(address)
		if u.Scheme+"://"+u.Host+u.Path != server.URL+"/sign-in/app" {
			t.Errorf("opened %s", address)
		}
		asked = u.Query()
		if asked.Get("device") != deviceName() || !strings.HasPrefix(asked.Get("redirect_uri"), "http://127.0.0.1:") {
			t.Errorf("asked %v", asked)
		}
		// Another page's guess at the address ends nothing.
		if status, _ := visitLoopback(t, asked, "guess", "good"); status != http.StatusBadRequest {
			t.Errorf("a wrong state: %d", status)
		}
		_, page := visitLoopback(t, asked, asked.Get("state"), code)
		pages <- page
	})
	added, err := app.Invoke("profile.addServer", map[string]any{"url": server.URL})
	if err != nil {
		t.Fatal(err)
	}
	if page := <-pages; !strings.Contains(page, "Signed in") {
		t.Fatalf("page: %s", page)
	}
	profiles := app.servers.list()
	if len(profiles) != 1 || profiles[0].SignedInAs != "ada@example.com" || profiles[0].SignedOut || profiles[0].ID != added.(map[string]any)["id"] {
		t.Fatalf("profiles: %+v", profiles)
	}

	code = "bad"
	if _, err := app.Invoke("profile.addServer", map[string]any{"url": server.URL}); err == nil || !strings.Contains(err.Error(), "expired") {
		t.Fatalf("a bad code: %v", err)
	}
	if page := <-pages; !strings.Contains(page, "failed") {
		t.Fatalf("page: %s", page)
	}
}

func TestACancelledBrowserSignInAddsNothing(t *testing.T) {
	var asked url.Values
	server, _ := newBrowserServer(t, &asked)
	app := newProfilesApp(t)
	opened := make(chan string, 2)
	browse(t, func(address string) { opened <- address })
	failed := make(chan error, 2)
	add := func() {
		_, err := app.Invoke("profile.addServer", map[string]any{"url": server.URL})
		failed <- err
	}
	go add()
	first, _ := url.Parse(<-opened)
	// Another takes its place.
	go add()
	<-opened
	for range 2 {
		select {
		case err := <-failed:
			if err == nil || err.Error() != errSignInCancelled.Error() {
				t.Fatalf("ended with %v", err)
			}
		case <-time.After(5 * time.Second):
			t.Fatal("still waiting")
		}
		if _, err := app.Invoke("profile.cancelSignIn", nil); err != nil {
			t.Fatal(err)
		}
	}
	waitFor(t, "closed listener", func() bool {
		response, err := http.Get(first.Query().Get("redirect_uri"))
		if err == nil {
			_ = response.Body.Close()
		}
		return err != nil
	})
	if len(app.servers.list()) != 0 {
		t.Fatal("a profile was added")
	}
}

// A code swapped just as the user gives up leaves no device signed in.
func TestABrowserSignInFinishedTooLateIsGivenUp(t *testing.T) {
	var asked url.Values
	server, signOuts := newBrowserServer(t, &asked)
	app := newProfilesApp(t)
	reached, release := make(chan struct{}), make(chan struct{})
	slow := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/api/sign-in/code" {
			body, _ := io.ReadAll(r.Body)
			close(reached)
			<-release
			// Past the app's giving up: the server made the token all the same.
			response, err := http.Post(server.URL+r.URL.Path, "application/json", strings.NewReader(string(body)))
			if err == nil {
				defer func() { _ = response.Body.Close() }()
				_, _ = io.Copy(w, response.Body)
			}
			return
		}
		server.Config.Handler.ServeHTTP(w, r)
	}))
	t.Cleanup(slow.Close)
	browse(t, func(address string) {
		u, _ := url.Parse(address)
		asked = u.Query()
		visitLoopback(t, asked, asked.Get("state"), "good")
	})
	ended := make(chan error, 1)
	go func() {
		_, _, err := app.signInInBrowser(context.Background(), slow.URL, "Computer")
		ended <- err
	}()
	<-reached
	app.cancelBrowserSignIn()
	if err := <-ended; err == nil {
		t.Fatal("signed in though cancelled")
	}
	close(release)
	select {
	case token := <-signOuts:
		if token != "Bearer device-token" {
			t.Fatalf("gave up %q", token)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the late token wasn't given up")
	}
}
