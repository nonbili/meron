package main

import (
	"crypto/rand"
	"errors"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"
)

// cacheFiles puts n files of size bytes in user's folder, each a minute newer
// than the last, all past.
func cacheFiles(t *testing.T, cache, user, folder string, n, size int) {
	t.Helper()
	dir := filepath.Join(cacheDir(cache, user), folder)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	for i := range n {
		// Random: a file system may compress what repeats.
		data := make([]byte, size)
		_, _ = rand.Read(data)
		path := filepath.Join(dir, strconv.Itoa(i))
		if err := os.WriteFile(path, data, 0o600); err != nil {
			t.Fatal(err)
		}
		at := time.Now().Add(time.Duration(i-n) * time.Minute)
		if err := os.Chtimes(path, at, at); err != nil {
			t.Fatal(err)
		}
	}
}

func countFiles(cache, user, folder string) int {
	entries, _ := os.ReadDir(filepath.Join(cacheDir(cache, user), folder))
	return len(entries)
}

// Past the cap, room is made with the oldest files of whoever holds the most.
func TestCacheCapIsEveryones(t *testing.T) {
	const size = 64 << 10
	cache := t.TempDir()
	cacheFiles(t, cache, "much", "worker/media/a", 12, size)
	cacheFiles(t, cache, "much", "worker/secure-media/a", 6, size)
	cacheFiles(t, cache, "much", "outgoing", 2, size)
	cacheFiles(t, cache, "little", "worker/media/a", 3, size)
	none := func(user string) { t.Errorf("%s's worker stopped", user) }
	limitCache(cache, 23*size, 1<<30, none)
	if n := countFiles(cache, "much", "worker/media/a"); n != 12 {
		t.Fatalf("at the cap, %d files left", n)
	}
	limitCache(cache, 12*size, 1<<30, none)
	// To 10 of 23: 13 of much's 20.
	if n := countFiles(cache, "much", "worker/media/a") + countFiles(cache, "much", "worker/secure-media/a"); n != 5 {
		t.Errorf("much has %d files", n)
	}
	if countFiles(cache, "much", "outgoing") != 2 || countFiles(cache, "little", "worker/media/a") != 3 {
		t.Error("took an attached file, or another user's")
	}
	if _, err := os.Stat(filepath.Join(cacheDir(cache, "much"), "worker/media/a/11")); err != nil {
		t.Error("the newest went first")
	}
}

// What no mail makes a worker write has it stopped: too much, and folders in
// folders. Links lead nowhere.
func TestOverfullCachesAreEmptied(t *testing.T) {
	cache := t.TempDir()
	cacheFiles(t, cache, "deep", "worker/tmp"+strings.Repeat("/d", maxCacheDepth+1), 1, 1)
	cacheFiles(t, cache, "much", "worker/cache", 5, 1<<20)
	cacheFiles(t, cache, "much", "outgoing", 1, 1)
	cacheFiles(t, cache, "links", "worker/media", 1, 1)
	if err := os.Symlink(cacheDir(cache, "much"), filepath.Join(cacheDir(cache, "links"), "worker/media/link")); err != nil {
		t.Fatal(err)
	}
	pool := newPool(Config{Cache: cache}, nil, newHub())
	limitCache(cache, 1<<30, 1<<20, pool.overfull)
	if countFiles(cache, "deep", "worker/tmp") != 0 || countFiles(cache, "much", "worker/cache") != 0 {
		t.Error("not emptied")
	}
	if countFiles(cache, "much", "outgoing") != 1 || countFiles(cache, "links", "worker/media") != 2 {
		t.Error("emptied more")
	}
}

// Its worker running, an overfull cache is emptied as the worker ends.
func TestOverfullWorkersAreStopped(t *testing.T) {
	p := scriptPool(t, 1, "")
	call := hungCall(p, "a", "mail.search")
	waitFor(t, "the worker", func() bool { return hasWorker(p, "a") })
	user := strings.Repeat("a", 32)
	cacheFiles(t, p.cfg.Cache, user, "worker/media", 3, 1<<20)
	limitCache(p.cfg.Cache, 1<<30, 1<<19, p.overfull)
	if err := <-call; !errors.Is(err, errWorkerGone) {
		t.Fatalf("the worker's request: %v", err)
	}
	if n := countFiles(p.cfg.Cache, user, "worker/media"); n != 0 {
		t.Errorf("%d files left", n)
	}
}

// All users' attached files share a bound; whoever holds most gives way to who
// holds less, never the other way.
func TestAttachedFilesShareABound(t *testing.T) {
	old := maxAllOutgoing
	maxAllOutgoing = 1 << 20
	t.Cleanup(func() { maxAllOutgoing = old })
	cache := t.TempDir()
	cacheFiles(t, cache, "much", outgoingFolder, 10, 100<<10)
	cacheFiles(t, cache, "little", outgoingFolder, 0, 0)
	release, err := reserveOutgoing(cacheDir(cache, "little"), 200<<10)
	if err != nil {
		t.Fatal(err)
	}
	defer release()
	if n := countFiles(cache, "much", outgoingFolder); n != 8 {
		t.Errorf("much has %d files", n)
	}
	if _, err := os.Stat(filepath.Join(cacheDir(cache, "much"), outgoingFolder, "0")); err == nil {
		t.Error("the oldest stayed")
	}
	if _, err := reserveOutgoing(cacheDir(cache, "much"), 200<<10); !errors.Is(err, errAllOutgoingFull) {
		t.Errorf("much took more: %v", err)
	}
}

// Making room takes no file being written, and none at all unless there will
// be enough.
func TestAttachedFilesArentTakenForNothing(t *testing.T) {
	old := maxAllOutgoing
	maxAllOutgoing = 1000 << 10
	t.Cleanup(func() { maxAllOutgoing = old })
	cache := t.TempDir()
	cacheFiles(t, cache, "ada", outgoingFolder, 4, 100<<10)
	for _, user := range []string{"bob", "eve", "joe"} {
		cacheFiles(t, cache, user, outgoingFolder, 2, 100<<10)
	}
	if _, err := reserveOutgoing(cacheDir(cache, "grace"), 300<<10); !errors.Is(err, errAllOutgoingFull) {
		t.Fatalf("room for more than there is: %v", err)
	}
	if n := countFiles(cache, "ada", outgoingFolder); n != 4 {
		t.Errorf("%d files left, for nothing", n)
	}

	cache = t.TempDir()
	release, file, out, err := openOutgoing(cacheDir(cache, "ada"), "a.bin", 800<<10)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := out.Write(make([]byte, 400<<10)); err != nil {
		t.Fatal(err)
	}
	// Counted once, as reserved: 800 KiB and 200 fit.
	second, err := reserveOutgoing(cacheDir(cache, "bob"), 200<<10)
	if err != nil {
		t.Fatal(err)
	}
	second()
	if _, err := reserveOutgoing(cacheDir(cache, "bob"), 300<<10); !errors.Is(err, errAllOutgoingFull) {
		t.Errorf("took a file being written: %v", err)
	}
	if _, err := os.Stat(filepath.Join(cacheDir(cache, "ada"), outgoingFolder, file)); err != nil {
		t.Error(err)
	}
	_ = out.Close()
	release()
	// Written, it may go.
	release, err = reserveOutgoing(cacheDir(cache, "bob"), 300<<10)
	if err != nil {
		t.Fatal(err)
	}
	release()
	if len(outgoingQuota.writing) != 0 || len(outgoingQuota.reserved) != 0 {
		t.Error("left over", outgoingQuota.writing, outgoingQuota.reserved)
	}
}

// What a worker makes unreadable is found, and removed; so is a tree deeper
// than a process may have files open.
func TestHostileCachesAreRemoved(t *testing.T) {
	cache := t.TempDir()
	hidden := filepath.Join(cacheDir(cache, "ada"), workerFolder, "tmp", "a", "b")
	cacheFiles(t, cache, "ada", "worker/tmp/a/b", 3, 1)
	cacheFiles(t, cache, "ada", outgoingFolder, 1, 1)
	outside := filepath.Join(t.TempDir(), "kept")
	if err := os.WriteFile(outside, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Dir(outside), filepath.Join(hidden, "link")); err != nil {
		t.Fatal(err)
	}
	for _, mode := range []os.FileMode{0, 0o300, 0o400, 0o500} {
		if err := os.Chmod(hidden, mode); err != nil {
			t.Fatal(err)
		}
		if _, err := measureCache(cacheDir(cache, "ada")); os.Geteuid() != 0 && !errors.Is(err, errCacheOdd) {
			t.Errorf("mode %v: %v", mode, err)
		}
	}
	_ = os.Chmod(filepath.Dir(hidden), 0o500)
	_ = os.Chmod(filepath.Join(cacheDir(cache, "ada"), workerFolder), 0)
	_ = os.Chmod(cacheDir(cache, "ada"), 0)
	if _, err := measureCache(cacheDir(cache, "ada")); os.Geteuid() != 0 && !errors.Is(err, errCacheOdd) {
		t.Errorf("the whole cache unreadable: %v", err)
	}
	newPool(Config{Cache: cache}, nil, newHub()).overfull("ada")
	if _, err := os.Lstat(filepath.Join(cacheDir(cache, "ada"), workerFolder)); !errors.Is(err, os.ErrNotExist) {
		t.Errorf("still there: %v", err)
	}
	if _, err := os.Stat(outside); err != nil || countFiles(cache, "ada", outgoingFolder) != 1 {
		t.Error("removed more")
	}

	deep := filepath.Join(t.TempDir(), "deep")
	if err := os.Mkdir(deep, 0o700); err != nil {
		t.Fatal(err)
	}
	at, err := os.OpenRoot(deep)
	if err != nil {
		t.Fatal(err)
	}
	for range 5000 {
		if err := at.Mkdir("d", 0o700); err != nil {
			t.Fatal(err)
		}
		next, err := at.OpenRoot("d")
		_ = at.Close()
		if err != nil {
			t.Fatal(err)
		}
		at = next
	}
	_ = at.Close()
	if err := removeTree(deep); err != nil {
		t.Error(err)
	}
	if _, err := os.Lstat(deep); !errors.Is(err, os.ErrNotExist) {
		t.Errorf("still there: %v", err)
	}
}

func TestLimitsAreRead(t *testing.T) {
	read := func(settings map[string]string) (Config, error) {
		return configFromEnv(func(name string) string {
			if value, ok := settings[name]; ok {
				return value
			}
			return map[string]string{
				"MERON_SERVER_DATA": "/data", "MERON_SERVER_CORE": "/core",
				"MERON_SERVER_IMAP": "mail.example.com:993:tls", "MERON_SERVER_SMTP": "mail.example.com:465:tls",
			}[name]
		})
	}
	cfg, err := read(nil)
	if err != nil || cfg.CacheCap != defaultCacheCap || cfg.WorkerMemory != defaultWorkerMemory || cfg.RequireWorkerSandbox {
		t.Fatalf("%+v %v", cfg, err)
	}
	cfg, err = read(map[string]string{"MERON_SERVER_MEDIA_CAP": "1073741824", "MERON_SERVER_WORKER_SANDBOX": "required"})
	if err != nil || cfg.CacheCap != 3<<30 || !cfg.RequireWorkerSandbox {
		t.Fatalf("%+v %v", cfg, err)
	}
	for name, value := range map[string]string{
		"MERON_SERVER_CACHE_CAP": "1048576", "MERON_SERVER_WORKER_MEMORY": "1048576", "MERON_SERVER_WORKER_SANDBOX": "maybe",
	} {
		if _, err := read(map[string]string{name: value}); err == nil || !strings.Contains(err.Error(), name) {
			t.Errorf("%s=%s: %v", name, value, err)
		}
	}
}
