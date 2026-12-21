package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
)

// addedAccount is the id account.addPassword answered with.
func addedAccount(t *testing.T, out map[string]json.RawMessage) string {
	t.Helper()
	var result accountAnswer
	if err := json.Unmarshal(out["result"], &result); err != nil || !result.OK || result.Account.ID == "" {
		t.Fatalf("account.addPassword answered %s", out["result"])
	}
	return result.Account.ID
}

// accountChanges is the accounts named by the account changes announced on
// events so far.
func accountChanges(t *testing.T, events chan []byte) []string {
	t.Helper()
	var ids []string
	for {
		select {
		case line := <-events:
			var event struct {
				Event  string
				Detail struct {
					AccountID string `json:"account_id"`
				}
			}
			if err := json.Unmarshal(line, &event); err != nil {
				t.Fatalf("event %s: %v", line, err)
			}
			if event.Event == accountChangedEvent {
				ids = append(ids, event.Detail.AccountID)
			}
		default:
			return ids
		}
	}
}

// A user adds another mailbox on the gateway's server, its password checked
// and kept in their vault, reconnects it with a new password, and removes it;
// the mailbox they sign in with stays theirs. Each change is announced to the
// user's other pages and devices; a refused one isn't.
func TestAddReconnectRemoveMailbox(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	user := g.userID("user1@mail.localhost")
	events, _ := g.srv.events.subscribe(user)
	add := func(params map[string]any) (int, map[string]json.RawMessage) {
		return g.callWith(client, "account.addPassword", params)
	}

	status, out := add(map[string]any{"email": "team@mail.localhost", "password": "user1password", "display_name": "Team", "imap_host": "127.0.0.1"})
	if status != http.StatusOK {
		t.Fatalf("add: %d %s", status, out["error"])
	}
	id := addedAccount(t, out)
	if changes := accountChanges(t, events); len(changes) != 1 || changes[0] != id {
		t.Fatalf("announced on add: %v", changes)
	}
	accounts, err := g.users.accountsOf(user)
	if err != nil || len(accounts) != 2 || accounts[0].ID != mailAccount || accounts[1].ID != id ||
		accounts[1].Email != "team@mail.localhost" || accounts[1].Name != "Team" || accounts[1].IMAP != g.cfg.IMAP {
		t.Fatalf("accounts: %+v %v", accounts, err)
	}
	sealed, err := os.ReadFile(filepath.Join(profileDir(g.cfg.Data, user), "vault.json"))
	if err != nil || strings.Contains(string(sealed), "user1password") {
		t.Fatalf("vault: %v, or the password in the clear", err)
	}
	secret, err := g.users.credentials(user, "user1password").Secrets(context.Background(), id)
	if err != nil || string(secret) != `{"password":"user1password"}` {
		t.Fatalf("secret: %s %v", secret, err)
	}

	refused := map[string]map[string]any{
		"the same mailbox again":  {"email": "team@MAIL.localhost", "password": "user1password"},
		"the sign-in mailbox":     {"email": "user1@mail.localhost", "password": "user1password"},
		"a wrong password":        {"email": "other@mail.localhost", "password": "wrong"},
		"no password":             {"email": "other@mail.localhost"},
		"another server":          {"email": "other@mail.localhost", "password": "user1password", "imap_host": "imap.elsewhere.example"},
		"another port":            {"email": "other@mail.localhost", "password": "user1password", "smtp_port": 25},
		"another user name":       {"email": "other@mail.localhost", "password": "user1password", "username": "someone"},
		"no address":              {"email": "other", "password": "user1password"},
		"the sign-in reconnected": {"id": mailAccount, "email": "user1@mail.localhost", "password": "user1password"},
		"an unknown reconnect":    {"id": "mail-000000000000", "email": "other@mail.localhost", "password": "user1password"},
		"a reconnect elsewhere":   {"id": id, "email": "other@mail.localhost", "password": "user1password"},
	}
	for name, params := range refused {
		if status, out := add(params); status != http.StatusUnprocessableEntity {
			t.Errorf("%s: %d %s", name, status, out["error"])
		}
	}
	if accounts, _ := g.users.accountsOf(user); len(accounts) != 2 {
		t.Fatalf("refused adds changed the accounts: %+v", accounts)
	}
	if changes := accountChanges(t, events); len(changes) != 0 {
		t.Fatalf("announced on refused adds: %v", changes)
	}

	// Reconnected: the new password is checked, then kept.
	if status, out := add(map[string]any{"id": id, "email": "team@mail.localhost", "password": "wrong"}); status != http.StatusUnprocessableEntity {
		t.Fatalf("reconnect with a wrong password: %d %s", status, out["error"])
	}
	if status, out := add(map[string]any{"id": id, "email": "team@mail.localhost", "password": "user1password"}); status != http.StatusOK || addedAccount(t, out) != id {
		t.Fatalf("reconnect: %d %s", status, out["error"])
	}
	if changes := accountChanges(t, events); len(changes) != 1 || changes[0] != id {
		t.Fatalf("announced on reconnect: %v", changes)
	}
	// Reconnected as it was, without a new password: nothing changed, so
	// nothing to announce.
	if status, out := add(map[string]any{"id": id, "email": "team@mail.localhost"}); status != http.StatusOK || addedAccount(t, out) != id {
		t.Fatalf("reconnect keeping the password: %d %s", status, out["error"])
	}
	if changes := accountChanges(t, events); len(changes) != 0 {
		t.Fatalf("announced on an unchanged reconnect: %v", changes)
	}

	for _, remove := range []string{mailAccount, "", "mail-000000000000"} {
		if status, out := g.callWith(client, "account.remove", map[string]any{"id": remove}); status != http.StatusUnprocessableEntity {
			t.Errorf("remove %q: %d %s", remove, status, out["error"])
		}
	}
	if changes := accountChanges(t, events); len(changes) != 0 {
		t.Fatalf("announced on refused removes: %v", changes)
	}
	if status, out := g.callWith(client, "account.remove", map[string]any{"id": id}); status != http.StatusOK {
		t.Fatalf("remove: %d %s", status, out["error"])
	}
	if changes := accountChanges(t, events); len(changes) != 1 || changes[0] != id {
		t.Fatalf("announced on remove: %v", changes)
	}
	if accounts, _ := g.users.accountsOf(user); len(accounts) != 1 || accounts[0].ID != mailAccount {
		t.Fatalf("after remove: %+v", accounts)
	}
	if _, err := g.users.credentials(user, "user1password").Secrets(context.Background(), id); !errors.Is(err, errNoSecret) {
		t.Fatalf("the removed mailbox's secret: %v", err)
	}
}

// The vault opens with the password the user signs in with alone. Once that
// changes, the added mailboxes have no secret, and a worker starts without
// one for them rather than not at all; adding again starts the vault afresh.
func TestVaultOpensOnlyWithTheSignInPassword(t *testing.T) {
	users, cfg := testUsers(t)
	users.iterations = 1000
	user, err := users.signIn(cfg, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	old := users.credentials(user.ID, "old password")
	key, err := old.vaultKey()
	if err != nil {
		t.Fatal(err)
	}
	team, err := users.addAccount(user.ID, key, MailAccount{Email: "team@example.com", Name: "Team", IMAP: cfg.IMAP, SMTP: cfg.SMTP}, passwordSecret("team password"))
	if err != nil {
		t.Fatal(err)
	}
	if secret, err := old.Secrets(context.Background(), team.ID); err != nil || !strings.Contains(string(secret), "team password") {
		t.Fatalf("with the sign-in password: %s %v", secret, err)
	}
	changed := users.credentials(user.ID, "new password")
	if _, err := changed.Secrets(context.Background(), team.ID); !errors.Is(err, errNoSecret) {
		t.Fatalf("after a password change: %v, want errNoSecret", err)
	}
	if secret, err := changed.Secrets(context.Background(), mailAccount); err != nil || !strings.Contains(string(secret), "new password") {
		t.Fatalf("the sign-in mailbox: %s %v", secret, err)
	}

	pool := &Pool{keys: users.keys, accounts: users.accountsOf}
	w := &worker{pool: pool, user: user.ID}
	line, err := w.bootstrap(&Session{Credentials: changed})
	if err != nil || !strings.Contains(string(line), `"secrets":{"mail":{"password":"new password"}}`) ||
		!strings.Contains(string(line), team.ID) {
		t.Fatalf("bootstrap: %s %v", line, err)
	}

	newKey, err := changed.vaultKey()
	if err != nil {
		t.Fatal(err)
	}
	if err := users.reconnectAccount(user.ID, newKey, team.ID, passwordSecret("team password 2"), nil); err != nil {
		t.Fatal(err)
	}
	if secret, err := changed.Secrets(context.Background(), team.ID); err != nil || !strings.Contains(string(secret), "team password 2") {
		t.Fatalf("reconnected: %s %v", secret, err)
	}
}

// Signing in again keeps every account on the servers the administrator
// configures now.
func TestSignInMovesEveryAccountToTheConfiguredServers(t *testing.T) {
	users, cfg := testUsers(t)
	users.iterations = 1000
	user, err := users.signIn(cfg, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	key, err := users.credentials(user.ID, "pw").vaultKey()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := users.addAccount(user.ID, key, MailAccount{Email: "team@example.com", IMAP: cfg.IMAP, SMTP: cfg.SMTP}, passwordSecret("pw")); err != nil {
		t.Fatal(err)
	}
	cfg.IMAP.Host = "imap2.example.com"
	if _, err := users.signIn(cfg, "ada@example.com"); err != nil {
		t.Fatal(err)
	}
	accounts, err := users.accountsOf(user.ID)
	if err != nil || len(accounts) != 2 || accounts[0].ID != mailAccount {
		t.Fatalf("accounts: %+v %v", accounts, err)
	}
	for _, account := range accounts {
		if account.IMAP.Host != "imap2.example.com" {
			t.Errorf("%s still on %s", account.ID, account.IMAP.Host)
		}
	}
}

// perAccount gives each account a password of its own.
type perAccount map[string]string

func (p perAccount) Secrets(_ context.Context, account string) (json.RawMessage, error) {
	password, ok := p[account]
	if !ok {
		return nil, errNoSecret
	}
	return json.Marshal(map[string]string{"password": password})
}

// An added mailbox whose password the mail server refuses stops being
// watched; the session, whose own mailbox signs in fine, stays.
func TestWatchOfAnAddedMailboxWithAStalePasswordKeepsTheSession(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(10, got.add)
	defer ws.stop()
	var rejected sync.Map
	ws.rejected = func(s *Session) { rejected.Store(s, true) }
	s := watchSession(f, "secret")
	s.Accounts = append(s.Accounts,
		MailAccount{ID: "mail-stale", Email: "team@mail.localhost", IMAP: f.endpoint()},
		MailAccount{ID: "mail-unsealed", Email: "old@mail.localhost", IMAP: f.endpoint()})
	s.Credentials = perAccount{"mail": "secret", "mail-stale": "changed"}
	defer ws.attach(s)()

	waitFor(t, "the added mailboxes to give up", func() bool {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		return ws.running == 1
	})
	waitFor(t, "IDLE", func() bool { idles, _, _ := f.count(); return idles > 0 })
	if _, ok := rejected.Load(s); ok {
		t.Fatal("an added mailbox's stale password signed the session out")
	}
}

// Adding or removing a mailbox has an open page's watch take up the user's
// accounts as they are now.
func TestWatchReloadsTheUsersAccounts(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(10, got.add)
	defer ws.stop()
	var mu sync.Mutex
	accounts := []MailAccount{{ID: mailAccount, Email: "user1@mail.localhost", IMAP: f.endpoint()}}
	ws.accounts = func(string) ([]MailAccount, error) {
		mu.Lock()
		defer mu.Unlock()
		return accounts, nil
	}
	s := watchSession(f, "secret")
	s.Credentials = perAccount{"mail": "secret", "mail-team": "secret"}
	defer ws.attach(s)()
	waitFor(t, "IDLE", func() bool { idles, _, _ := f.count(); return idles == 1 })

	mu.Lock()
	accounts = append(accounts, MailAccount{ID: "mail-team", Email: "team@mail.localhost", IMAP: f.endpoint()})
	mu.Unlock()
	ws.reload("u1")
	waitFor(t, "both mailboxes idling", func() bool {
		ws.mu.Lock()
		running := ws.running
		ws.mu.Unlock()
		idles, _, _ := f.count()
		return running == 2 && idles >= 3
	})

	mu.Lock()
	accounts = accounts[:1]
	mu.Unlock()
	ws.reload("u1")
	waitFor(t, "one mailbox left", func() bool {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		return ws.running == 1
	})
}

// The worker a user's next request starts holds the mailboxes they added,
// and loses one they removed.
func TestAddedMailboxReachesTheWorker(t *testing.T) {
	g := newGateway(t, coreBinary(t))
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	list := func() []string {
		t.Helper()
		status, out := g.call(client, "account.list", nil)
		if status != http.StatusOK {
			t.Fatalf("account.list: %d %s", status, out["error"])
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
		var emails []string
		for _, account := range result.Accounts {
			emails = append(emails, account.Email)
		}
		return emails
	}
	if got := list(); len(got) != 1 {
		t.Fatalf("before: %v", got)
	}
	status, out := g.callWith(client, "account.addPassword", map[string]any{"email": "team@mail.localhost", "password": "user1password", "display_name": "Team", "sender_name": "The Team"})
	if status != http.StatusOK {
		t.Fatalf("add: %d %s", status, out["error"])
	}
	id := addedAccount(t, out)
	if got := list(); len(got) != 2 || got[1] != "team@mail.localhost" {
		t.Fatalf("after adding: %v", got)
	}
	if status, out := g.callWith(client, "account.remove", map[string]any{"id": id}); status != http.StatusOK {
		t.Fatalf("remove: %d %s", status, out["error"])
	}
	if got := list(); len(got) != 1 || got[0] != "user1@mail.localhost" {
		t.Fatalf("after removing: %v", got)
	}
}
