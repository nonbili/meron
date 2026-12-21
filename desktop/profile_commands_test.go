package meron

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// waitFor waits for cond, a while.
func waitFor(t *testing.T, what string, cond func() bool) {
	t.Helper()
	for range 200 {
		if cond() {
			return
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatalf("no %s", what)
}

func newProfilesApp(t *testing.T) *App {
	t.Helper()
	desktopProfilesOnly(t)
	isolatedMedia(t)
	takePageNotice()
	t.Cleanup(func() {
		if s := currentServerSession(); s != nil {
			s.close()
			activeServerSession.CompareAndSwap(s, nil)
		}
		takePageNotice()
	})
	// Where the app keeps them, as the page's storage looks there.
	return &App{servers: newServerProfiles(filepath.Join(appConfigDir(), serverProfilesFileName), newMemServerTokens())}
}

// A server is looked at, signed in to, switched to (opening as the main
// page does), renamed, and removed, as the Settings page does it.
func TestAServerProfileFromSettings(t *testing.T) {
	f := newFakeMeronServer(t)
	app := newProfilesApp(t)

	info, err := app.Invoke("profile.serverInfo", map[string]any{"url": f.URL + "/"})
	if err != nil {
		t.Fatal(err)
	}
	if m := info.(map[string]any); m["url"] != f.URL || m["name"] != "Studio mail" || m["sign_in"] != "local" {
		t.Fatalf("info: %v", m)
	}
	if _, err := app.Invoke("profile.addServer", map[string]any{"url": f.URL, "user": "ada", "password": "wrong"}); err == nil {
		t.Fatal("signed in with a wrong password")
	}
	added, err := app.Invoke("profile.addServer", map[string]any{"url": f.URL, "user": "ada", "password": "correct horse"})
	if err != nil {
		t.Fatal(err)
	}
	id := added.(map[string]any)["id"].(string)
	list, _ := app.Invoke("profile.list", nil)
	m := list.(map[string]any)
	profiles := m["profiles"].([]profileListEntry)
	if m["active"] != localProfileID || len(profiles) != 1 || profiles[0].ID != id || profiles[0].Label != "Studio mail" || profiles[0].SignedOut {
		t.Fatalf("list: %v", m)
	}

	// With a thread window open, the user is asked first.
	app.threadWindows = map[string]*threadWindow{"w": {}}
	if asked, err := app.Invoke("profile.switch", map[string]any{"id": id}); err != nil || asked.(map[string]any)["windows_open"] != true {
		t.Fatalf("not asked: %v %v", asked, err)
	}
	if openProfileID() != localProfileID {
		t.Fatal("switched without asking")
	}
	app.threadWindows = nil

	// Switching: nothing answers until the main page opens on it.
	if _, err := app.Invoke("profile.switch", map[string]any{"id": id}); err != nil {
		t.Fatal(err)
	}
	if _, err := app.Invoke("mail.threadList", nil); err != errProfileClosed {
		t.Fatalf("the page before reached mail: %v", err)
	}
	if openProfileID() != id {
		t.Fatalf("the page would open on %s", openProfileID())
	}
	if opened := openPage(t, "main=1&profile="+id); opened["id"] != id {
		t.Fatalf("opened: %v", opened)
	}
	if _, err := app.Invoke("mail.threadList", nil); err != nil {
		t.Fatal(err)
	}

	if _, err := app.Invoke("profile.rename", map[string]any{"id": id, "name": "Work"}); err != nil {
		t.Fatal(err)
	}
	if list, _ := app.Invoke("profile.list", nil); list.(map[string]any)["profiles"].([]profileListEntry)[0].Label != "Work" {
		t.Fatalf("renamed: %v", list)
	}

	// What it kept: a storage, and fetched files, of this sign-in and of
	// one the server signed out before.
	if rec := storageRequest(t, "PUT", id, `{"items":{"a":"b"}}`, true); rec.Code != 204 {
		t.Fatalf("keep: %d", rec.Code)
	}
	storage, _ := profileStorageFile(id)
	if _, err := os.Stat(storage); err != nil {
		t.Fatalf("not kept: %v", err)
	}
	s := currentServerSession()
	local, err := s.fetchMedia(s.ctx, "media-cache/a.pdf")
	if err != nil {
		t.Fatal(err)
	}
	fetched, _ := mediaFilePath(local)
	earlier, _ := mediaFilePath(serverMediaFolder + id + "-00000000/media-cache/b.pdf")
	if err := os.MkdirAll(filepath.Dir(earlier), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(earlier, []byte("b"), 0o600); err != nil {
		t.Fatal(err)
	}

	// Removing the open one with a window open: asked first.
	app.threadWindows = map[string]*threadWindow{"w": {}}
	if asked, err := app.Invoke("profile.remove", map[string]any{"id": id}); err != nil || asked.(map[string]any)["windows_open"] != true {
		t.Fatalf("not asked: %v %v", asked, err)
	}
	if len(app.servers.list()) != 1 {
		t.Fatal("removed without asking")
	}
	app.threadWindows = nil

	// Removing the open one: signed out there, forgotten here, and this
	// computer's mail opens.
	if _, err := app.Invoke("profile.remove", map[string]any{"id": id}); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "sign-out on the server", func() bool {
		f.mu.Lock()
		defer f.mu.Unlock()
		return len(f.signOuts) == 1 && f.signOuts[0] == f.token
	})
	// The page swapping it out, on its way to this computer's mail, keeps
	// nothing of it.
	if rec := storageRequest(t, "PUT", id, `{"items":{"a":"b"}}`, true); rec.Code != 204 {
		t.Fatalf("swap: %d", rec.Code)
	}
	for _, path := range []string{storage, fetched, earlier} {
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Fatalf("%s kept: %v", path, err)
		}
	}
	if openProfileID() != localProfileID {
		t.Fatalf("the page would open on %s", openProfileID())
	}
	openPage(t, "main=1&profile=local")
	if currentServerSession() != nil {
		t.Fatal("still on the server")
	}
	if list, _ := app.Invoke("profile.list", nil); len(list.(map[string]any)["profiles"].([]profileListEntry)) != 0 {
		t.Fatalf("kept: %v", list)
	}
}

// Signing in again to the open profile opens it on the new sign-in, and
// the old token is given up only after.
func TestSigningInAgainToTheOpenProfile(t *testing.T) {
	f := newFakeMeronServer(t)
	app := newProfilesApp(t)
	added, err := app.Invoke("profile.addServer", map[string]any{"url": f.URL, "user": "ada", "password": "correct horse"})
	if err != nil {
		t.Fatal(err)
	}
	id := added.(map[string]any)["id"].(string)
	if _, err := app.Invoke("profile.switch", map[string]any{"id": id}); err != nil {
		t.Fatal(err)
	}
	openPage(t, "main=1&profile="+id)
	before := currentServerSession()
	if before == nil || before.ended.Load() {
		t.Fatal("not open")
	}
	// With a window open, the user is asked first, before signing in: by
	// the profile, and by the server and user too.
	app.threadWindows = map[string]*threadWindow{"w": {}}
	for _, payload := range []map[string]any{
		{"url": f.URL, "user": "ada", "password": "correct horse", "into": id},
		{"url": f.URL, "user": "Ada", "password": "correct horse"},
	} {
		if asked, err := app.Invoke("profile.addServer", payload); err != nil || asked.(map[string]any)["windows_open"] != true {
			t.Fatalf("not asked: %v %v", asked, err)
		}
	}
	if before.ended.Load() {
		t.Fatal("signed in again without asking")
	}
	// (The window, a stand-in, isn't there to close.)
	app.threadWindows = nil
	if _, err := app.Invoke("profile.addServer", map[string]any{"url": f.URL, "user": "ada", "password": "correct horse", "into": id, "force": true}); err != nil {
		t.Fatal(err)
	}
	if !before.ended.Load() {
		t.Fatal("the old sign-in is open still")
	}
	waitFor(t, "the old token given up", func() bool {
		f.mu.Lock()
		defer f.mu.Unlock()
		return len(f.signOuts) == 1
	})
	openPage(t, "main=1&profile="+id)
	after := currentServerSession()
	if after == nil || after == before || after.ended.Load() || after.profile.TokenKey == before.profile.TokenKey {
		t.Fatalf("not open on the new sign-in: %+v", after)
	}
	if notice := takePageNotice(); notice != nil {
		t.Fatalf("told of a sign-out: %+v", notice)
	}
}

// Over plain HTTP off this computer, the password crosses the network
// readable: only signed in with when the user said so.
func TestPlainHTTPOffThisComputerIsSaidSo(t *testing.T) {
	for address, readable := range map[string]bool{
		"http://mail.example.com": true, "http://192.168.1.20:8090": true,
		"http://127.0.0.1:8090": false, "http://localhost:8090": false, "http://[::1]:8090": false,
		"https://mail.example.com": false,
	} {
		if readableOnTheWay(address) != readable {
			t.Errorf("%s: %v", address, !readable)
		}
	}
	app := newProfilesApp(t)
	_, err := app.Invoke("profile.addServer", map[string]any{"url": "http://mail.example.invalid", "user": "ada", "password": "correct horse"})
	if err == nil || !strings.Contains(err.Error(), "readable") {
		t.Fatalf("signed in: %v", err)
	}
}

func TestDeviceName(t *testing.T) {
	if name := deviceName(); !strings.HasPrefix(name, "Meron") {
		t.Fatalf("device: %q", name)
	}
}

// Signed in to again, a profile opens if it is the open one, or takes the
// place of the open one.
func TestReplacesProfile(t *testing.T) {
	added := addedServer{Profile: serverProfile{ID: "server-a"}, Displaced: []string{"server-b"}}
	for id, want := range map[string]bool{"server-a": true, "server-b": true, "server-c": false, localProfileID: false} {
		if replacesProfile(added, id) != want {
			t.Errorf("%s: %v", id, !want)
		}
	}
}

// A profile edited to the server and user another already is is refused:
// the other would go, its drafts with it, unasked. Both stay as they were,
// and the token just made is given up.
func TestAProfileEditedOntoAnothersIsRefused(t *testing.T) {
	first, second := newFakeMeronServer(t), newFakeMeronServer(t)
	app := newProfilesApp(t)
	signIn := func(url, into string) (string, error) {
		t.Helper()
		added, err := app.Invoke("profile.addServer", map[string]any{"url": url, "user": "ada", "password": "correct horse", "into": into})
		if err != nil {
			return "", err
		}
		return added.(map[string]any)["id"].(string), nil
	}
	other, _ := signIn(first.URL, "")
	edited, _ := signIn(second.URL, "")
	path, _ := profileStorageFile(other)
	if err := writeFileAtomic(path, []byte(`{"items":{"draft":"x"}}`), 0o600, 0o700); err != nil {
		t.Fatal(err)
	}
	if _, err := signIn(first.URL, edited); !errors.Is(err, errProfileTaken) {
		t.Fatalf("moved: %v", err)
	}
	list := app.servers.list()
	if len(list) != 2 || list[0].ID != other || list[1].ID != edited || list[1].URL != second.URL {
		t.Fatalf("profiles: %+v", list)
	}
	if _, err := os.Stat(path); err != nil {
		t.Fatalf("its drafts went: %v", err)
	}
	waitFor(t, "the new token given up", func() bool {
		first.mu.Lock()
		defer first.mu.Unlock()
		return len(first.signOuts) == 1
	})
}
