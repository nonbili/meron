package main

import (
	"bytes"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func testUsers(t *testing.T) (*Users, Config) {
	t.Helper()
	cfg := Config{
		Data: t.TempDir(),
		IMAP: Endpoint{Host: "imap.example.com", Port: 993, Security: "tls"},
		SMTP: Endpoint{Host: "smtp.example.com", Port: 465, Security: "tls"},
	}
	keys, err := loadKeys(filepath.Join(cfg.Data, "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	return newUsers(cfg.Data, keys), cfg
}

// A new user gets a random id, not one derived from their address, and keeps
// it on every sign-in, however the domain is spelled.
func TestUsersNewUserKeepsARandomID(t *testing.T) {
	users, cfg := testUsers(t)
	first, err := users.signIn(cfg, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	if !validUserID.MatchString(first.ID) || first.ID == userID("ada@example.com") {
		t.Fatalf("id %q", first.ID)
	}
	again, err := users.signIn(cfg, "ada@Example.COM")
	if err != nil {
		t.Fatal(err)
	}
	if again.ID != first.ID {
		t.Fatalf("second sign-in: %q, want %q", again.ID, first.ID)
	}
	other, err := users.signIn(cfg, "grace@example.com")
	if err != nil {
		t.Fatal(err)
	}
	if other.ID == first.ID {
		t.Fatal("two addresses share a user")
	}
	if len(first.Accounts) != 1 || first.Accounts[0].ID != mailAccount || first.Accounts[0].Email != "ada@example.com" ||
		first.Accounts[0].IMAP != cfg.IMAP || first.Accounts[0].SMTP != cfg.SMTP {
		t.Fatalf("accounts: %+v", first.Accounts)
	}
}

// One who signed in before records existed keeps the folder their store is in.
func TestUsersKeepTheProfileOfAnEarlierSignIn(t *testing.T) {
	users, cfg := testUsers(t)
	legacy := profileDir(cfg.Data, userID("ada@example.com"))
	if err := os.MkdirAll(legacy, 0o700); err != nil {
		t.Fatal(err)
	}
	user, err := users.signIn(cfg, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	if user.ID != userID("ada@example.com") {
		t.Fatalf("id %q, want the folder's", user.ID)
	}
}

// The sign-in account follows the administrator's servers; a changed record
// is kept.
func TestUsersFollowTheConfiguredServers(t *testing.T) {
	users, cfg := testUsers(t)
	user, err := users.signIn(cfg, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	cfg.IMAP.Host = "mail.example.com"
	if _, err := users.signIn(cfg, "ada@example.com"); err != nil {
		t.Fatal(err)
	}
	stored, err := users.load(user.ID)
	if err != nil {
		t.Fatal(err)
	}
	if len(stored.Accounts) != 1 || stored.Accounts[0].IMAP.Host != "mail.example.com" {
		t.Fatalf("accounts: %+v", stored.Accounts)
	}
}

// Neither the index nor the record gives the address away, and a record
// moved into another user's folder doesn't open.
func TestUsersKeepAddressesOffTheDisk(t *testing.T) {
	users, cfg := testUsers(t)
	ada, err := users.signIn(cfg, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	grace, err := users.signIn(cfg, "grace@example.com")
	if err != nil {
		t.Fatal(err)
	}
	err = filepath.WalkDir(cfg.Data, func(path string, d os.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		if strings.Contains(path, "example") {
			t.Errorf("file name gives an address away: %s", path)
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		if bytes.Contains(data, []byte("example")) {
			t.Errorf("%s holds an address in the clear", path)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	sealed, err := os.ReadFile(users.recordPath(ada.ID))
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(users.recordPath(grace.ID), sealed, 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := users.load(grace.ID); err == nil {
		t.Fatal("a record opened in another user's folder")
	}
}

// A user has so many mailboxes and no more; those over a lowered limit stay.
func TestMailboxesAreBounded(t *testing.T) {
	users, cfg := testUsers(t)
	users.iterations = 1
	users.maxMailboxes = 3
	user, err := users.createLocal("ada", "ada password")
	if err != nil {
		t.Fatal(err)
	}
	key, err := users.vaultKey(user.ID, "ada password")
	if err != nil {
		t.Fatal(err)
	}
	var first MailAccount
	add := func(i int) (MailAccount, error) {
		return users.addAccount(user.ID, key, MailAccount{Email: fmt.Sprintf("ada%d@example.com", i), IMAP: cfg.IMAP, SMTP: cfg.SMTP}, passwordSecret("pw"))
	}
	for i := range 3 {
		account, err := add(i)
		if err != nil {
			t.Fatal(err)
		}
		if i == 0 {
			first = account
		}
	}
	if _, err := add(3); !errors.Is(err, errTooManyMailboxes) {
		t.Fatalf("one too many: %v", err)
	}
	users.maxMailboxes = 1
	if accounts, err := users.accountsOf(user.ID); err != nil || len(accounts) != 3 {
		t.Fatalf("after lowering the limit: %d, %v", len(accounts), err)
	}
	if err := users.reconnectAccount(user.ID, key, first.ID, passwordSecret("new"), nil); err != nil {
		t.Fatalf("reconnecting one over the limit: %v", err)
	}
}
