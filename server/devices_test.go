package main

import (
	"bufio"
	"context"
	"encoding/json"
	"net/http"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// deviceSignIn posts to /api/sign-in as an app does.
func (g *gateway) deviceSignIn(body string) (int, map[string]string) {
	g.t.Helper()
	request, _ := http.NewRequest("POST", g.server.URL+"/api/sign-in", strings.NewReader(body))
	request.Header.Set("Content-Type", "application/json")
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		g.t.Fatal(err)
	}
	defer func() { _ = response.Body.Close() }()
	var out map[string]string
	_ = json.NewDecoder(response.Body).Decode(&out)
	return response.StatusCode, out
}

// appRequest sends a request as an app does: its token, and none of the
// headers a browser adds.
func (g *gateway) appRequest(method, path, token, body string, client *http.Client) (int, map[string]json.RawMessage) {
	g.t.Helper()
	request, _ := http.NewRequest(method, g.server.URL+path, strings.NewReader(body))
	if token != "" {
		request.Header.Set("Authorization", "Bearer "+token)
	}
	if client == nil {
		client = http.DefaultClient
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

// An app signs in with JSON, gets a token of its device's, calls with it
// alone, and gives it up.
func TestDeviceSignsInCallsAndSignsOut(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	if status, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"wrong"}`); status != http.StatusUnauthorized || out["error"] != "Wrong email or password." {
		t.Fatalf("wrong password: %d %v", status, out)
	}
	request, _ := http.NewRequest("POST", g.server.URL+"/api/sign-in", strings.NewReader(`{"name":"user1@mail.localhost","password":"user1password"}`))
	request.Header.Set("Content-Type", "text/plain")
	if response, err := http.DefaultClient.Do(request); err != nil || response.StatusCode != http.StatusUnsupportedMediaType {
		t.Fatalf("a form's body: %v %v", response.StatusCode, err)
	}
	if status, _ := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"user1password","device":"a\nb"}`); status != http.StatusBadRequest {
		t.Fatalf("a device name with a newline: %d", status)
	}

	status, out := g.deviceSignIn(`{"name":" user1@mail.localhost ","password":"user1password","device":"Ada's phone"}`)
	token := out["token"]
	if status != http.StatusOK || !validToken(token) || out["name"] != "user1@mail.localhost" {
		t.Fatalf("sign-in: %d %v", status, out)
	}
	call := `{"method":"system.check","params":{}}`
	if status, out := g.appRequest("POST", "/api/call", token, call, nil); status != http.StatusOK {
		t.Fatalf("call with the token: %d %s", status, out["error"])
	}
	if status, _ := g.appRequest("POST", "/api/call", "", call, nil); status != http.StatusForbidden {
		t.Fatalf("call without it: %d", status)
	}
	if status, _ := g.appRequest("POST", "/api/call", strings.Repeat("x", 43), call, nil); status != http.StatusUnauthorized {
		t.Fatalf("call with a made-up token: %d", status)
	}
	session, ok := g.srv.devices.get(token)
	if !ok || session.Device != "Ada's phone" || session.User != g.userID("user1@mail.localhost") {
		t.Fatalf("session: %+v", session)
	}
	// A device's token is no cookie, nor a cookie a token.
	if _, ok := g.srv.sessions.get(token); ok {
		t.Fatal("the token opens a browser's session")
	}

	if status, _ := g.appRequest("POST", "/api/sign-out", token, "", nil); status != http.StatusOK {
		t.Fatalf("sign-out: %d", status)
	}
	if status, _ := g.appRequest("POST", "/api/call", token, call, nil); status != http.StatusUnauthorized {
		t.Fatalf("after sign-out: %d", status)
	}
}

// A request with a bearer token is the device's: a cookie it also carries
// doesn't stand in for a token that doesn't work. A proxy's Basic
// credentials leave a browser's request a browser's.
func TestBearerTokenNeverFallsBackToTheCookie(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	call := `{"method":"system.check","params":{}}`
	if status, _ := g.appRequest("POST", "/api/call", strings.Repeat("x", 43), call, client); status != http.StatusUnauthorized {
		t.Fatalf("a bad token with a good cookie: %d", status)
	}
	if status, out := g.call(client, "system.check", func(r *http.Request) { r.Header.Set("Authorization", "Basic dXNlcjpwYXNz") }); status != http.StatusOK {
		t.Fatalf("a browser behind a proxy's Basic auth: %d %s", status, out["error"])
	}
	if status, _ := g.call(client, "system.check", func(r *http.Request) {
		r.Header.Set("Authorization", "Basic dXNlcjpwYXNz")
		r.Header.Set("Origin", "https://elsewhere.example")
	}); status != http.StatusForbidden {
		t.Fatalf("another site's page, with Basic auth: %d", status)
	}
}

// The event stream takes a device's token too, and starts by saying it
// opened, for the device to read again what it may have missed.
func TestDeviceOpensTheEventStream(t *testing.T) {
	g := newGateway(t, "/nonexistent", func(cfg *Config) { cfg.MaxWatchers = 0 })
	_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"user1password"}`)
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	request, _ := http.NewRequestWithContext(ctx, "GET", g.server.URL+"/api/events", nil)
	request.Header.Set("Authorization", "Bearer "+out["token"])
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = response.Body.Close() }()
	if response.StatusCode != http.StatusOK || response.Header.Get("Content-Type") != "text/event-stream" {
		t.Fatalf("events: %d %s", response.StatusCode, response.Header.Get("Content-Type"))
	}
	first, err := bufio.NewReader(response.Body).ReadString('\n')
	if err != nil || first != "data: "+streamOpenedLine+"\n" {
		t.Fatalf("first line: %q %v", first, err)
	}
}

// Sign-ins from apps count against the same limits as the web form's.
func TestDeviceSignInIsRateLimited(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	for range 10 {
		g.deviceSignIn(`{"name":"user1@mail.localhost","password":"wrong"}`)
	}
	if status, _ := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"user1password"}`); status != http.StatusTooManyRequests {
		t.Fatalf("after 10 attempts: %d", status)
	}
}

// A user of the gateway's own signs an app in with their user name.
func TestLocalUserSignsInADevice(t *testing.T) {
	g := localGateway(t, "/nonexistent")
	status, out := g.deviceSignIn(`{"name":"ADA","password":"ada password","device":"Tablet"}`)
	if status != http.StatusOK || out["name"] != "ada" {
		t.Fatalf("%d %v", status, out)
	}
}

// A device's session outlasts a gateway restart, and a browser's idle
// timeout: it is kept apart from browsers', for its own.
func TestDeviceSessionsLastAndSurviveRestarts(t *testing.T) {
	users, cfg := testUsers(t)
	user, err := users.signIn(cfg, "user1@mail.localhost")
	if err != nil {
		t.Fatal(err)
	}
	now := time.Unix(1_800_000_000, 0)
	lookup := func(email, id string) (*User, error) { return users.find(cfg, email, id) }
	devices := func() *Sessions {
		s := newSessions(deviceIdle, newDeviceStore(users.data, users.keys), lookup)
		s.maxLife = maxDeviceLife
		s.now = func() time.Time { return now }
		return s
	}
	token := devices().create(user.ID, "user1@mail.localhost", "Phone", user.Accounts, "pw")
	if !strings.HasPrefix(newDeviceStore(users.data, users.keys).path(token), filepath.Join(users.data, "devices")) {
		t.Fatal("not kept under devices/")
	}
	now = now.Add(30 * 24 * time.Hour)
	session, ok := devices().get(token)
	if !ok || session.Device != "Phone" || session.User != user.ID {
		t.Fatalf("a month later, after a restart: %+v %v", session, ok)
	}
	browsers := newSessions(time.Hour, newSessionStore(users.data, users.keys), lookup)
	if _, ok := browsers.get(token); ok {
		t.Fatal("a device's token opens a browser's session")
	}
	now = now.Add(deviceIdle + time.Hour)
	if _, ok := devices().get(token); ok {
		t.Fatal("still signed in after deviceIdle unused")
	}
}
