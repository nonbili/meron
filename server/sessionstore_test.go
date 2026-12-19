package main

import (
	"bytes"
	"context"
	"os"
	"path/filepath"
	"testing"
	"time"
)

type sessionsFixture struct {
	users *Users
	cfg   Config
	store *sessionStore
}

func newSessionsFixture(t *testing.T) *sessionsFixture {
	t.Helper()
	users, cfg := testUsers(t)
	return &sessionsFixture{users: users, cfg: cfg, store: newSessionStore(cfg.Data, users.keys)}
}

// sessions is the gateway's sessions as one started now would have them.
func (f *sessionsFixture) sessions(now time.Time) *Sessions {
	sessions := newSessions(time.Hour, f.store, func(email, user string) (*User, error) {
		return f.users.find(f.cfg, email, user)
	})
	sessions.now = func() time.Time { return now }
	return sessions
}

func (f *sessionsFixture) signIn(t *testing.T, sessions *Sessions, email, password string) string {
	t.Helper()
	user, err := f.users.signIn(f.cfg, email)
	if err != nil {
		t.Fatal(err)
	}
	return sessions.create(user.ID, email, "", user.Accounts, password)
}

// A session outlives the gateway that signed it in: the next one brings it
// back from disk, password and accounts included.
func TestSessionsSurviveARestart(t *testing.T) {
	f := newSessionsFixture(t)
	start := time.Now()
	id := f.signIn(t, f.sessions(start), "ada@example.com", "secret-pw")

	restarted := f.sessions(start.Add(10 * time.Minute))
	session, ok := restarted.get(id)
	if !ok {
		t.Fatal("session lost in the restart")
	}
	if session.Email != "ada@example.com" || len(session.Accounts) != 1 || session.Accounts[0].ID != mailAccount {
		t.Fatalf("session: %+v", session)
	}
	secret, err := session.Credentials.Secrets(context.Background(), mailAccount)
	if err != nil || string(secret) != `{"password":"secret-pw"}` {
		t.Fatalf("secrets: %s %v", secret, err)
	}
	// Another token of the same shape opens nothing.
	if _, ok := restarted.get("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"); ok {
		t.Fatal("an unknown token signed in")
	}
}

// The disk gives neither the password nor the address away, nor the token.
func TestSessionsKeepSecretsOffTheDisk(t *testing.T) {
	f := newSessionsFixture(t)
	id := f.signIn(t, f.sessions(time.Now()), "ada@example.com", "secret-pw")
	entries, err := os.ReadDir(f.store.dir)
	if err != nil || len(entries) != 1 {
		t.Fatalf("session files: %v %v", entries, err)
	}
	data, err := os.ReadFile(filepath.Join(f.store.dir, entries[0].Name()))
	if err != nil {
		t.Fatal(err)
	}
	for _, secret := range []string{"secret-pw", "ada@example.com", id} {
		if bytes.Contains(data, []byte(secret)) || entries[0].Name() == secret {
			t.Errorf("session file gives %q away", secret)
		}
	}
}

// A session idle too long before the restart doesn't come back, and its file
// goes.
func TestSessionsExpireAcrossARestart(t *testing.T) {
	f := newSessionsFixture(t)
	start := time.Now()
	id := f.signIn(t, f.sessions(start), "ada@example.com", "secret-pw")
	if _, ok := f.sessions(start.Add(2 * time.Hour)).get(id); ok {
		t.Fatal("an idle session came back")
	}
	if _, err := os.Stat(f.store.path(id)); !os.IsNotExist(err) {
		t.Fatalf("idle session file: %v", err)
	}
}

// Use keeps a session alive across restarts: each restart counts idleness
// from its last use, not from sign-in.
func TestSessionsRecordUse(t *testing.T) {
	f := newSessionsFixture(t)
	start := time.Now()
	sessions := f.sessions(start)
	id := f.signIn(t, sessions, "ada@example.com", "secret-pw")
	sessions.now = func() time.Time { return start.Add(50 * time.Minute) }
	if _, ok := sessions.get(id); !ok {
		t.Fatal("session lost")
	}
	if _, ok := f.sessions(start.Add(100 * time.Minute)).get(id); !ok {
		t.Fatal("a session in use expired across the restart")
	}
}

// Signing out removes the session from disk too, and a restarted gateway's
// sweep removes idle ones it never loaded while keeping live ones.
func TestSessionsSignOutAndSweep(t *testing.T) {
	f := newSessionsFixture(t)
	start := time.Now()
	sessions := f.sessions(start)
	gone := f.signIn(t, sessions, "ada@example.com", "pw")
	sessions.remove(gone)
	if _, ok := f.sessions(start).get(gone); ok {
		t.Fatal("a signed-out session came back")
	}

	stale := f.signIn(t, sessions, "ada@example.com", "pw")
	later := f.sessions(start.Add(2 * time.Hour))
	live := f.signIn(t, later, "grace@example.com", "pw")
	later.sweep()
	if _, err := os.Stat(f.store.path(stale)); !os.IsNotExist(err) {
		t.Fatalf("stale session file: %v", err)
	}
	if _, err := os.Stat(f.store.path(live)); err != nil {
		t.Fatalf("live session file: %v", err)
	}
}

// A session doesn't bring back a sign-in the administrator removed, nor
// create one: only signing in again, with the password checked, does.
func TestSessionsDontRestoreARemovedSignIn(t *testing.T) {
	f := newSessionsFixture(t)
	start := time.Now()
	id := f.signIn(t, f.sessions(start), "ada@example.com", "pw")
	if err := os.RemoveAll(filepath.Join(f.cfg.Data, "signins")); err != nil {
		t.Fatal(err)
	}
	if _, ok := f.sessions(start).get(id); ok {
		t.Fatal("a session restored a removed sign-in")
	}
	if _, err := os.Stat(filepath.Join(f.cfg.Data, "signins")); !os.IsNotExist(err) {
		t.Fatalf("restoring a session created a sign-in: %v", err)
	}
	if _, err := os.Stat(f.store.path(id)); !os.IsNotExist(err) {
		t.Fatalf("session file kept: %v", err)
	}
}

// A session whose address now leads to another user doesn't come back, and
// doesn't touch that user's record on the way.
func TestSessionsLeaveAnotherUsersRecordAlone(t *testing.T) {
	f := newSessionsFixture(t)
	start := time.Now()
	id := f.signIn(t, f.sessions(start), "ada@example.com", "pw")
	grace, err := f.users.signIn(f.cfg, "grace@example.com")
	if err != nil {
		t.Fatal(err)
	}
	// The administrator points Ada's sign-in at Grace.
	index := filepath.Join(f.cfg.Data, "signins", f.users.keys.signInKey("imap:ada@example.com"))
	if err := os.WriteFile(index, []byte(grace.ID+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	before, err := os.ReadFile(f.users.recordPath(grace.ID))
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := f.sessions(start).get(id); ok {
		t.Fatal("a session came back as another user")
	}
	after, err := os.ReadFile(f.users.recordPath(grace.ID))
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(before, after) {
		t.Fatal("restoring a session changed another user's record")
	}
}

// However much it is used, a session ends maxSessionLife after sign-in.
func TestSessionLifetime(t *testing.T) {
	now := time.Now()
	s := newSessions(time.Hour, nil, nil)
	s.now = func() time.Time { return now }
	id := s.create("u1", "user1@mail.localhost", "", nil, "pw")
	for range 31 {
		now = now.Add(24 * time.Hour)
		s.mu.Lock()
		s.byID[id].lastSeen = now
		s.mu.Unlock()
	}
	if _, ok := s.get(id); ok {
		t.Fatal("a session outlived maxSessionLife")
	}
}

// Signing in once more than maxUserSessions signs the least recently used
// session out.
func TestUserSessionLimit(t *testing.T) {
	now := time.Now()
	s := newSessions(time.Hour, nil, nil)
	s.now = func() time.Time { return now }
	first := s.create("u1", "user1@mail.localhost", "", nil, "pw")
	for range maxUserSessions {
		now = now.Add(time.Second)
		s.create("u1", "user1@mail.localhost", "", nil, "pw")
	}
	other := s.create("u2", "user2@mail.localhost", "", nil, "pw")
	if _, ok := s.get(first); ok {
		t.Fatal("the oldest session stayed past the limit")
	}
	if _, ok := s.get(other); !ok {
		t.Fatal("another user's session went")
	}
}
