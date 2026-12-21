package main

import (
	"context"
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// oauthCore is a worker that runs a Gmail sign-in as the core would: the
// provider's page address, its servers, and for the code "good" the tokens
// and profile (any other code is refused). A mail.sync renews the added
// mailbox's access token (worker.secrets). It keeps its bootstrap in the
// profile, the sign-in requests it was given (oauth), and the pictures it
// was given (avatars), which account.list answers with for the mailbox.
const oauthCore = `#!/bin/sh
IFS= read -r bootstrap
printf '%s\n' "$bootstrap" > "$HOME/bootstrap.json"
echo '{"event":"ready"}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"oauth.authorizeUrl"'*)
      printf '%s\n' "$line" >> "$HOME/oauth"
      echo "{\"id\":$id,\"result\":{\"url\":\"https://accounts.example.com/auth\"}}" ;;
    *'"oauth.mailbox"'*)
      echo "{\"id\":$id,\"result\":{\"auth_type\":\"gmail_oauth\",\"host\":\"imap.gmail.com\",\"port\":993,\"smtp_host\":\"smtp.gmail.com\",\"smtp_port\":465,\"smtp_tls\":true,\"smtp_starttls\":false}}" ;;
    *'"oauth.exchangeCode"'*)
      printf '%s\n' "$line" >> "$HOME/oauth"
      case "$line" in
        *'"code":"good"'*)
          echo "{\"id\":$id,\"result\":{\"email\":\"ada.lovelace@gmail.com\",\"display_name\":\"Ada Lovelace\",\"avatar_url\":\"https://lh3.example.com/ada\",\"access_token\":\"access-1\",\"refresh_token\":\"refresh-1\",\"expires_in\":3600}}" ;;
        *)
          echo "{\"id\":$id,\"error\":{\"message\":\"Allow Meron to access Gmail when signing in to Google\"}}" ;;
      esac ;;
    *'"account.setAvatar"'*)
      printf '%s\n' "$line" | sed -n 's/.*"avatar_url":"\([^"]*\)".*/\1/p' >> "$HOME/avatars"
      echo "{\"id\":$id,\"result\":{\"ok\":true}}" ;;
    *'"account.list"'*)
      account=$(sed -n 's/.*"id":"\(mail-[0-9a-f]*\)".*/\1/p' "$HOME/bootstrap.json")
      avatar=$(tail -n 1 "$HOME/avatars" 2>/dev/null)
      echo "{\"id\":$id,\"result\":{\"accounts\":[{\"id\":\"$account\",\"avatar_url\":\"$avatar\"}]}}" ;;
    *'"mail.sync"'*)
      account=$(sed -n 's/.*"id":"\(mail-[0-9a-f]*\)".*/\1/p' "$HOME/bootstrap.json")
      echo "{\"id\":$id,\"result\":{\"ok\":true}}"
      echo "{\"event\":\"worker.secrets\",\"detail\":{\"account\":\"$account\",\"secrets\":{\"password\":\"\",\"access_token\":\"access-2\",\"refresh_token\":\"refresh-1\"},\"token_expires_at\":2000000000}}" ;;
    *)
      echo "{\"id\":$id,\"result\":{\"ok\":true}}" ;;
  esac
done
`

func oauthGateway(t *testing.T) *gateway {
	core := filepath.Join(t.TempDir(), "core.sh")
	if err := os.WriteFile(core, []byte(oauthCore), 0o700); err != nil {
		t.Fatal(err)
	}
	return newGateway(t, core, func(cfg *Config) { cfg.MailboxHosts = mailboxHostsAny })
}

type oauthBegun struct {
	URL         string `json:"url"`
	State       string `json:"state"`
	RedirectURI string `json:"redirect_uri"`
}

func (g *gateway) beginOAuth(client *http.Client, params map[string]any) oauthBegun {
	g.t.Helper()
	status, out := g.callWith(client, "oauth.gmailBegin", params)
	if status != http.StatusOK {
		g.t.Fatalf("oauth.gmailBegin: %d %s", status, out["error"])
	}
	var begun oauthBegun
	if err := json.Unmarshal(out["result"], &begun); err != nil || begun.URL == "" || begun.State == "" {
		g.t.Fatalf("oauth.gmailBegin answered %s", out["result"])
	}
	return begun
}

func (g *gateway) completeOAuth(client *http.Client, address string) (int, map[string]json.RawMessage) {
	g.t.Helper()
	return g.callWith(client, "oauth.completeRedirect", map[string]any{"url": address})
}

// A Gmail mailbox is added through Google's sign-in, run by the gateway:
// the address the browser ends up on finishes it, the tokens are kept in
// the vault (never answered with), and the worker signs in with them and
// has the tokens it renews kept for the next one.
func TestOAuthMailboxIsAddedWithItsTokensKept(t *testing.T) {
	g := oauthGateway(t)
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	user := g.userID("user1@mail.localhost")
	events, _ := g.srv.events.subscribe(user)

	begun := g.beginOAuth(client, map[string]any{})
	if !loopbackRedirect(begun.RedirectURI) {
		t.Fatalf("redirect: %s", begun.RedirectURI)
	}
	// The provider's own page carries the state too.
	if status, out := g.completeOAuth(client, "https://accounts.example.com/auth?state="+begun.State); status != http.StatusUnprocessableEntity {
		t.Fatalf("the provider's page: %d %s", status, out["error"])
	}
	if status, out := g.completeOAuth(client, begun.RedirectURI+"/?state=other&code=good"); status != http.StatusUnprocessableEntity {
		t.Fatalf("another sign-in's state: %d %s", status, out["error"])
	}
	status, out := g.completeOAuth(client, begun.RedirectURI+"/?state="+begun.State+"&code=bad")
	if status != http.StatusUnprocessableEntity || !strings.Contains(string(out["error"]), "Allow Meron") {
		t.Fatalf("a code the provider refuses: %d %s", status, out["error"])
	}
	if status, _ := g.completeOAuth(client, begun.RedirectURI+"/?state="+begun.State+"&code=good"); status != http.StatusUnprocessableEntity {
		t.Fatalf("a sign-in used up: %d", status)
	}
	if changes := accountChanges(t, events); len(changes) != 0 {
		t.Fatalf("announced on refused sign-ins: %v", changes)
	}

	begun = g.beginOAuth(client, map[string]any{})
	status, out = g.completeOAuth(client, begun.RedirectURI+"/?state="+begun.State+"&code=good&scope=x")
	if status != http.StatusOK {
		t.Fatalf("complete: %d %s", status, out["error"])
	}
	if strings.Contains(string(out["result"]), "refresh-1") || strings.Contains(string(out["result"]), "access-1") {
		t.Fatalf("tokens answered: %s", out["result"])
	}
	id := addedAccount(t, out)
	if changes := accountChanges(t, events); len(changes) != 1 || changes[0] != id {
		t.Fatalf("announced on add: %v", changes)
	}
	account, err := g.users.account(user, id)
	if err != nil || account.Auth != authGmail || account.Email != "ada.lovelace@gmail.com" || account.IMAP.Host != "imap.gmail.com" || account.SMTP.Security != "tls" {
		t.Fatalf("account: %+v %v", account, err)
	}
	vaulted := func() string {
		secret, err := g.users.credentials(user, "user1password").Secrets(context.Background(), id)
		if err != nil {
			t.Fatal(err)
		}
		return string(secret)
	}
	if secret := vaulted(); !strings.Contains(secret, `"refresh_token":"refresh-1"`) || !strings.Contains(secret, `"token_expires_at":`) {
		t.Fatalf("vault: %s", secret)
	}
	// What the fake core wrote, in its own folder.
	profile := workerHome(profileDir(g.cfg.Data, user))
	requests, _ := os.ReadFile(filepath.Join(profile, "oauth"))
	if !strings.Contains(string(requests), `"code_verifier":"`) || !strings.Contains(string(requests), `"redirect_uri":"`+begun.RedirectURI+`"`) {
		t.Fatalf("sign-in requests: %s", requests)
	}

	// The next worker signs in with the tokens, and has the ones it renews
	// kept.
	if status, out := g.callWith(client, "mail.sync", map[string]any{"account": id}); status != http.StatusOK {
		t.Fatalf("mail.sync: %d %s", status, out["error"])
	}
	raw, _ := os.ReadFile(filepath.Join(profile, "bootstrap.json"))
	var bootstrap struct {
		Bootstrap struct {
			Accounts []MailAccount             `json:"accounts"`
			Secrets  map[string]map[string]any `json:"secrets"`
		} `json:"bootstrap"`
	}
	if err := json.Unmarshal(raw, &bootstrap); err != nil {
		t.Fatal(err)
	}
	if accounts := bootstrap.Bootstrap.Accounts; len(accounts) != 2 || accounts[1].Auth != authGmail {
		t.Fatalf("bootstrap accounts: %+v", accounts)
	}
	if secret := bootstrap.Bootstrap.Secrets[id]; secret["refresh_token"] != "refresh-1" || secret["token_expires_at"] == nil {
		t.Fatalf("bootstrap secret: %v", secret)
	}
	// The mailbox has Google's picture, given once.
	avatars := func() string {
		raw, _ := os.ReadFile(filepath.Join(profile, "avatars"))
		return string(raw)
	}
	if got := avatars(); got != "https://lh3.example.com/ada\n" {
		t.Fatalf("avatars set: %q", got)
	}
	waitFor(t, "the renewed token kept", func() bool {
		return strings.Contains(vaulted(), `"access_token":"access-2"`) && strings.Contains(vaulted(), `"token_expires_at":2000000000`)
	})

	// Reconnected as the same mailbox; the one signed in with can't be.
	begun = g.beginOAuth(client, map[string]any{"id": id})
	if status, out := g.completeOAuth(client, begun.RedirectURI+"/?state="+begun.State+"&code=good"); status != http.StatusOK || addedAccount(t, out) != id {
		t.Fatalf("reconnect: %d %s", status, out["error"])
	}
	if changes := accountChanges(t, events); len(changes) != 1 || changes[0] != id {
		t.Fatalf("announced on reconnect: %v", changes)
	}
	// A picture it has, it keeps.
	if got := avatars(); got != "https://lh3.example.com/ada\n" {
		t.Fatalf("avatars after reconnect: %q", got)
	}
	if status, _ := g.callWith(client, "oauth.gmailBegin", map[string]any{"id": mailAccount}); status != http.StatusUnprocessableEntity {
		t.Fatalf("the sign-in mailbox: %d", status)
	}
	// Added again, it is a mailbox the user has.
	begun = g.beginOAuth(client, map[string]any{})
	if status, out := g.completeOAuth(client, begun.RedirectURI+"/?state="+begun.State+"&code=good"); status != http.StatusUnprocessableEntity {
		t.Fatalf("added twice: %d %s", status, out["error"])
	}
}

// An app names a return address on its own device, and no other.
func TestOAuthRedirectIsOnTheAppsDevice(t *testing.T) {
	g := oauthGateway(t)
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	if begun := g.beginOAuth(client, map[string]any{"redirect_uri": "http://127.0.0.1:43123"}); begun.RedirectURI != "http://127.0.0.1:43123" {
		t.Fatalf("redirect: %s", begun.RedirectURI)
	}
	for _, address := range []string{
		"http://example.com:43123", "https://127.0.0.1:43123", "http://127.0.0.1", "http://127.0.0.1:0",
		"http://127.0.0.1:43123/callback", "http://127.0.0.1:43123/?next=x", "http://user@127.0.0.1:43123",
		"http://localhost:43123",
	} {
		if status, _ := g.callWith(client, "oauth.gmailBegin", map[string]any{"redirect_uri": address}); status != http.StatusUnprocessableEntity {
			t.Errorf("%s: %d", address, status)
		}
	}
}

// Where mailboxes are on the administrator's servers only, there is no
// signing in at Google.
func TestOAuthOnlyWhereMailboxesMayBeAnywhere(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	if status, _ := g.callWith(client, "oauth.gmailBegin", map[string]any{}); status != http.StatusForbidden {
		t.Fatalf("oauth.gmailBegin: %d", status)
	}
	for _, method := range g.srv.serverInfo().Commands {
		if strings.HasPrefix(method, "oauth.") {
			t.Fatalf("offered: %s", method)
		}
	}
}

// The core's worker takes a Gmail mailbox from its bootstrap, and builds
// the address of Google's sign-in page for the gateway.
func TestCoreWorkerTakesOAuthMailboxes(t *testing.T) {
	g := newGateway(t, coreBinary(t), func(cfg *Config) { cfg.MailboxHosts = mailboxHostsAny })
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	user := g.userID("user1@mail.localhost")
	key, err := g.users.credentials(user, "user1password").vaultKey()
	if err != nil {
		t.Fatal(err)
	}
	secret := json.RawMessage(`{"access_token":"access-1","refresh_token":"refresh-1","token_expires_at":2000000000}`)
	account := MailAccount{
		Email: "ada.lovelace@gmail.com", Name: "Ada", Auth: authGmail,
		IMAP: Endpoint{Host: "imap.gmail.com", Port: 993, Security: "tls"},
		SMTP: Endpoint{Host: "smtp.gmail.com", Port: 465, Security: "tls"},
	}
	if _, err := g.users.addAccount(user, key, account, secret); err != nil {
		t.Fatal(err)
	}
	status, out := g.call(client, "account.list", nil)
	if status != http.StatusOK || !strings.Contains(string(out["result"]), `"ada.lovelace@gmail.com"`) {
		t.Fatalf("account.list: %d %s %s", status, out["result"], out["error"])
	}
	var listed struct {
		Accounts []struct {
			Email    string `json:"email"`
			Provider string `json:"provider"`
			AuthType string `json:"auth_type"`
		} `json:"accounts"`
	}
	_ = json.Unmarshal(out["result"], &listed)
	if len(listed.Accounts) != 2 || listed.Accounts[1].Provider != "gmail" {
		t.Fatalf("listed: %s", out["result"])
	}
	begun := g.beginOAuth(client, map[string]any{})
	if !strings.HasPrefix(begun.URL, "https://accounts.google.com/") || !strings.Contains(begun.URL, "state="+begun.State) || !strings.Contains(begun.URL, "code_challenge=") {
		t.Fatalf("url: %s", begun.URL)
	}
}

// A worker's renewal is kept only while the vault and the background hold
// the grant it renewed: a mailbox reconnected meanwhile keeps its new
// sign-in. Renewed in the background since, a mailbox's tokens are newer
// than the vault's: a worker starts with them, and a sign-in keeps them in
// both; those of a sign-in replaced since are not, however late they expire.
func TestRenewedTokensKeepTheirGrant(t *testing.T) {
	data := t.TempDir()
	keys, err := loadKeys(filepath.Join(data, "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	users := newUsers(data, keys)
	users.iterations = 1000
	user, err := users.createLocal("ada", "pw")
	if err != nil {
		t.Fatal(err)
	}
	creds := users.credentials(user.ID, "pw")
	key, err := creds.vaultKey()
	if err != nil {
		t.Fatal(err)
	}
	gmail := MailAccount{Email: "ada.lovelace@gmail.com", Auth: authGmail, IMAP: Endpoint{Host: "imap.gmail.com", Port: 993, Security: "tls"}}
	first := json.RawMessage(`{"access_token":"a1","refresh_token":"r1","token_expires_at":100,"grant_id":"g1","renewed_at":1}`)
	account, err := users.addAccount(user.ID, key, gmail, first)
	if err != nil {
		t.Fatal(err)
	}
	vaulted := func() json.RawMessage {
		secret, err := creds.Secrets(context.Background(), account.ID)
		if err != nil {
			t.Fatal(err)
		}
		return secret
	}
	// Reconnected: a renewal of the sign-in before is dropped.
	second := json.RawMessage(`{"access_token":"a2","refresh_token":"r2","token_expires_at":200,"grant_id":"g2","renewed_at":2}`)
	if err := users.reconnectAccount(user.ID, key, account.ID, second, nil); err != nil {
		t.Fatal(err)
	}
	if err := users.renewSecret(user.ID, key, account.ID, json.RawMessage(`{"access_token":"late","refresh_token":"r1","token_expires_at":900,"renewed_at":9}`), "r1"); err != nil {
		t.Fatal(err)
	}
	if got := string(vaulted()); !strings.Contains(got, `"a2"`) {
		t.Fatalf("a stale renewal kept: %s", got)
	}
	if err := users.renewSecret(user.ID, key, account.ID, json.RawMessage(`{"access_token":"a3","refresh_token":"r3","token_expires_at":300,"renewed_at":3}`), "r2"); err != nil {
		t.Fatal(err)
	}
	if got := string(vaulted()); !strings.Contains(got, `"r3"`) || !strings.Contains(got, `"grant_id":"g2"`) {
		t.Fatalf("a renewal not kept as its sign-in's: %s", got)
	}

	background := newBackground(data, keys)
	srv := &Server{users: users, background: background}
	accounts := []MailAccount{{ID: account.ID, Auth: authGmail}}
	if _, err := background.refresh(context.Background(), user.ID, accounts, creds); err != nil {
		t.Fatal(err)
	}
	if err := background.renew(user.ID, account.ID, json.RawMessage(`{"access_token":"late","refresh_token":"r1","renewed_at":9}`), "r1"); err != nil {
		t.Fatal(err)
	}
	if kept, _ := background.secret(user.ID, account.ID); !strings.Contains(string(kept), `"r3"`) {
		t.Fatalf("a stale renewal kept in the background: %s", kept)
	}
	if err := background.renew(user.ID, account.ID, json.RawMessage(`{"access_token":"a4","refresh_token":"r4","token_expires_at":100,"renewed_at":4}`), "r3"); err != nil {
		t.Fatal(err)
	}
	if got := string(srv.latestSecret(user.ID, account.ID, vaulted())); !strings.Contains(got, `"r4"`) {
		t.Fatalf("a worker starts with %s", got)
	}
	// A sign-in's older tokens don't replace the background's newer ones,
	// which the vault takes up.
	if _, err := background.refresh(context.Background(), user.ID, accounts, creds); err != nil {
		t.Fatal(err)
	}
	if kept, _ := background.secret(user.ID, account.ID); !strings.Contains(string(kept), `"r4"`) {
		t.Fatalf("background: %s", kept)
	}
	srv.vaultNewerTokens(context.Background(), &Session{User: user.ID, Credentials: creds}, accounts)
	if got := string(vaulted()); !strings.Contains(got, `"r4"`) {
		t.Fatalf("vault: %s", got)
	}
	// Reconnected again, with a token that expires sooner: the new sign-in
	// is the one kept.
	third := json.RawMessage(`{"access_token":"a5","refresh_token":"r5","token_expires_at":50,"grant_id":"g3","renewed_at":5}`)
	if err := users.reconnectAccount(user.ID, key, account.ID, third, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := background.refresh(context.Background(), user.ID, accounts, creds); err != nil {
		t.Fatal(err)
	}
	if kept, _ := background.secret(user.ID, account.ID); !strings.Contains(string(kept), `"r5"`) {
		t.Fatalf("background after a reconnect: %s", kept)
	}
	if got := string(srv.latestSecret(user.ID, account.ID, vaulted())); !strings.Contains(got, `"r5"`) {
		t.Fatalf("a worker after a reconnect starts with %s", got)
	}
}
