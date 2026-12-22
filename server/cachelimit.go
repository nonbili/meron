package main

import (
	"cmp"
	"errors"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"
)

// The cache is often memory, and all users': MERON_SERVER_MEDIA_CAP bounds
// each one's, MERON_SERVER_CACHE_CAP (limitCache) everyone's together. Room is
// made at the expense of whoever holds the most, so that a few users with much
// can't keep the rest from opening a message or attaching a file.
const (
	// cacheCheck is how often the cache is measured.
	cacheCheck = 10 * time.Second
	// maxCacheEntries and maxCacheDepth bound a user's files and folders: no
	// mail makes as many, and measuring them must not take the gateway's time.
	maxCacheEntries = 100_000
	maxCacheDepth   = 32
	// workerCacheCaps is how many times MERON_SERVER_MEDIA_CAP a worker may
	// write into its cache before it is stopped. It prunes mail images and
	// attachments to the cap by itself, and decrypted mail's to another; the
	// rest is room for the message at hand and temporary files.
	workerCacheCaps = 4
)

// defaultCacheCap is MERON_SERVER_CACHE_CAP's default: less than the 1 GiB of
// deploy/compose.yaml's tmpfs.
const defaultCacheCap = 768 << 20

// maxAllOutgoing bounds all users' outgoing folders together, as main sets
// it: files being attached are kept a day, unlike the rest of the cache, which
// can be fetched again. 0 bounds nothing.
var maxAllOutgoing int64

type cacheFile struct {
	path string
	size int64
	time time.Time
}

// cacheUse is what a user's cache folder holds.
type cacheUse struct {
	user  string
	total int64
	// worker is the part their worker wrote (workerFolder).
	worker int64
	// media are the files that may go, for the worker to fetch again: oldest
	// first.
	media []cacheFile
}

// errCacheOdd is a cache no worker of ours leaves: too many files or folders,
// or ones it made unreadable, which would hide what they hold.
var errCacheOdd = errors.New("not as a worker leaves it")

// measureCache measures dir, a user's cache folder, following no link out of
// it. Files that go meanwhile count nothing.
func measureCache(dir string) (use cacheUse, err error) {
	use.user = filepath.Base(dir)
	err = inCache(dir, func(root *os.Root) error {
		entries := 0
		return measureFolder(root, ".", 0, &entries, &use)
	})
	if errors.Is(err, fs.ErrPermission) {
		err = errCacheOdd
	}
	slices.SortFunc(use.media, func(a, b cacheFile) int { return a.time.Compare(b.time) })
	return use, err
}

func measureFolder(root *os.Root, folder string, depth int, entries *int, use *cacheUse) error {
	if depth > maxCacheDepth {
		return errCacheOdd
	}
	// "/." opens a folder only: not a FIFO, which would wait.
	dir, err := root.Open(folder + "/.")
	if errors.Is(err, fs.ErrPermission) {
		return errCacheOdd
	}
	if err != nil {
		return nil
	}
	defer func() { _ = dir.Close() }()
	for {
		names, err := dir.Readdirnames(1000)
		for _, name := range names {
			if *entries++; *entries > maxCacheEntries {
				return errCacheOdd
			}
			path := filepath.Join(folder, name)
			info, err := root.Lstat(path)
			if errors.Is(err, fs.ErrPermission) {
				return errCacheOdd
			}
			if err != nil {
				continue
			}
			if info.IsDir() {
				// Without all three, no file could be removed from it.
				if info.Mode().Perm()&0o700 != 0o700 {
					return errCacheOdd
				}
				if err := measureFolder(root, path, depth+1, entries, use); err != nil {
					return err
				}
				continue
			}
			size := diskSize(info)
			use.total += size
			theirs, isWorkers := strings.CutPrefix(path, workerFolder+"/")
			if !isWorkers {
				continue
			}
			use.worker += size
			if (strings.HasPrefix(theirs, "media/") || strings.HasPrefix(theirs, "secure-media/")) && info.Mode().IsRegular() {
				use.media = append(use.media, cacheFile{path, size, info.ModTime()})
			}
		}
		if err != nil {
			return nil
		}
	}
}

// diskSize is the room a file takes, not the size it says it has.
func diskSize(info fs.FileInfo) int64 {
	if stat, ok := info.Sys().(*syscall.Stat_t); ok {
		return int64(stat.Blocks) * 512
	}
	return info.Size()
}

// limitCache keeps the cache under cap: past it, mail images and attachments
// go, to a tenth below, the oldest of whoever holds the most first. A user
// whose worker wrote far more than mail makes one is given to overfull.
func limitCache(cache string, limit, userCap int64, overfull func(user string)) {
	entries, _ := os.ReadDir(filepath.Join(cache, "media-cache"))
	var uses []cacheUse
	var total int64
	for _, entry := range entries {
		if !entry.IsDir() {
			continue
		}
		use, err := measureCache(filepath.Join(cache, "media-cache", entry.Name()))
		if errors.Is(err, errCacheOdd) || use.worker > workerCacheCaps*userCap {
			overfull(entry.Name())
			continue
		}
		total += use.total
		uses = append(uses, use)
	}
	if total <= limit {
		return
	}
	before := total
	for total > limit-limit/10 {
		uses = slices.DeleteFunc(uses, func(use cacheUse) bool { return len(use.media) == 0 })
		if len(uses) == 0 {
			break
		}
		most := slices.MaxFunc(uses, func(a, b cacheUse) int { return cmp.Compare(a.total, b.total) })
		i := slices.IndexFunc(uses, func(use cacheUse) bool { return use.user == most.user })
		oldest := uses[i].media[0]
		uses[i].media = uses[i].media[1:]
		err := inCache(cacheDir(cache, uses[i].user), func(root *os.Root) error { return root.Remove(oldest.path) })
		if err != nil && !errors.Is(err, fs.ErrNotExist) {
			continue
		}
		uses[i].total -= oldest.size
		total -= oldest.size
	}
	log.Printf("cache: %d MiB held, over MERON_SERVER_CACHE_CAP; now %d MiB", before>>20, total>>20)
}

// emptyWorkerCache removes the folders of the user's worker's cache, or all of
// it without any named, whatever permissions it left behind. Its worker must
// have ended.
func emptyWorkerCache(cache, user string, folders ...string) {
	dir := cacheDir(cache, user)
	if len(folders) == 0 {
		folders = []string{"."}
	}
	// Neither can be a link: they are in folders the worker can't write.
	_ = os.Chmod(dir, 0o700)
	_ = os.Chmod(filepath.Join(dir, workerFolder), 0o700)
	for _, folder := range folders {
		if err := removeTree(filepath.Join(dir, workerFolder, folder)); err != nil {
			log.Printf("worker %s: emptying its cache: %v", shortUser(user), err)
		}
	}
}

// overfull stops user's worker, which wrote far more into its cache than mail
// makes one, and has what it wrote removed.
func (p *Pool) overfull(user string) {
	// Held so that no worker of theirs starts to use the folder meanwhile.
	cacheMu.Lock()
	defer cacheMu.Unlock()
	log.Printf("worker %s: its cache holds far more than MERON_SERVER_MEDIA_CAP, or what can't be read; stopped and emptied", shortUser(user))
	p.mu.Lock()
	w := p.live[user]
	p.mu.Unlock()
	if w == nil {
		emptyWorkerCache(p.cfg.Cache, user)
		return
	}
	w.mu.Lock()
	defer w.mu.Unlock()
	w.wipe = true
	if w.process != nil {
		_ = w.process.Kill()
	}
}

// makeOutgoingRoom reports whether all outgoing folders together have room for
// size more bytes in the one of dir, a user's cache folder, which holds own
// already. Without, the oldest files of whoever holds the most go, while they
// hold more than this user will. Called with outgoingQuota held.
func makeOutgoingRoom(dir string, own, size int64) bool {
	if maxAllOutgoing <= 0 {
		return true
	}
	type holder struct {
		dir   string
		used  int64
		files []cacheFile
	}
	total := own + size
	var others []*holder
	entries, _ := os.ReadDir(filepath.Dir(dir))
	for _, entry := range entries {
		other := &holder{dir: filepath.Join(filepath.Dir(dir), entry.Name())}
		if other.dir == dir || !entry.IsDir() {
			continue
		}
		other.files = outgoingFiles(other.dir)
		for _, file := range other.files {
			other.used += file.size
		}
		other.used += outgoingQuota.reserved[other.dir].bytes
		total += other.used
		others = append(others, other)
	}
	// Chosen first: none goes unless there will be room.
	type victim struct{ dir, file string }
	var victims []victim
	for total > maxAllOutgoing {
		others = slices.DeleteFunc(others, func(h *holder) bool { return len(h.files) == 0 || h.used <= own+size })
		if len(others) == 0 {
			return false
		}
		most := slices.MaxFunc(others, func(a, b *holder) int { return cmp.Compare(a.used, b.used) })
		oldest := most.files[0]
		most.files = most.files[1:]
		most.used -= oldest.size
		total -= oldest.size
		victims = append(victims, victim{most.dir, oldest.path})
	}
	for _, victim := range victims {
		_ = inCacheFolder(victim.dir, outgoingFolder, func(folder *os.Root) error { return folder.Remove(victim.file) })
	}
	return true
}

// outgoingFiles are the files in the outgoing folder of the user's cache
// folder dir, oldest first, each counted as pruneOutgoing does; not those
// being written. Called with outgoingQuota held.
func outgoingFiles(dir string) (files []cacheFile) {
	_ = inCacheFolder(dir, outgoingFolder, func(folder *os.Root) error {
		self, err := folder.Open(".")
		if err != nil {
			return err
		}
		defer func() { _ = self.Close() }()
		names, err := self.Readdirnames(-1)
		for _, name := range names {
			if outgoingQuota.writing[filepath.Join(dir, outgoingFolder, name)] {
				continue
			}
			if info, err := folder.Lstat(name); err == nil {
				files = append(files, cacheFile{name, max(info.Size(), outgoingBlock), info.ModTime()})
			}
		}
		return err
	})
	slices.SortFunc(files, func(a, b cacheFile) int { return a.time.Compare(b.time) })
	return files
}
