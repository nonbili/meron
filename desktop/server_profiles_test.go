package meron

import (
	"errors"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
	"testing"
)

type memServerTokens struct {
	tokens     map[string]string
	failSet    bool
	failGet    bool
	failDelete bool
	// held, when set, holds Get until it closes: a core still starting.
	held chan struct{}
}

func newMemServerTokens() *memServerTokens { return &memServerTokens{tokens: map[string]string{}} }

func (m *memServerTokens) Get(key string) (string, error) {
	if m.held != nil {
		<-m.held
	}
	if m.failGet {
		return "", errors.New("keyring locked")
	}
	return m.tokens[key], nil
}

func (m *memServerTokens) Set(key, token string) error {
	if m.failSet {
		return errors.New("keyring locked")
	}
	m.tokens[key] = token
	return nil
}

func (m *memServerTokens) Delete(key string) error {
	if m.failDelete {
		return errors.New("keyring locked")
	}
	delete(m.tokens, key)
	return nil
}

func newTestServerProfiles(t *testing.T) (*serverProfiles, *memServerTokens, string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "config", "servers.json")
	tokens := newMemServerTokens()
	return newServerProfiles(path, tokens), tokens, path
}

// A sign-in is kept as a profile whose token is in the keyring, never in the
// file, which only its user can read; the app opens on it once chosen.
func TestServerProfileKeepsItsTokenInTheKeyring(t *testing.T) {
	profiles, tokens, path := newTestServerProfiles(t)
	added, err := profiles.add("mail.example.com/", "ada", "token-1", "", "Studio mail", "")
	if err != nil {
		t.Fatal(err)
	}
	p := added.Profile
	if !regexp.MustCompile(`^server-[0-9a-f]{16}$`).MatchString(p.ID) || p.URL != "https://mail.example.com" ||
		p.SignedInAs != "ada" || p.ServerName != "Studio mail" || len(added.Replaced) != 0 {
		t.Fatalf("added %+v", added)
	}
	if !strings.HasPrefix(p.TokenKey, p.ID+"-") || tokens.tokens[p.TokenKey] != "token-1" || len(tokens.tokens) != 1 {
		t.Fatalf("keyring: %v", tokens.tokens)
	}
	data, err := os.ReadFile(path)
	if err != nil || strings.Contains(string(data), "token-1") {
		t.Fatalf("servers.json: %v, or the token in it: %s", err, data)
	}
	info, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	// Windows reports no Unix permissions.
	if runtime.GOOS != "windows" && info.Mode().Perm() != 0o600 {
		t.Fatalf("servers.json mode: %v", info.Mode())
	}

	if active, _ := profiles.active(); active != nil {
		t.Fatalf("opened before chosen: %+v", active)
	}
	if err := profiles.setActive(p.ID); err != nil {
		t.Fatal(err)
	}
	active, token := profiles.active()
	if active == nil || active.ID != p.ID || token != "token-1" {
		t.Fatalf("active: %+v %q", active, token)
	}
	if err := profiles.setActive("server-nope"); err == nil {
		t.Fatal("chose a profile not kept")
	}
	if err := profiles.setActive(localProfileID); err != nil {
		t.Fatal(err)
	}
	if active, _ := profiles.active(); active != nil {
		t.Fatalf("still on the server: %+v", active)
	}
}

// Signing in again to the same server as the same user keeps the profile,
// and hands back the token it replaced; a name left empty keeps the one it
// had, unless signing in again to that very profile.
func TestSigningInAgainKeepsTheProfile(t *testing.T) {
	profiles, tokens, _ := newTestServerProfiles(t)
	first, _ := profiles.add("https://mail.example.com", "ada", "token-1", "Work", "", "")
	again, err := profiles.add("https://mail.example.com", "ada", "token-2", "", "Studio", "")
	if err != nil {
		t.Fatal(err)
	}
	if again.Profile.ID != first.Profile.ID || again.Profile.Name != "Work" || again.Profile.ServerName != "Studio" {
		t.Fatalf("again: %+v", again.Profile)
	}
	if len(again.Replaced) != 1 || again.Replaced[0].Token != "token-1" || tokens.tokens[again.Profile.TokenKey] != "token-2" || len(tokens.tokens) != 1 {
		t.Fatalf("replaced %+v, keyring %v", again.Replaced, tokens.tokens)
	}
	into, err := profiles.add("https://mail.example.com", "ada", "token-3", "", "Studio", first.Profile.ID)
	if err != nil || into.Profile.Name != "" {
		t.Fatalf("into: %+v %v", into.Profile, err)
	}
	if n := len(profiles.list()); n != 1 {
		t.Fatalf("%d profiles", n)
	}
}

// Signed in again into one profile as another user: that one's profile is
// signed in to again (or a new one kept), and into stays as it was, so
// nothing kept under its id reaches another user.
func TestSigningInAgainAsAnotherUserLeavesInto(t *testing.T) {
	profiles, tokens, _ := newTestServerProfiles(t)
	ada, _ := profiles.add("https://mail.example.com", "ada", "token-ada", "", "", "")
	bo, _ := profiles.add("https://mail.example.com", "bo", "token-bo", "", "", "")
	moved, err := profiles.add("https://mail.example.com", "ada", "token-new", "", "", bo.Profile.ID)
	if err != nil {
		t.Fatal(err)
	}
	if moved.Profile.ID != ada.Profile.ID || moved.Profile.SignedInAs != "ada" {
		t.Fatalf("moved: %+v", moved.Profile)
	}
	if len(moved.Replaced) != 1 || moved.Replaced[0].Token != "token-ada" {
		t.Fatalf("replaced: %+v", moved.Replaced)
	}
	if len(tokens.tokens) != 2 || tokens.tokens[bo.Profile.TokenKey] != "token-bo" {
		t.Fatalf("keyring: %v", tokens.tokens)
	}
	cy, err := profiles.add("https://mail.example.com", "cy", "token-cy", "", "", bo.Profile.ID)
	if err != nil {
		t.Fatal(err)
	}
	if cy.Profile.ID == bo.Profile.ID || len(cy.Replaced) != 0 || len(profiles.list()) != 3 {
		t.Fatalf("cy: %+v, %d profiles", cy, len(profiles.list()))
	}
	// Another user as the server names them, and into's name stays its own.
	other, err := profiles.add("https://mail.example.com", "Bo", "token-bo2", "Bo's", "", bo.Profile.ID)
	if err != nil || other.Profile.ID == bo.Profile.ID || other.Profile.Name != "" {
		t.Fatalf("other: %+v %v", other.Profile, err)
	}
	again, err := profiles.add("https://mail.example.com", "bo", "token-bo3", "Bo's", "", bo.Profile.ID)
	if err != nil || again.Profile.ID != bo.Profile.ID || again.Profile.Name != "Bo's" {
		t.Fatalf("again: %+v %v", again.Profile, err)
	}
}

// A token the keyring wouldn't keep keeps no profile either.
func TestNoProfileWithoutItsToken(t *testing.T) {
	profiles, tokens, path := newTestServerProfiles(t)
	tokens.failSet = true
	if _, err := profiles.add("https://mail.example.com", "ada", "token-1", "", "", ""); err == nil {
		t.Fatal("kept without its token")
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("servers.json written: %v", err)
	}
}

// The server refusing the token signs the profile out: it stays listed, to
// sign in to again, and the app opens on this computer's mail. A token since
// replaced by a new sign-in isn't the one refused.
func TestARefusedTokenSignsTheProfileOut(t *testing.T) {
	profiles, _, _ := newTestServerProfiles(t)
	added, _ := profiles.add("https://mail.example.com", "ada", "token-1", "", "", "")
	id := added.Profile.ID
	_ = profiles.setActive(id)
	if profiles.signedOut(id, "token-old") {
		t.Fatal("signed out by a token it no longer holds")
	}
	if !profiles.signedOut(id, "token-1") {
		t.Fatal("not signed out")
	}
	list := profiles.list()
	if len(list) != 1 || !list[0].SignedOut {
		t.Fatalf("list: %+v", list)
	}
	if active, _ := profiles.active(); active != nil {
		t.Fatalf("opens on a signed-out profile: %+v", active)
	}
}

func TestRemovingAProfileGivesUpItsToken(t *testing.T) {
	profiles, tokens, _ := newTestServerProfiles(t)
	added, _ := profiles.add("https://mail.example.com", "ada", "token-1", "", "", "")
	id := added.Profile.ID
	_ = profiles.setActive(id)
	if err := profiles.rename(id, "  Work  "); err != nil || profiles.list()[0].Name != "Work" {
		t.Fatalf("rename: %v %+v", err, profiles.list())
	}
	removed, token, err := profiles.remove(id)
	if err != nil || removed.ID != id || token != "token-1" {
		t.Fatalf("remove: %+v %q %v", removed, token, err)
	}
	if len(profiles.list()) != 0 || len(tokens.tokens) != 0 {
		t.Fatalf("left: %+v %v", profiles.list(), tokens.tokens)
	}
	if active, _ := profiles.active(); active != nil {
		t.Fatalf("active: %+v", active)
	}
	if _, _, err := profiles.remove(id); err == nil {
		t.Fatal("removed twice")
	}
}

func TestNormalizeServerURL(t *testing.T) {
	good := map[string]string{
		"mail.example.com":                "https://mail.example.com",
		" https://mail.example.com/ ":     "https://mail.example.com",
		"https://example.com/meron//":     "https://example.com/meron",
		"http://127.0.0.1:8090":           "http://127.0.0.1:8090",
		"studio.example.ts.net:8443/mail": "https://studio.example.ts.net:8443/mail",
		"https://example.com/my%20mail":   "https://example.com/my%20mail",
		"https://Mail.Example.COM/Team":   "https://mail.example.com/Team",
		"https://mail.example.com#":       "https://mail.example.com",
	}
	for in, want := range good {
		if got, err := normalizeServerURL(in); err != nil || got != want {
			t.Errorf("%q: %q %v, want %q", in, got, err, want)
		}
	}
	for _, bad := range []string{"", "  ", "ftp://mail.example.com", "https://", "https://ada:pw@mail.example.com",
		"https://mail.example.com/?x=1", "https://mail.example.com/#top", "javascript:alert(1)",
		"https://example.com/team%2Fmail", "https://example.com/100%25", "https://mail.example.com?", "https://ada:pw@[::1", "http://ada:pw@exa mple.com"} {
		got, err := normalizeServerURL(bad)
		if err == nil {
			t.Errorf("%q: accepted as %q", bad, got)
		} else if strings.Contains(err.Error(), "pw") {
			t.Errorf("%q: the password in the error: %v", bad, err)
		}
	}
}

// The tokens are the bridge's to read: the page asking for one is refused.
func TestThePageCantReachServerTokens(t *testing.T) {
	app := &App{}
	for _, cmd := range []string{"server.tokenGet", "server.tokenSet", "server.tokenDelete"} {
		if _, err := app.Invoke(cmd, map[string]any{"profile": "server-0123456789abcdef"}); err == nil {
			t.Fatalf("%s answered the page", cmd)
		}
	}
}

// Signing a profile in to another server hands back the old token with the
// old server's address, to sign out there, not at the new one.
func TestAReplacedTokenGoesBackToItsOwnServer(t *testing.T) {
	profiles, _, _ := newTestServerProfiles(t)
	old, _ := profiles.add("https://old.example.com", "ada", "token-old", "", "", "")
	moved, err := profiles.add("https://new.example.com", "ada", "token-new", "", "", old.Profile.ID)
	if err != nil {
		t.Fatal(err)
	}
	if moved.Profile.URL != "https://new.example.com" || len(moved.Replaced) != 1 ||
		moved.Replaced[0].Token != "token-old" || moved.Replaced[0].Profile.URL != "https://old.example.com" {
		t.Fatalf("moved %+v, replaced %+v", moved.Profile, moved.Replaced)
	}
}

// Until the file names a new sign-in's token, the profile keeps the one it
// had: the app stopped between the two never pairs the old server with the
// new server's token.
func TestASignInTheFileDidntKeepLeavesTheOldToken(t *testing.T) {
	profiles, tokens, path := newTestServerProfiles(t)
	old, _ := profiles.add("https://old.example.com", "ada", "token-old", "", "", "")
	_ = profiles.setActive(old.Profile.ID)
	// The folder read-only: the file can't be replaced.
	if runtime.GOOS == "windows" {
		t.Skip("no read-only folders")
	}
	readOnly(t, filepath.Dir(path))
	if _, err := profiles.add("https://new.example.com", "ada", "token-new", "", "", old.Profile.ID); err == nil {
		t.Skip("the folder took the file anyway (running as root?)")
	}
	active, token := profiles.active()
	if active == nil || active.URL != "https://old.example.com" || token != "token-old" {
		t.Fatalf("active %+v with %q", active, token)
	}
	if len(tokens.tokens) != 1 {
		t.Fatalf("the new token left behind: %v", tokens.tokens)
	}
}

// A keyring that can't read the token removes nothing, so removing can be
// tried again and the server told; one that can't delete it still removes
// the profile, and hands the token back to sign out with.
func TestAProfileStaysWhileItsTokenCantBeRead(t *testing.T) {
	profiles, tokens, _ := newTestServerProfiles(t)
	added, _ := profiles.add("https://mail.example.com", "ada", "token-1", "", "", "")
	id := added.Profile.ID
	tokens.failGet = true
	if _, _, err := profiles.remove(id); err == nil {
		t.Fatal("removed")
	}
	tokens.failGet = false
	if len(profiles.list()) != 1 {
		t.Fatalf("list: %+v", profiles.list())
	}
	tokens.failDelete = true
	if _, token, err := profiles.remove(id); err != nil || token != "token-1" || len(profiles.list()) != 0 {
		t.Fatalf("remove: %q %v %+v", token, err, profiles.list())
	}
}

// A file that can't be saved removes nothing: the profile keeps its token.
func TestAProfileThatCantBeRemovedKeepsItsToken(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("no read-only folders")
	}
	profiles, tokens, path := newTestServerProfiles(t)
	added, _ := profiles.add("https://mail.example.com", "ada", "token-1", "", "", "")
	readOnly(t, filepath.Dir(path))
	if _, _, err := profiles.remove(added.Profile.ID); err == nil {
		t.Skip("the folder took the file anyway (running as root?)")
	}
	if tokens.tokens[added.Profile.TokenKey] != "token-1" {
		t.Fatalf("keyring: %v", tokens.tokens)
	}
}

// A token the keyring can't read now isn't replaced: it would be lost with
// its entry, and with it the way to sign out on its server.
func TestASignInWaitsForTheTokenItReplaces(t *testing.T) {
	profiles, tokens, _ := newTestServerProfiles(t)
	first, _ := profiles.add("https://mail.example.com", "ada", "token-1", "", "", "")
	tokens.failGet = true
	if _, err := profiles.add("https://mail.example.com", "ada", "token-2", "", "", ""); err == nil {
		t.Fatal("replaced a token it couldn't read")
	}
	tokens.failGet = false
	if len(tokens.tokens) != 1 || tokens.tokens[first.Profile.TokenKey] != "token-1" {
		t.Fatalf("keyring: %v", tokens.tokens)
	}
}

// Profiles that can't be read now aren't written over; a file that isn't
// JSON is set aside, and the profiles start over.
func TestUnreadableProfilesArentWrittenOver(t *testing.T) {
	profiles, _, path := newTestServerProfiles(t)
	if _, err := profiles.add("https://mail.example.com", "ada", "token-1", "", "", ""); err != nil {
		t.Fatal(err)
	}
	before, _ := os.ReadFile(path)
	if runtime.GOOS != "windows" {
		if err := os.Chmod(path, 0); err != nil {
			t.Fatal(err)
		}
		if _, err := os.ReadFile(path); err == nil {
			t.Skip("the file reads anyway (running as root?)")
		}
		if _, err := profiles.add("https://other.example.com", "bo", "token-2", "", "", ""); err == nil {
			t.Fatal("added over profiles it couldn't read")
		}
		if err := profiles.setActive(localProfileID); err == nil {
			t.Fatal("chose over profiles it couldn't read")
		}
		_ = os.Chmod(path, 0o600)
		if after, _ := os.ReadFile(path); string(after) != string(before) {
			t.Fatalf("written over:\n%s", after)
		}
	}
	if err := os.WriteFile(path, []byte("{not json"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := profiles.add("https://other.example.com", "bo", "token-2", "", "", ""); err != nil {
		t.Fatal(err)
	}
	if bad, err := os.ReadFile(path + ".bad"); err != nil || string(bad) != "{not json" {
		t.Fatalf("set aside: %q %v", bad, err)
	}
	if list := profiles.list(); len(list) != 1 || list[0].SignedInAs != "bo" {
		t.Fatalf("list: %+v", list)
	}
}

func readOnly(t *testing.T, dir string) {
	t.Helper()
	if err := os.Chmod(dir, 0o500); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Chmod(dir, 0o700) })
}
