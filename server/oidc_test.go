package main

import (
	"bytes"
	"context"
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"math/big"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"strings"
	"testing"
	"time"
)

// provider is an OpenID Connect provider that signs in whoever subject and
// email say, without asking.
type provider struct {
	t      *testing.T
	server *httptest.Server
	key    *rsa.PrivateKey
	// claims edits an ID token's claims before it is signed.
	claims         func(map[string]any)
	subject, email string
	// asked is the authorization request the next code answers.
	asked url.Values
	// swapped counts the codes swapped for a token.
	swapped int
}

func newProvider(t *testing.T) *provider {
	t.Helper()
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	p := &provider{t: t, key: key, subject: "subject-1", email: "ada@example.com"}
	mux := http.NewServeMux()
	mux.HandleFunc("GET /.well-known/openid-configuration", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, http.StatusOK, map[string]any{
			"issuer":                                p.server.URL,
			"authorization_endpoint":                p.server.URL + "/authorize",
			"token_endpoint":                        p.server.URL + "/token",
			"jwks_uri":                              p.server.URL + "/keys",
			"id_token_signing_alg_values_supported": []string{"RS256"},
		})
	})
	mux.HandleFunc("GET /keys", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, http.StatusOK, map[string]any{"keys": []any{map[string]any{
			"kty": "RSA", "alg": "RS256", "use": "sig", "kid": "k",
			"n": base64.RawURLEncoding.EncodeToString(key.N.Bytes()),
			"e": base64.RawURLEncoding.EncodeToString(big.NewInt(int64(key.E)).Bytes()),
		}}})
	})
	mux.HandleFunc("POST /token", func(w http.ResponseWriter, r *http.Request) {
		id, secret, _ := r.BasicAuth()
		// Form-encoded in the header (RFC 6749, 2.3.1).
		secret, _ = url.QueryUnescape(secret)
		challenge := sha256.Sum256([]byte(r.PostFormValue("code_verifier")))
		if id != "meron" || secret != "client secret" || r.PostFormValue("code") != "the-code" ||
			r.PostFormValue("redirect_uri") != p.asked.Get("redirect_uri") ||
			base64.RawURLEncoding.EncodeToString(challenge[:]) != p.asked.Get("code_challenge") {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_grant"})
			return
		}
		p.swapped++
		writeJSON(w, http.StatusOK, map[string]any{"access_token": "a", "token_type": "Bearer", "id_token": p.idToken()})
	})
	p.server = httptest.NewServer(mux)
	t.Cleanup(p.server.Close)
	return p
}

func (p *provider) idToken() string {
	claims := map[string]any{
		"iss": p.server.URL, "aud": "meron", "sub": p.subject, "email": p.email,
		"nonce": p.asked.Get("nonce"), "iat": time.Now().Unix(), "exp": time.Now().Add(time.Minute).Unix(),
	}
	if p.claims != nil {
		p.claims(claims)
	}
	payload, _ := json.Marshal(claims)
	encode := base64.RawURLEncoding.EncodeToString
	signed := encode([]byte(`{"alg":"RS256","kid":"k"}`)) + "." + encode(payload)
	sum := sha256.Sum256([]byte(signed))
	signature, err := rsa.SignPKCS1v15(rand.Reader, p.key, crypto.SHA256, sum[:])
	if err != nil {
		p.t.Error(err)
	}
	return signed + "." + encode(signature)
}

func oidcGateway(t *testing.T, p *provider) *gateway {
	t.Helper()
	return newGateway(t, "/nonexistent", func(cfg *Config) {
		cfg.SignIn = signInOIDC
		cfg.MailboxHosts = mailboxHostsConfigured
		cfg.OIDC = OIDCConfig{Issuer: p.server.URL, ClientID: "meron", ClientSecret: "client secret", PublicURL: "https://mail.example.com"}
	})
}

func (g *gateway) get(client *http.Client, path string) (*http.Response, string) {
	g.t.Helper()
	response, err := client.Get(g.server.URL + path)
	if err != nil {
		g.t.Fatal(err)
	}
	defer func() { _ = response.Body.Close() }()
	body, err := io.ReadAll(response.Body)
	if err != nil {
		g.t.Fatal(err)
	}
	return response, string(body)
}

// start begins a sign-in, and returns the state to answer with.
func (p *provider) start(g *gateway, client *http.Client) string {
	p.t.Helper()
	response, _ := g.get(client, oidcStartPath)
	to, err := response.Location()
	if err != nil || response.StatusCode != http.StatusSeeOther || !strings.HasPrefix(to.String(), p.server.URL+"/authorize?") {
		p.t.Fatalf("start: %d to %v (%v)", response.StatusCode, to, err)
	}
	p.asked = to.Query()
	return p.asked.Get("state")
}

func callback(state string) string {
	return oidcCallbackPath + "?" + url.Values{"code": {"the-code"}, "state": {state}}.Encode()
}

func hasSession(g *gateway, client *http.Client) bool {
	at, _ := url.Parse(g.server.URL)
	for _, cookie := range client.Jar.Cookies(at) {
		if cookie.Name == sessionCookie {
			return true
		}
	}
	return false
}

func TestOIDCSignIn(t *testing.T) {
	p := newProvider(t)
	g := oidcGateway(t, p)
	client := g.client()
	if _, body := g.get(client, "/sign-in"); !strings.Contains(body, oidcStartPath) || strings.Contains(body, "password") {
		t.Fatalf("sign-in page: %s", body)
	}
	state := p.start(g, client)
	if p.asked.Get("redirect_uri") != "https://mail.example.com"+oidcCallbackPath || p.asked.Get("code_challenge_method") != "S256" {
		t.Fatalf("asked %v", p.asked)
	}
	response, body := g.get(client, callback(state))
	if response.StatusCode != http.StatusSeeOther || response.Header.Get("Location") != "/" || !hasSession(g, client) {
		t.Fatalf("callback: %d %s", response.StatusCode, body)
	}
	if status, _ := g.call(client, "system.check", nil); status != http.StatusOK {
		t.Fatalf("call: %d", status)
	}
	if g.srv.serverInfo().SignIn != "oidc" {
		t.Fatal("info doesn't say oidc")
	}
	// Used once: the same answer again signs no one in.
	if response, _ := g.get(client, callback(state)); response.StatusCode != http.StatusBadRequest {
		t.Fatalf("callback again: %d", response.StatusCode)
	}

	// The subject says who it is, not the address.
	first, err := g.users.signInOIDC(p.server.URL, "subject-1", "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	p.email = "ada@new.example.com"
	again := g.client()
	g.get(again, callback(p.start(g, again)))
	p.subject = "subject-2"
	other := g.client()
	g.get(other, callback(p.start(g, other)))
	var list bytes.Buffer
	if err := listUsers(g.users, &list); err != nil {
		t.Fatal(err)
	}
	if lines := strings.Count(list.String(), "ada@new.example.com\t"); lines != 2 || !strings.Contains(list.String(), first.ID) {
		t.Fatalf("users:\n%s", list.String())
	}
}

func TestOIDCRefusals(t *testing.T) {
	stranger, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	for name, test := range map[string]struct {
		claims   func(map[string]any)
		sabotage func(p *provider)
		path     func(state string) string
		// elsewhere answers in a browser that didn't start the sign-in.
		elsewhere bool
	}{
		"another browser":  {elsewhere: true},
		"wrong state":      {path: func(string) string { return callback("other") }},
		"no state":         {path: func(string) string { return oidcCallbackPath + "?code=the-code" }},
		"wrong code":       {path: func(state string) string { return oidcCallbackPath + "?code=other&state=" + state }},
		"refused":          {path: func(state string) string { return oidcCallbackPath + "?error=access_denied&state=" + state }},
		"another provider": {path: func(state string) string { return callback(state) + "&iss=https%3A%2F%2Fevil.example.com" }},
		"nonce":            {claims: func(c map[string]any) { c["nonce"] = "other" }},
		"no nonce":         {claims: func(c map[string]any) { delete(c, "nonce") }},
		"audience":         {claims: func(c map[string]any) { c["aud"] = "other" }},
		"issuer":           {claims: func(c map[string]any) { c["iss"] = "https://evil.example.com" }},
		"expired":          {claims: func(c map[string]any) { c["exp"] = time.Now().Add(-time.Hour).Unix() }},
		"no subject":       {claims: func(c map[string]any) { delete(c, "sub") }},
		"signature":        {sabotage: func(p *provider) { p.key = stranger }},
	} {
		t.Run(name, func(t *testing.T) {
			p := newProvider(t)
			p.claims = test.claims
			g := oidcGateway(t, p)
			client := g.client()
			state := p.start(g, client)
			if test.sabotage != nil {
				test.sabotage(p)
			}
			path := callback(state)
			if test.path != nil {
				path = test.path(state)
			}
			if test.elsewhere {
				client = g.client()
			}
			response, _ := g.get(client, path)
			if response.StatusCode < 400 || hasSession(g, client) {
				t.Fatalf("signed in: %d", response.StatusCode)
			}
			// Those of a bad ID token are refused for it, the rest before one
			// is given.
			badToken := test.claims != nil || test.sabotage != nil
			if (p.swapped == 1) != badToken {
				t.Fatalf("%d codes swapped", p.swapped)
			}
			var list bytes.Buffer
			if err := listUsers(g.users, &list); err != nil || list.Len() != 0 {
				t.Fatalf("made a user: %s %v", &list, err)
			}
		})
	}
}

// A sign-in kept too long is no good, whoever's cookie holds it.
func TestOIDCFlowExpires(t *testing.T) {
	keys, err := loadKeys(t.TempDir() + "/master.key")
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now()
	sealed, err := keys.sealFlow(oidcFlow{State: "s", Expires: now.Add(oidcFlowLife).Unix()})
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := keys.openFlow(sealed, now); !ok {
		t.Fatal("a fresh sign-in is refused")
	}
	if _, ok := keys.openFlow(sealed, now.Add(oidcFlowLife+time.Second)); ok {
		t.Fatal("an old sign-in is taken")
	}
}

// With a provider, a password signs no one in, not even a mailbox's.
func TestOIDCTakesNoPasswords(t *testing.T) {
	g := oidcGateway(t, newProvider(t))
	client := g.client()
	if response := g.signIn(client, "user1@mail.localhost", "user1password"); response.StatusCode != http.StatusForbidden || hasSession(g, client) {
		t.Fatalf("web sign-in: %d", response.StatusCode)
	}
	response, err := http.Post(g.server.URL+"/api/sign-in", "application/json", strings.NewReader(`{"name":"user1@mail.localhost","password":"user1password"}`))
	if err != nil {
		t.Fatal(err)
	}
	_ = response.Body.Close()
	if response.StatusCode != http.StatusForbidden {
		t.Fatalf("device sign-in: %d", response.StatusCode)
	}
}

// The vault opens for every session of the user's, a restart included, and
// for no other user.
func TestOIDCVault(t *testing.T) {
	users, cfg := testUsers(t)
	cfg.SignIn, cfg.OIDC.Issuer = signInOIDC, "https://id.example.com"
	ada, err := users.signInOIDC(cfg.OIDC.Issuer, "1", "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	key, err := users.credentials(ada.ID, "").vaultKey()
	if err != nil {
		t.Fatal(err)
	}
	account, err := users.addAccount(ada.ID, key, MailAccount{Email: "ada@studio.example.com"}, passwordSecret("mailbox password"))
	if err != nil {
		t.Fatal(err)
	}
	open := func() *Sessions {
		sessions := newSessions(time.Hour, newSessionStore(users.data, users.keys), func(email, user string) (*User, error) {
			return users.find(cfg, email, user)
		})
		sessions.credentials = func(user, password string) Credentials { return users.credentials(user, password) }
		return sessions
	}
	token := open().createFor(ada, "ada@example.com", "", "")
	session, ok := open().get(token)
	if !ok {
		t.Fatal("the restart signed them out")
	}
	secret, err := session.Credentials.Secrets(context.Background(), account.ID)
	if err != nil || !strings.Contains(string(secret), "mailbox password") {
		t.Fatalf("secret: %s %v", secret, err)
	}

	// The key is bound to its user.
	if _, err := users.keys.unwrapVaultKey(ada.OIDC.VaultKey, strings.Repeat("0", 32)); err == nil {
		t.Fatal("the vault key opens for another user")
	}
	// A user with a password has no kept key to fall back on.
	bob, err := users.createLocal("bob", "bob's password")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := users.credentials(bob.ID, "").vaultKey(); err == nil {
		t.Fatal("a local user's vault opens without their password")
	}
	if _, err := users.find(cfg, "bob", bob.ID); !errors.Is(err, errNoUser) {
		t.Fatalf("a local user's session at a provider's gateway: %v", err)
	}

	// Another provider's subjects are other people.
	moved := cfg
	moved.OIDC.Issuer = "https://other.example.com"
	if _, err := users.find(moved, "ada@example.com", ada.ID); !errors.Is(err, errNoUser) {
		t.Fatalf("session after a change of provider: %v", err)
	}
	// Deleted, their sessions go too.
	if _, _, err := users.removeUser("id:" + ada.ID); err != nil {
		t.Fatal(err)
	}
	if _, ok := open().get(token); ok {
		t.Fatal("a deleted user is still signed in")
	}
}

func TestOIDCConfig(t *testing.T) {
	base := map[string]string{
		"MERON_SERVER_OIDC_ISSUER": "https://id.example.com/auth/v1", "MERON_SERVER_OIDC_CLIENT_ID": "meron",
		"MERON_SERVER_PUBLIC_URL": "https://mail.example.com/",
	}
	for name, test := range map[string]struct {
		set map[string]string
		ok  bool
	}{
		"whole":           {ok: true},
		"no issuer":       {set: map[string]string{"MERON_SERVER_OIDC_ISSUER": ""}},
		"no client":       {set: map[string]string{"MERON_SERVER_OIDC_CLIENT_ID": ""}},
		"no address":      {set: map[string]string{"MERON_SERVER_PUBLIC_URL": ""}},
		"address's path":  {set: map[string]string{"MERON_SERVER_PUBLIC_URL": "https://example.com/mail"}},
		"plain HTTP":      {set: map[string]string{"MERON_SERVER_OIDC_ISSUER": "http://id.example.com"}},
		"HTTP, to try it": {ok: true, set: map[string]string{"MERON_SERVER_OIDC_ISSUER": "http://localhost:9000", "MERON_SERVER_INSECURE_COOKIES": "1"}},
	} {
		cfg, err := oidcConfigFromEnv(func(key string) string {
			if value, ok := test.set[key]; ok {
				return value
			}
			return base[key]
		})
		if (err == nil) != test.ok {
			t.Errorf("%s: %v", name, err)
		}
		if test.ok && cfg.PublicURL != "https://mail.example.com" {
			t.Errorf("%s: address %q", name, cfg.PublicURL)
		}
	}
}

// Only a gateway with a provider makes the folder one earlier releases
// refuse.
func TestOIDCFormat(t *testing.T) {
	data := t.TempDir()
	for _, step := range []struct{ signIn, format string }{
		{signInLocal, "1\n"}, {signInOIDC, "2\n"}, {signInLocal, "2\n"},
	} {
		if err := openFormatFor(Config{Data: data, SignIn: step.signIn}); err != nil {
			t.Fatal(err)
		}
		raw, err := os.ReadFile(formatPath(data))
		if err != nil || string(raw) != step.format {
			t.Fatalf("%s: format %q %v", step.signIn, raw, err)
		}
	}
}

// Mail servers of the administrator's are needed only where users sign in
// with a mailbox there, or must have theirs there.
func TestMailServersAreOptional(t *testing.T) {
	for _, test := range []struct {
		signIn, hosts, imap string
		ok                  bool
	}{
		{signInOIDC, mailboxHostsAny, "", true},
		{signInLocal, mailboxHostsAny, "", true},
		{signInIMAP, mailboxHostsAny, "", false},
		{signInOIDC, mailboxHostsConfigured, "", false},
		{signInOIDC, mailboxHostsAny, "imap.example.com:993:tls", false},
	} {
		env := map[string]string{
			"MERON_SERVER_DATA": t.TempDir(), "MERON_SERVER_CORE": "/core", "MERON_SERVER_SIGNIN": test.signIn,
			"MERON_SERVER_MAILBOX_HOSTS": test.hosts, "MERON_SERVER_IMAP": test.imap,
			"MERON_SERVER_OIDC_ISSUER": "https://id.example.com", "MERON_SERVER_OIDC_CLIENT_ID": "meron",
			"MERON_SERVER_PUBLIC_URL": "https://mail.example.com",
		}
		cfg, err := configFromEnv(func(key string) string { return env[key] })
		if (err == nil) != test.ok {
			t.Errorf("%+v: %v", test, err)
		}
		if err == nil && len(newNetGuard(cfg).configured) != 0 {
			t.Errorf("%+v: trusts a server no one named", test)
		}
	}
}
