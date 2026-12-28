package main

import (
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"html"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"testing"
	"time"
)

const (
	appVerifier = "the app's secret, which only it holds"
	appState    = "app-state-0123456789"
	appRedirect = "http://127.0.0.1:4567"
)

func appStartQuery() url.Values {
	sum := sha256.Sum256([]byte(appVerifier))
	return url.Values{
		"redirect_uri": {appRedirect}, "state": {appState}, "device": {"Ada's <phone>"},
		"code_challenge": {base64.RawURLEncoding.EncodeToString(sum[:])},
	}
}

var continueLink = regexp.MustCompile(`<a href="([^"]+)">Continue</a>`)

// appCodeFor signs an app in as far as its code.
func appCodeFor(g *gateway, p *provider) string {
	g.t.Helper()
	client := g.client()
	response, body := g.get(client, appStartPath+"?"+appStartQuery().Encode())
	to, err := response.Location()
	if err != nil {
		g.t.Fatalf("start: %d %s", response.StatusCode, body)
	}
	p.asked = to.Query()
	response, body = g.get(client, callback(p.asked.Get("state")))
	link := continueLink.FindStringSubmatch(body)
	if response.StatusCode != http.StatusOK || link == nil || !strings.Contains(body, "Ada&#39;s &lt;phone&gt;") || !strings.Contains(body, "ada@example.com") {
		g.t.Fatalf("callback: %d %s", response.StatusCode, body)
	}
	if hasSession(g, client) {
		g.t.Fatal("the browser is signed in too")
	}
	at, err := url.Parse(html.UnescapeString(link[1]))
	if err != nil || at.Scheme+"://"+at.Host+at.Path != appRedirect+"/" || at.Query().Get("state") != appState {
		g.t.Fatalf("back to %v", at)
	}
	return at.Query().Get("code")
}

func (g *gateway) swap(code, verifier string) (int, map[string]string) {
	g.t.Helper()
	body, _ := json.Marshal(map[string]string{"code": code, "code_verifier": verifier})
	response, err := http.Post(g.server.URL+"/api/sign-in/code", "application/json", strings.NewReader(string(body)))
	if err != nil {
		g.t.Fatal(err)
	}
	defer func() { _ = response.Body.Close() }()
	var answer map[string]string
	if err := json.NewDecoder(response.Body).Decode(&answer); err != nil {
		g.t.Fatal(err)
	}
	return response.StatusCode, answer
}

func TestAppSignsInThroughTheBrowser(t *testing.T) {
	p := newProvider(t)
	g := oidcGateway(t, p)
	code := appCodeFor(g, p)
	status, answer := g.swap(code, appVerifier)
	if status != http.StatusOK || answer["name"] != "ada@example.com" || answer["token"] == "" {
		t.Fatalf("swap: %d %v", status, answer)
	}
	if status, _ := g.call(http.DefaultClient, "system.check", func(r *http.Request) {
		r.Header.Set("Authorization", "Bearer "+answer["token"])
	}); status != http.StatusOK {
		t.Fatalf("call with the token: %d", status)
	}
	if session, ok := g.srv.devices.get(answer["token"]); !ok || session.Device != "Ada's <phone>" {
		t.Fatalf("session: %+v", session)
	}
	// Good once.
	if status, answer := g.swap(code, appVerifier); status != http.StatusBadRequest {
		t.Fatalf("swapped again: %d %v", status, answer)
	}

	// Without the app's secret a code is no good, and is used up.
	code = appCodeFor(g, p)
	if status, _ := g.swap(code, "a guess"); status != http.StatusBadRequest {
		t.Fatalf("swapped without the secret: %d", status)
	}
	if status, _ := g.swap(code, appVerifier); status != http.StatusBadRequest {
		t.Fatalf("a code guessed at is still good: %d", status)
	}

	// Nor is one of a user removed meanwhile.
	code = appCodeFor(g, p)
	user, err := g.users.signInOIDC(p.server.URL, p.subject, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := g.users.removeUser("id:" + user.ID); err != nil {
		t.Fatal(err)
	}
	if status, _ := g.swap(code, appVerifier); status != http.StatusBadRequest {
		t.Fatalf("a removed user signed in: %d", status)
	}
}

func TestAppSignInRequests(t *testing.T) {
	if parseAppSignIn(appStartQuery()) == nil {
		t.Fatal("a good request is refused")
	}
	for name, value := range map[string][2]string{
		"another host":    {"redirect_uri", "http://evil.example.com:4567"},
		"another scheme":  {"redirect_uri", "javascript:alert(1)"},
		"no redirect":     {"redirect_uri", ""},
		"short state":     {"state", "s"},
		"markup in state": {"state", `"><script>alert(1)</script>`},
		"no challenge":    {"code_challenge", ""},
		"device":          {"device", "a\nb"},
	} {
		query := appStartQuery()
		query.Set(value[0], value[1])
		if parseAppSignIn(query) != nil {
			t.Errorf("%s: taken", name)
		}
	}
	// Only where users sign in at a provider.
	g := newGateway(t, "/nonexistent")
	if response, _ := g.get(g.client(), appStartPath+"?"+appStartQuery().Encode()); response.StatusCode == http.StatusOK && response.Header.Get("Location") != "/sign-in" {
		t.Fatalf("without a provider: %d", response.StatusCode)
	}
	if response, err := http.Post(g.server.URL+"/api/sign-in/code", "application/json", strings.NewReader("{}")); err != nil || response.StatusCode < 400 {
		t.Fatalf("swap without a provider: %v %v", response, err)
	}
}

func TestAppCodesEnd(t *testing.T) {
	var codes appCodes
	now := time.Now()
	sum := sha256.Sum256([]byte("v"))
	code := appCode{user: "u", challenge: base64.RawURLEncoding.EncodeToString(sum[:])}
	first := codes.add(code, now)
	if _, ok := codes.take(first, "v", now.Add(appCodeLife)); ok {
		t.Fatal("an old code is good")
	}
	first = codes.add(code, now)
	for i := range maxAppCodes {
		codes.add(code, now.Add(time.Duration(i+1)*time.Microsecond))
	}
	if len(codes.byCode) != maxAppCodes {
		t.Fatalf("%d codes kept", len(codes.byCode))
	}
	if _, ok := codes.take(first, "v", now); ok {
		t.Fatal("the oldest stayed")
	}
}
