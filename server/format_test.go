package main

import (
	"context"
	"crypto/ecdh"
	"crypto/rand"
	"encoding/json"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// What every testdata/data-v* folder holds: ada, who signs in with a
// mailbox, and bob, a user of the gateway's own. Each has a mailbox they
// added, a browser's session and a device's; ada's phone is registered for
// push. From format 2, also carol, who signs in at a provider, with a
// mailbox they added; from format 3, a second one, shared with bob.
const (
	fixtureAda         = "ada@example.com"
	fixtureAdaPassword = "ada mailbox password"
	fixtureBob         = "bob"
	fixtureBobPassword = "bob gateway password"
	fixtureIssuer      = "https://id.example.com"
	fixtureCarol       = "carol@example.com"
	fixtureAdded       = "added mailbox password"
	fixtureShared      = "shared@example.com"
	fixtureEndpoint    = "https://push.example.com/ada"
)

func fixtureToken(user, kind string) string {
	return (user + "-" + kind + "-" + strings.Repeat("x", 43))[:43]
}

func fixtureConfig(data, signIn string) Config {
	return Config{
		Data: data, SignIn: signIn, MailboxHosts: mailboxHostsConfigured,
		IMAP: Endpoint{Host: "imap.example.com", Port: 993, Security: "tls"},
		SMTP: Endpoint{Host: "smtp.example.com", Port: 465, Security: "tls"},
	}
}

// TestWriteFormatFixture writes testdata/data-v<dataFormat>, once per
// format, with MERON_WRITE_FIXTURE=1. It never replaces one: those of
// released formats are what their gateways wrote.
func TestWriteFormatFixture(t *testing.T) {
	if os.Getenv("MERON_WRITE_FIXTURE") != "1" {
		t.Skip("writes testdata: set MERON_WRITE_FIXTURE=1")
	}
	data := filepath.Join("testdata", fmt.Sprintf("data-v%d", dataFormat))
	if _, err := os.Stat(data); err == nil {
		t.Fatalf("%s is there already", data)
	}
	must := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	must(openFormatFor(Config{Data: data, SignIn: signInOIDC, Sharing: true}))
	keys, err := loadKeys(filepath.Join(data, "master.key"))
	must(err)
	users := newUsers(data, keys)
	carol, err := users.signInOIDC(fixtureIssuer, "carol-subject", fixtureCarol)
	must(err)
	carolKey, err := users.credentials(carol.ID, "").vaultKey()
	must(err)
	_, err = users.addAccount(carol.ID, carolKey, MailAccount{Email: "added-carol@example.com", Name: "Added"}, passwordSecret(fixtureAdded))
	must(err)
	ada, err := users.signIn(fixtureConfig(data, signInIMAP), fixtureAda)
	must(err)
	bob, err := users.createLocal(fixtureBob, fixtureBobPassword)
	must(err)
	shared, err := users.addAccount(carol.ID, carolKey, MailAccount{Email: fixtureShared, Name: "Shared"}, passwordSecret(fixtureAdded))
	must(err)
	must(users.share(carol.ID, fixtureCarol, carolKey, shared.ID))
	token, _, err := users.invite(carol.ID, shared.ID)
	must(err)
	_, err = users.join(bob.ID, fixtureBob, token)
	must(err)
	background := newBackground(data, keys)
	for _, user := range []struct {
		id, name, password string
	}{{ada.ID, fixtureAda, fixtureAdaPassword}, {bob.ID, fixtureBob, fixtureBobPassword}} {
		key, err := users.vaultKey(user.id, user.password)
		must(err)
		config := fixtureConfig(data, "")
		_, err = users.addAccount(user.id, key, MailAccount{
			Email: "added-" + user.id[:4] + "@example.com", Name: "Added", IMAP: config.IMAP, SMTP: config.SMTP,
		}, passwordSecret(fixtureAdded))
		must(err)
		accounts, err := users.accountsOf(user.id)
		must(err)
		_, err = background.refresh(context.Background(), user.id, accounts, users.credentials(user.id, user.password))
		must(err)
		session := storedSession{User: user.id, Email: user.name, Password: user.password, Created: 1767225600}
		must(newSessionStore(data, keys).save(fixtureToken(user.name, "browser"), session))
		session.Device = "Phone"
		must(newDeviceStore(data, keys).save(fixtureToken(user.name, "device"), session))
	}
	phone, err := ecdh.P256().GenerateKey(rand.Reader)
	must(err)
	pushes := newPushes(data, keys)
	pushes.byUser[ada.ID] = map[string]pushRegistration{"phone": {
		Endpoint: fixtureEndpoint, P256DH: phone.PublicKey().Bytes(), Auth: make([]byte, 16), Device: "Phone",
	}}
	must(pushes.save(ada.ID))
}

// copyFixture copies a data folder out of testdata, private as a gateway
// leaves it: git keeps no such modes.
func copyFixture(t *testing.T, from string) string {
	t.Helper()
	to := filepath.Join(t.TempDir(), "data")
	err := filepath.WalkDir(from, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(from, path)
		if err != nil {
			return err
		}
		if entry.IsDir() {
			return os.MkdirAll(filepath.Join(to, rel), 0o700)
		}
		raw, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		return os.WriteFile(filepath.Join(to, rel), raw, 0o600)
	})
	if err != nil {
		t.Fatal(err)
	}
	return to
}

// Whatever format a data folder is of, the gateway opens everything in it:
// an upgrade loses no user, password, session or push registration.
func TestReadsEarlierFormats(t *testing.T) {
	for format := 1; format <= dataFormat; format++ {
		t.Run(fmt.Sprintf("v%d", format), func(t *testing.T) {
			data := copyFixture(t, filepath.Join("testdata", fmt.Sprintf("data-v%d", format)))
			readsFixture(t, data)
			if format >= oidcFormat {
				readsCarol(t, data)
			}
			if format >= sharingFormat {
				readsShared(t, data)
			}
		})
	}
	// Folders from before the format was written down are of format 1.
	t.Run("unmarked", func(t *testing.T) {
		data := copyFixture(t, filepath.Join("testdata", "data-v1"))
		if err := os.Remove(formatPath(data)); err != nil {
			t.Fatal(err)
		}
		readsFixture(t, data)
	})
}

func readsCarol(t *testing.T, data string) {
	t.Helper()
	keys, err := loadKeys(filepath.Join(data, "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	users := newUsers(data, keys)
	carol, err := users.signInOIDC(fixtureIssuer, "carol-subject", fixtureCarol)
	if err != nil {
		t.Fatal(err)
	}
	if len(carol.Accounts) != 1 {
		t.Fatalf("carol: %+v", carol)
	}
	secret, err := users.credentials(carol.ID, "").Secrets(context.Background(), carol.Accounts[0].ID)
	if err != nil || !strings.Contains(string(secret), fixtureAdded) {
		t.Fatalf("carol's added mailbox: %s %v", secret, err)
	}
}

func readsShared(t *testing.T, data string) {
	t.Helper()
	keys, err := loadKeys(filepath.Join(data, "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	users := newUsers(data, keys)
	bob, err := users.signInLocal(fixtureBob, fixtureBobPassword)
	if err != nil {
		t.Fatal(err)
	}
	accounts, err := users.accountsOf(bob.ID)
	if err != nil || len(accounts) != 2 || accounts[1].Email != fixtureShared || !accounts[1].ofAnother() || accounts[1].Shared.PermanentDelete {
		t.Fatalf("bob's mailboxes: %+v %v", accounts, err)
	}
	secret, err := users.credentials(bob.ID, fixtureBobPassword).Secrets(context.Background(), accounts[1].ID)
	if err != nil || !strings.Contains(string(secret), fixtureAdded) {
		t.Fatalf("the mailbox shared with bob: %s %v", secret, err)
	}
}

func readsFixture(t *testing.T, data string) {
	t.Helper()
	must := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	must(openFormat(data))
	if said, err := checkFormat(data); !said || err != nil {
		t.Fatalf("format after opening: %v %v", said, err)
	}
	keys, err := loadKeys(filepath.Join(data, "master.key"))
	must(err)
	users := newUsers(data, keys)
	ada, _, err := users.userByName(fixtureAda)
	must(err)
	bob, err := users.signInLocal(fixtureBob, fixtureBobPassword)
	must(err)

	background := newBackground(data, keys)
	for _, user := range []struct {
		user           *User
		name, password string
		mailboxes      int
	}{{ada, fixtureAda, fixtureAdaPassword, 2}, {bob, fixtureBob, fixtureBobPassword, 1}} {
		if len(user.user.Accounts) != user.mailboxes {
			t.Fatalf("%s has %d mailboxes, want %d", user.name, len(user.user.Accounts), user.mailboxes)
		}
		added := user.user.Accounts[len(user.user.Accounts)-1]
		if added.Name != "Added" || added.IMAP.Host != "imap.example.com" || added.SMTP.Port != 465 {
			t.Fatalf("%s's added mailbox: %+v", user.name, added)
		}
		for from, credentials := range map[string]Credentials{
			"vault":      users.credentials(user.user.ID, user.password),
			"background": background.credentials(user.user.ID),
		} {
			raw, err := credentials.Secrets(context.Background(), added.ID)
			must(err)
			var secret struct {
				Password string `json:"password"`
			}
			must(json.Unmarshal(raw, &secret))
			if secret.Password != fixtureAdded {
				t.Fatalf("%s's added mailbox, from the %s: %s", user.name, from, raw)
			}
		}
		for kind, store := range map[string]*sessionStore{
			"browser": newSessionStore(data, keys), "device": newDeviceStore(data, keys),
		} {
			session, _, err := store.load(fixtureToken(user.name, kind))
			must(err)
			if session.User != user.user.ID || session.Email != user.name || session.Password != user.password || session.Created == 0 {
				t.Fatalf("%s's %s session: %+v", user.name, kind, session)
			}
			if (session.Device == "Phone") != (kind == "device") {
				t.Fatalf("%s's %s session is on %q", user.name, kind, session.Device)
			}
		}
	}

	pushes := newPushes(data, keys)
	must(pushes.load())
	phone := pushes.byUser[ada.ID]["phone"]
	if phone.Endpoint != fixtureEndpoint || len(phone.P256DH) != 65 || len(phone.Auth) != 16 {
		t.Fatalf("ada's push registration: %+v", phone)
	}
}

// A data folder a newer gateway wrote is refused whole, by the gateway and
// the administrator's commands alike, and nothing in it is touched.
func TestNewerFormatIsRefused(t *testing.T) {
	data := t.TempDir()
	newer := []byte(fmt.Sprintf("%d\n", dataFormat+1))
	if err := os.WriteFile(formatPath(data), newer, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := openFormat(data); err == nil || !strings.Contains(err.Error(), "newer meron-server") {
		t.Fatalf("the gateway: %v", err)
	}
	for _, args := range [][]string{{"adduser", "ada"}, {"passwd", "ada"}, {"deluser", "ada"}, {"users"}} {
		if _, err := runAdmin(t, data, "ada password\n", args...); err == nil || !strings.Contains(err.Error(), "newer meron-server") {
			t.Fatalf("%s: %v", args[0], err)
		}
	}
	entries, err := os.ReadDir(data)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 1 {
		t.Fatalf("a refused folder was written to: %v", entries)
	}
	if raw, err := os.ReadFile(formatPath(data)); err != nil || string(raw) != string(newer) {
		t.Fatalf("its format: %q %v", raw, err)
	}
}

func TestUnreadableFormatIsRefused(t *testing.T) {
	for _, content := range []string{"", "one\n", "0\n", "-1\n"} {
		data := t.TempDir()
		if err := os.WriteFile(formatPath(data), []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
		if err := openFormat(data); err == nil {
			t.Fatalf("%q was taken for a format", content)
		}
	}
}

// adduser marks a folder no gateway has run on yet; listing users writes
// no mark.
func TestAddUserMarksANewFolder(t *testing.T) {
	data := filepath.Join(t.TempDir(), "data")
	if _, err := runAdmin(t, data, "", "users"); err != nil {
		t.Fatal(err)
	}
	if said, err := checkFormat(data); said || err != nil {
		t.Fatalf("after users: %v %v", said, err)
	}
	if _, err := runAdmin(t, data, "ada password\n", "adduser", "ada"); err != nil {
		t.Fatal(err)
	}
	if said, err := checkFormat(data); !said || err != nil {
		t.Fatalf("after adduser: %v %v", said, err)
	}
}

// A data folder with users opens with their master key only: a missing one
// isn't replaced, and another is refused, with everything left as it was.
func TestMasterKeyMustBeTheDatas(t *testing.T) {
	data := copyFixture(t, filepath.Join("testdata", "data-v1"))
	key := filepath.Join(data, "master.key")
	if _, err := openKeys(data, key); err != nil {
		t.Fatalf("its own key: %v", err)
	}
	right, err := os.ReadFile(key)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(key); err != nil {
		t.Fatal(err)
	}
	if _, err := openKeys(data, key); err == nil || !strings.Contains(err.Error(), "is missing") {
		t.Fatalf("no key: %v", err)
	}
	if _, err := os.Stat(key); !os.IsNotExist(err) {
		t.Fatalf("a new key was made: %v", err)
	}
	if err := os.WriteFile(key, make([]byte, len(right)), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := openKeys(data, key); err == nil || !strings.Contains(err.Error(), "opens none") {
		t.Fatalf("another key: %v", err)
	}
	if _, err := runAdmin(t, data, "carol password\n", "adduser", "carol"); err == nil {
		t.Fatal("adduser took another key")
	}
}
