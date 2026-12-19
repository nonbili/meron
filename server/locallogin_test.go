package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"net/http"
	"path/filepath"
	"strings"
	"testing"
)

func localGateway(t *testing.T, core string) *gateway {
	t.Helper()
	g := newGateway(t, core, func(cfg *Config) { cfg.SignIn = signInLocal })
	if _, err := g.users.createLocal("Ada", "ada password"); err != nil {
		t.Fatal(err)
	}
	return g
}

// A user of the gateway's own signs in with their name, however it is
// spelled, and their password; a wrong password and an unknown name are
// turned down alike.
func TestLocalSignIn(t *testing.T) {
	g := localGateway(t, "/nonexistent")
	for name, try := range map[string][2]string{
		"a wrong password": {"ada", "user1password"},
		"an unknown name":  {"grace", "ada password"},
		"a mailbox":        {"user1@mail.localhost", "user1password"},
	} {
		if response := g.signIn(g.client(), try[0], try[1]); response.StatusCode != http.StatusUnauthorized {
			t.Errorf("%s: %d", name, response.StatusCode)
		}
	}
	client := g.client()
	if response := g.signIn(client, " ADA ", "ada password"); response.StatusCode != http.StatusSeeOther {
		t.Fatalf("sign-in: %d", response.StatusCode)
	}
	if status, out := g.call(client, "system.check", nil); status != http.StatusOK {
		t.Fatalf("signed in: %d %s", status, out["error"])
	}

	if _, err := g.users.createLocal("ada", "again"); !errors.Is(err, errUserExists) {
		t.Fatalf("the same name again: %v", err)
	}
	for _, name := range []string{"", ".ada", "ada lovelace", strings.Repeat("a", 65), "ada/../x"} {
		if _, err := g.users.createLocal(name, "pw"); !errors.Is(err, errBadUserName) {
			t.Errorf("%q: %v", name, err)
		}
	}
}

// A stored session of a user of the gateway's own finds them again by name,
// and only them.
func TestLocalSessionFindsItsUser(t *testing.T) {
	users, cfg := testUsers(t)
	users.iterations = 1000
	cfg.SignIn = signInLocal
	ada, err := users.createLocal("ada", "pw")
	if err != nil {
		t.Fatal(err)
	}
	if user, err := users.find(cfg, "ada", ada.ID); err != nil || user.ID != ada.ID {
		t.Fatalf("find: %v %v", user, err)
	}
	if _, err := users.find(cfg, "ada", strings.Repeat("0", 32)); !errors.Is(err, errNoUser) {
		t.Fatalf("another user's session: %v", err)
	}
	if _, err := users.find(cfg, "grace", ada.ID); !errors.Is(err, errNoUser) {
		t.Fatalf("an unknown name: %v", err)
	}
}

// A user of the gateway's own starts with no mailbox, adds one and removes
// it: none is the one they sign in with.
func TestLocalUserAddsAndRemovesMailboxes(t *testing.T) {
	g := localGateway(t, "/nonexistent")
	client := g.client()
	g.signIn(client, "ada", "ada password")
	user, err := g.users.localUser("ada", "")
	if err != nil {
		t.Fatal(err)
	}
	if len(user.Accounts) != 0 {
		t.Fatalf("a new user's accounts: %+v", user.Accounts)
	}
	status, out := g.callWith(client, "account.addPassword", map[string]any{"email": "user1@mail.localhost", "password": "user1password"})
	if status != http.StatusOK {
		t.Fatalf("add: %d %s", status, out["error"])
	}
	id := addedAccount(t, out)
	if status, out := g.callWith(client, "account.remove", map[string]any{"id": id}); status != http.StatusOK {
		t.Fatalf("remove: %d %s", status, out["error"])
	}
	if accounts, _ := g.users.accountsOf(user.ID); len(accounts) != 0 {
		t.Fatalf("after remove: %+v", accounts)
	}
	// Their worker is told they have none, so it removes what it stored.
	w := &worker{pool: g.pool, user: user.ID}
	line, err := w.bootstrap(&Session{Credentials: g.users.credentials(user.ID, "ada password")})
	if err != nil || !strings.Contains(string(line), `"accounts":[]`) {
		t.Fatalf("bootstrap: %s %v", line, err)
	}
}

// The worker of a user of the gateway's own holds the mailboxes they added,
// and none once they removed the last.
func TestLocalUsersWorker(t *testing.T) {
	g := localGateway(t, coreBinary(t))
	client := g.client()
	g.signIn(client, "ada", "ada password")
	list := func() int {
		t.Helper()
		status, out := g.call(client, "account.list", nil)
		if status != http.StatusOK {
			t.Fatalf("account.list: %d %s", status, out["error"])
		}
		var result struct {
			Accounts []json.RawMessage `json:"accounts"`
		}
		if err := json.Unmarshal(out["result"], &result); err != nil {
			t.Fatal(err)
		}
		return len(result.Accounts)
	}
	if n := list(); n != 0 {
		t.Fatalf("a new user's worker: %d accounts", n)
	}
	status, out := g.callWith(client, "account.addPassword", map[string]any{"email": "user1@mail.localhost", "password": "user1password"})
	if status != http.StatusOK {
		t.Fatalf("add: %d %s", status, out["error"])
	}
	id := addedAccount(t, out)
	if n := list(); n != 1 {
		t.Fatalf("after adding: %d accounts", n)
	}
	if status, out := g.callWith(client, "account.remove", map[string]any{"id": id}); status != http.StatusOK {
		t.Fatalf("remove: %d %s", status, out["error"])
	}
	if n := list(); n != 0 {
		t.Fatalf("after removing the last: %d accounts", n)
	}
}

// meron-server adduser makes a user of the gateway's own, the password read
// from stdin.
func TestAddUserCommand(t *testing.T) {
	data := t.TempDir()
	getenv := func(key string) string {
		if key == "MERON_SERVER_DATA" {
			return data
		}
		return ""
	}
	var out bytes.Buffer
	if err := command([]string{"adduser", "Grace"}, getenv, strings.NewReader("grace password\n"), &out); err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(out.String(), "created grace (") {
		t.Fatalf("output: %q", out.String())
	}
	keys, err := loadKeys(filepath.Join(data, "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := newUsers(data, keys).signInLocal("grace", "grace password"); err != nil {
		t.Fatalf("sign in as the new user: %v", err)
	}
	for name, args := range map[string][]string{"no name": {"adduser"}, "another command": {"rmuser", "grace"}} {
		if err := command(args, getenv, strings.NewReader("pw\n"), &out); err == nil {
			t.Errorf("%s: no error", name)
		}
	}
	if err := command([]string{"adduser", "ada"}, getenv, strings.NewReader("\n"), &out); err == nil {
		t.Error("no password: no error")
	}
}
