package main

import (
	"os"
	"path/filepath"
	"testing"
)

// The cache is emptied as the gateway starts, and files left in profiles by
// gateways from before it go; the stores stay.
func TestPrepareCacheEmptiesIt(t *testing.T) {
	cfg := Config{Data: t.TempDir(), Cache: filepath.Join(t.TempDir(), "cache")}
	if _, err := prepareCache(cfg); err != nil {
		t.Fatal(err)
	}
	cached := filepath.Join(cacheDir(cfg.Cache, "u1"), workerFolder, "media", "a.png")
	_ = os.MkdirAll(filepath.Dir(cached), 0o700)
	_ = os.WriteFile(cached, []byte("image"), 0o600)
	profile := profileDir(cfg.Data, "u1")
	_ = os.MkdirAll(filepath.Join(profile, "media"), 0o700)
	_ = os.WriteFile(filepath.Join(profile, "media", "old.png"), []byte("image"), 0o600)
	_ = os.WriteFile(filepath.Join(profile, "meron.db"), []byte("store"), 0o600)

	if _, err := prepareCache(cfg); err != nil {
		t.Fatal(err)
	}
	for _, gone := range []string{cached, filepath.Join(profile, "media")} {
		if _, err := os.Stat(gone); !os.IsNotExist(err) {
			t.Errorf("%s survived a start", gone)
		}
	}
	if _, err := os.Stat(filepath.Join(profile, "meron.db")); err != nil {
		t.Error("the store went with the cache")
	}
}

// A cache others can open, or a link planted where it should be, is refused.
func TestPrepareCacheRefusesWhatIsntItsOwn(t *testing.T) {
	data := t.TempDir()
	open := filepath.Join(t.TempDir(), "open")
	_ = os.Mkdir(open, 0o777)
	_ = os.Chmod(open, 0o777)
	if _, err := prepareCache(Config{Data: data, Cache: open}); err == nil {
		t.Error("a cache anyone can open was taken")
	}
	elsewhere := t.TempDir()
	link := filepath.Join(t.TempDir(), "link")
	_ = os.Symlink(elsewhere, link)
	if _, err := prepareCache(Config{Data: data, Cache: link}); err == nil {
		t.Error("a link was taken as the cache")
	}
}

func TestDefaultCacheIsPerDataFolder(t *testing.T) {
	if defaultCache("/srv/a") == defaultCache("/srv/b") {
		t.Fatal("two gateways would share a cache")
	}
}

// The default cache taken by someone else gives way to a fresh folder, not to
// a refusal to start.
func TestDefaultCacheTakenGivesWay(t *testing.T) {
	taken := filepath.Join(t.TempDir(), "meron-server-abc")
	_ = os.Mkdir(taken, 0o777)
	_ = os.Chmod(taken, 0o777)
	cache, err := prepareCache(Config{Data: t.TempDir(), Cache: taken, cacheDefault: true})
	if err != nil {
		t.Fatal(err)
	}
	if cache == taken || filepath.Dir(cache) != filepath.Dir(taken) {
		t.Fatalf("cache %s", cache)
	}
	if info, err := os.Lstat(cache); err != nil || info.Mode().Perm() != 0o700 {
		t.Fatalf("fresh cache: %v %v", info, err)
	}
	// The next start, the name still taken, sweeps this run's away.
	next, err := prepareCache(Config{Data: t.TempDir(), Cache: taken, cacheDefault: true})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(cache); !os.IsNotExist(err) || next == cache {
		t.Fatalf("an earlier run's fallback cache survived: %v", err)
	}
}

// A signed-out user's cache goes at the next sweep; an active user's stays.
func TestSweepCacheDropsInactiveUsers(t *testing.T) {
	cache := t.TempDir()
	for _, user := range []string{"active", "gone"} {
		_ = os.MkdirAll(filepath.Join(cacheDir(cache, user), workerFolder, "media"), 0o700)
		_ = os.WriteFile(filepath.Join(cacheDir(cache, user), workerFolder, "media", "a.png"), []byte("x"), 0o600)
	}
	sweepCache(cache, func(user string) bool { return user == "active" })
	if _, err := os.Stat(cacheDir(cache, "gone")); !os.IsNotExist(err) {
		t.Error("a signed-out user's cache survived")
	}
	if _, err := os.Stat(filepath.Join(cacheDir(cache, "active"), workerFolder, "media", "a.png")); err != nil {
		t.Error("an active user's cache went")
	}
}
