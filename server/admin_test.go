package main

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// adminEnv is the environment the administrator's commands run in: the data
// folder only.
func adminEnv(data string) func(string) string {
	return func(key string) string {
		if key == "MERON_SERVER_DATA" {
			return data
		}
		return ""
	}
}

func runAdmin(t *testing.T, data, stdin string, args ...string) (string, error) {
	t.Helper()
	var out bytes.Buffer
	err := command(args, adminEnv(data), strings.NewReader(stdin), &out)
	return out.String(), err
}

// The administrator gives no user a password shorter than minAdminPassword.
func TestAdminPasswordsHaveAMinimumLength(t *testing.T) {
	data := t.TempDir()
	if _, err := runAdmin(t, data, "short pw\n", "adduser", "ada"); err == nil || !strings.Contains(err.Error(), "at least 12") {
		t.Fatalf("a short password: %v", err)
	}
	if _, err := runAdmin(t, data, "ada password\n", "adduser", "ada"); err != nil {
		t.Fatal(err)
	}
	if _, err := runAdmin(t, data, "too short\n", "passwd", "ada"); err == nil {
		t.Fatal("passwd took a short password")
	}
}

// meron-server passwd gives a user a new password: the old one no longer
// signs in, sessions from before it don't come back, and what was sealed
// under it, or kept for the devices it signed in, is gone.
func TestPasswdSignsEverySessionOut(t *testing.T) {
	f := newSessionsFixture(t)
	f.cfg.SignIn = signInLocal
	if _, err := f.users.createLocal("ada", "ada password"); err != nil {
		t.Fatal(err)
	}
	ada, err := f.users.localUser("ada", "")
	if err != nil {
		t.Fatal(err)
	}
	// Signed in a while ago, to tell it from the change.
	before := time.Now().Add(-time.Minute)
	id := f.sessions(before).create(ada.ID, "ada", "", nil, "ada password")
	profile := profileDir(f.cfg.Data, ada.ID)
	for _, file := range []string{"vault.json", "background.json", "push.json"} {
		if err := os.WriteFile(filepath.Join(profile, file), []byte("{}"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	out, err := runAdmin(t, f.cfg.Data, "new ada password\n", "passwd", "Ada")
	if err != nil || !strings.HasPrefix(out, "changed the password of ada (") {
		t.Fatalf("passwd: %q %v", out, err)
	}
	if _, err := f.users.signInLocal("ada", "ada password"); !errors.Is(err, errBadCredentials) {
		t.Fatalf("the old password: %v", err)
	}
	if _, err := f.users.signInLocal("ada", "new ada password"); err != nil {
		t.Fatalf("the new password: %v", err)
	}
	if _, ok := f.sessions(time.Now()).get(id); ok {
		t.Fatal("a session from before the change came back")
	}
	for _, file := range []string{"vault.json", "background.json", "push.json"} {
		if _, err := os.Stat(filepath.Join(profile, file)); !os.IsNotExist(err) {
			t.Errorf("%s kept: %v", file, err)
		}
	}
	// One signed in after it comes back.
	after := time.Now().Add(time.Second)
	if ada, err = f.users.localUser("ada", ""); err != nil {
		t.Fatal(err)
	}
	id = f.sessions(after).createFor(ada, "ada", "", "new ada password")
	if _, ok := f.sessions(after).get(id); !ok {
		t.Fatal("a session from after the change didn't come back")
	}
	if _, err := runAdmin(t, f.cfg.Data, "grace password\n", "passwd", "grace"); err == nil {
		t.Fatal("passwd of no such user")
	}
}

// meron-server deluser removes a user, local or signing in with a mailbox:
// their sign-in and folder go, and so do their sessions.
func TestDeluserRemovesAUser(t *testing.T) {
	f := newSessionsFixture(t)
	start := time.Now()
	id := f.signIn(t, f.sessions(start), "grace@example.com", "pw")
	grace, err := f.users.signIn(f.cfg, "grace@example.com")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := runAdmin(t, f.cfg.Data, "ada password\n", "adduser", "ada"); err != nil {
		t.Fatal(err)
	}
	out, err := runAdmin(t, f.cfg.Data, "", "users")
	if err != nil || !strings.Contains(out, "ada\t") || !strings.Contains(out, "grace@example.com\t"+grace.ID) {
		t.Fatalf("users: %q %v", out, err)
	}

	// The local part tells mailboxes apart; the domain doesn't.
	if _, err := runAdmin(t, f.cfg.Data, "", "deluser", "Grace@example.com"); err == nil {
		t.Fatal("deluser took another mailbox's address")
	}
	if out, err := runAdmin(t, f.cfg.Data, "", "deluser", "grace@Example.COM"); err != nil || out != "removed grace@example.com ("+grace.ID+")\n" {
		t.Fatalf("deluser: %q %v", out, err)
	}
	if _, err := os.Stat(profileDir(f.cfg.Data, grace.ID)); !os.IsNotExist(err) {
		t.Fatalf("folder kept: %v", err)
	}
	if _, ok := f.sessions(start).get(id); ok {
		t.Fatal("a removed user's session came back")
	}
	if _, err := runAdmin(t, f.cfg.Data, "", "deluser", "ada"); err != nil {
		t.Fatal(err)
	}
	if _, err := f.users.signInLocal("ada", "ada password"); !errors.Is(err, errBadCredentials) {
		t.Fatalf("a removed user signs in: %v", err)
	}
	if out, err := runAdmin(t, f.cfg.Data, "", "users"); err != nil || out != "" {
		t.Fatalf("users left: %q %v", out, err)
	}
	if _, err := runAdmin(t, f.cfg.Data, "", "deluser", "ada"); err == nil {
		t.Fatal("deluser of no such user")
	}
}

// passwd and deluser refuse to run beside a gateway on the same data.
func TestAdminCommandsWaitForTheGatewayToStop(t *testing.T) {
	data := t.TempDir()
	if _, err := runAdmin(t, data, "ada password\n", "adduser", "ada"); err != nil {
		t.Fatal(err)
	}
	unlock, err := lockData(data, false)
	if err != nil {
		t.Fatal(err)
	}
	for _, args := range [][]string{{"passwd", "ada"}, {"deluser", "ada"}} {
		if _, err := runAdmin(t, data, "new ada password\n", args...); err == nil || !strings.Contains(err.Error(), "stop it first") {
			t.Errorf("%s beside a gateway: %v", args[0], err)
		}
	}
	// Listing and adding change nothing a gateway holds.
	if _, err := runAdmin(t, data, "", "users"); err != nil {
		t.Fatal(err)
	}
	unlock()
	if _, err := runAdmin(t, data, "", "deluser", "ada"); err != nil {
		t.Fatalf("once stopped: %v", err)
	}
}

// Sessions from before a password change don't come back whatever the
// clock says: one from the change's very second, or from "later" on a clock
// since set back.
func TestPasswdEndsSessionsWhateverTheClock(t *testing.T) {
	f := newSessionsFixture(t)
	f.cfg.SignIn = signInLocal
	if _, err := f.users.createLocal("ada", "ada password"); err != nil {
		t.Fatal(err)
	}
	ada, err := f.users.localUser("ada", "")
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now()
	same := f.sessions(now).createFor(ada, "ada", "", "ada password")
	later := f.sessions(now.Add(time.Hour)).createFor(ada, "ada", "", "ada password")
	f.users.now = func() time.Time { return now }
	if _, err := f.users.setLocalPassword("ada", "new ada password"); err != nil {
		t.Fatal(err)
	}
	for name, id := range map[string]string{"the same second": same, "a clock set back": later} {
		if _, ok := f.sessions(now.Add(time.Hour)).get(id); ok {
			t.Errorf("%s: a session from before the change came back", name)
		}
	}
}

// A name both a user of the gateway's own and a mailbox user sign in with
// is refused; the id says which, and removes only that one.
func TestDeluserRefusesAnAmbiguousName(t *testing.T) {
	f := newSessionsFixture(t)
	mailbox, err := f.users.signIn(f.cfg, "ada@example.com")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := runAdmin(t, f.cfg.Data, "ada password!\n", "adduser", "ada@example.com"); err != nil {
		t.Fatal(err)
	}
	local, err := f.users.localUser("ada@example.com", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := runAdmin(t, f.cfg.Data, "", "deluser", "ada@example.com"); err == nil || !strings.Contains(err.Error(), "give id:<id> of the one meant") {
		t.Fatalf("an ambiguous name: %v", err)
	}
	if out, err := runAdmin(t, f.cfg.Data, "", "deluser", mailbox.ID); err != nil || out != "removed "+mailbox.ID+" ("+mailbox.ID+")\n" {
		t.Fatalf("by id: %q %v", out, err)
	}
	if _, err := f.users.signIn(f.cfg, "ada@example.com"); err != nil {
		t.Fatal(err)
	}
	if _, err := f.users.localUser("ada@example.com", local.ID); err != nil {
		t.Fatalf("the other user went too: %v", err)
	}
}

// A deletion cut short, its sign-in and record gone but the folder left,
// is finished by its id.
func TestDeluserFinishesByID(t *testing.T) {
	data := t.TempDir()
	if _, err := runAdmin(t, data, "ada password\n", "adduser", "ada"); err != nil {
		t.Fatal(err)
	}
	keys, err := loadKeys(filepath.Join(data, "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	ada, err := newUsers(data, keys).localUser("ada", "")
	if err != nil {
		t.Fatal(err)
	}
	profile := profileDir(data, ada.ID)
	if err := os.WriteFile(filepath.Join(profile, "meron.db"), []byte("mail"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.RemoveAll(filepath.Join(data, "signins")); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(filepath.Join(profile, "user.json")); err != nil {
		t.Fatal(err)
	}
	if _, err := runAdmin(t, data, "", "deluser", "ada"); err == nil {
		t.Fatal("found by a sign-in that is gone")
	}
	if _, err := runAdmin(t, data, "", "deluser", ada.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(profile); !os.IsNotExist(err) {
		t.Fatalf("folder kept: %v", err)
	}
}

// A user name that is also another user's id leads to both, and is refused;
// id: names the id alone.
func TestDeluserTellsANameFromAnID(t *testing.T) {
	data := t.TempDir()
	if _, err := runAdmin(t, data, "ada password\n", "adduser", "ada"); err != nil {
		t.Fatal(err)
	}
	keys, err := loadKeys(filepath.Join(data, "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	ada, err := newUsers(data, keys).localUser("ada", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := runAdmin(t, data, "a long password\n", "adduser", ada.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := runAdmin(t, data, "", "deluser", ada.ID); err == nil || !strings.Contains(err.Error(), "more than one user") {
		t.Fatalf("a name that is another's id: %v", err)
	}
	if out, err := runAdmin(t, data, "", "deluser", "id:"+ada.ID); err != nil || out != "removed "+ada.ID+" ("+ada.ID+")\n" {
		t.Fatalf("id: %q %v", out, err)
	}
	if out, err := runAdmin(t, data, "", "deluser", ada.ID); err != nil || !strings.HasPrefix(out, "removed "+ada.ID+" (") || strings.HasSuffix(out, "("+ada.ID+")\n") {
		t.Fatalf("the user named so, once the id is gone: %q %v", out, err)
	}
}
