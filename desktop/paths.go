package meron

import (
	"bytes"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"log"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"
	"time"
)

func decode(payload map[string]any, out any) error {
	data, err := json.Marshal(payload)
	if err != nil {
		return err
	}
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.UseNumber()
	return decoder.Decode(out)
}

// accountID derives the stable primary key for a mail account from its email.
// The normalized address is used verbatim: a SQLite TEXT key accepts any
// character, and keeping the address intact avoids collisions (an earlier
// scheme that mapped @ . + _ all to '-' folded a.b@x.com and a-b@x.com onto the
// same id). Mail ids always contain '@', so they never collide with the
// "rss-" namespace minted by the sidecar (see isRSSAccountID).
func accountID(email string) string {
	return strings.ToLower(strings.TrimSpace(email))
}

// tlsMode maps a port to a transport security choice. With TLS enabled, the
// standard submission/IMAPS ports (993, 465) use implicit TLS, the cleartext
// submission ports (143, 25, 587) upgrade via STARTTLS, and the local test
// ports stay plaintext. Returns (implicitTLS, starttls); at most one is true.
func tlsMode(tls bool, port uint16) (bool, bool) {
	if !tls {
		return false, false
	}
	switch port {
	case 3143, 3587:
		return false, false
	case 143, 25, 587:
		return false, true
	default:
		return true, false
	}
}

func randomBase64URL(length int) string {
	buf := make([]byte, length)
	_, _ = rand.Read(buf)
	return base64.RawURLEncoding.EncodeToString(buf)
}

// loadDotEnvLocal sets what .env.local in the working directory does and the
// environment doesn't. From the directory above, where the repository's is when
// Meron runs in desktop/ (`wails3 dev`), it takes only Telegram's API ID: that
// file could be anybody's, and other variables name programs to run.
func loadDotEnvLocal() {
	loadDotEnv(".env.local", nil)
	loadDotEnv(filepath.Join("..", ".env.local"), []string{"MERON_TELEGRAM_API_ID", "MERON_TELEGRAM_API_HASH"})
}

// loadDotEnv reads the variables a file sets, or just those in only.
func loadDotEnv(path string, only []string) {
	data, err := os.ReadFile(path)
	if err != nil {
		return
	}
	for _, rawLine := range strings.Split(string(data), "\n") {
		line := strings.TrimSpace(rawLine)
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		line = strings.TrimPrefix(line, "export ")
		key, value, ok := strings.Cut(line, "=")
		key = strings.TrimSpace(key)
		if !ok || os.Getenv(key) != "" || only != nil && !slices.Contains(only, key) {
			continue
		}
		value = strings.Trim(strings.TrimSpace(value), `"'`)
		_ = os.Setenv(key, value)
	}
}

// secureMediaPrefix marks media keys of decrypted (end-to-end encrypted)
// mail. The sidecar writes those files under secureMediaDir, never in the
// plain attachment cache (meron-core parse::SECURE_MEDIA_PREFIX).
const secureMediaPrefix = "e2ee/"

// secureMediaDir holds attachments of decrypted mail. It is private to this
// user and the same path in every run, so the core, once it has the store,
// also clears what a crash or kill left behind (meron-core
// parse::reset_secure_media). Meron empties it at start and at quit, so
// decrypted files exist only while it runs (after a crash, until the next
// start); a missing file makes the sidecar fetch and decrypt the message again.
//   - Linux desktop session: $XDG_RUNTIME_DIR (tmpfs, owner-only, per-user).
//   - Otherwise (no logind session on Linux; macOS; Windows): the per-user
//     cache dir, which no other local user can write. Not the shared temp dir:
//     a fixed name there could be read or pre-planted by another local user,
//     and a random one (as before) can't be found again after a crash.
func secureMediaDir() string {
	if runtime := os.Getenv("XDG_RUNTIME_DIR"); runtime != "" {
		return filepath.Join(runtime, appDirName(), "secure-media")
	}
	return filepath.Join(appCacheDir(), "secure-media")
}

// wipeSecureMedia removes every decrypted attachment, and the copies opened
// from them. Called after the sidecar stops. Errors are ignored (on Windows a
// file another app holds open can't go): the next start tries again.
func wipeSecureMedia() {
	_ = os.RemoveAll(secureMediaDir())
}

// outgoingMediaPrefix marks media keys of the files attached in the composer
// (composer_media.go). They are the user's own, so they live in
// userMediaDir, and go with the draft they belong to (composer_files.go).
const outgoingMediaPrefix = "outgoing/"

func outgoingMediaDir() string {
	return filepath.Join(userMediaDir(), "outgoing")
}

// mediaDir is where the mail sidecar writes attachment files and the asset
// handler serves them from at `/media/<key>`. Both sides must agree, so the
// bridge sets MERON_MEDIA_DIR on the sidecar to this exact path.
func mediaDir() string {
	return filepath.Join(appCacheDir(), "attachments")
}

// userMediaKinds are the `/media/<kind>/...` files the user picked (account
// avatars, chat wallpapers, files attached to mail being written). Unlike
// received attachments they can't be fetched again, so they live under
// userMediaDir, out of the cache that Meron's "Clear cache" or any outside
// cache cleaner may empty. URLs stay `/media/<kind>/...`.
var userMediaKinds = []string{"avatars", "wallpapers", "outgoing"}

// userMediaDir holds userMediaKinds, in the config dir next to the DB that
// points at them (mobile keeps them in <data>/media the same way).
func userMediaDir() string {
	return filepath.Join(appConfigDir(), "media")
}

// mediaRootForKey maps a `/media/<key>` key to the dir it is stored in and the
// key relative to that dir.
func mediaRootForKey(key string) (string, string) {
	if rest, ok := strings.CutPrefix(key, secureMediaPrefix); ok {
		return secureMediaDir(), rest
	}
	if isUserMediaKey(key) {
		return userMediaDir(), key
	}
	if dir, name, ok := chatFile(key); ok {
		return dir, name
	}
	return mediaDir(), key
}

// chatMediaPrefix starts the keys of files attached to chat messages
// (chats/<account>/<name>, made by the core).
const chatMediaPrefix = "chats/"

var chatFileKey = regexp.MustCompile(`^chats/([0-9a-f-]{32,36})/([0-9a-z][0-9a-z.]*)$`)

// chatFile finds a chat attachment: the folder, which is next to the account's
// database so that they go together, and the name in it. Nothing else of the
// account's can be asked for.
func chatFile(key string) (string, string, bool) {
	match := chatFileKey.FindStringSubmatch(key)
	if match == nil {
		return "", "", false
	}
	return filepath.Join(appConfigDir(), "chat", match[1], "files"), match[2], true
}

func isUserMediaKey(key string) bool {
	key = strings.TrimPrefix(filepath.ToSlash(key), "/")
	for _, kind := range userMediaKinds {
		if strings.HasPrefix(key, kind+"/") {
			return true
		}
	}
	return false
}

// migrateUserMedia moves avatars and wallpapers that older versions wrote
// under the attachment cache into userMediaDir. A file already there is kept.
func migrateUserMedia() error {
	for _, kind := range userMediaKinds {
		src := filepath.Join(mediaDir(), kind)
		if _, err := os.Lstat(src); os.IsNotExist(err) {
			continue
		}
		if err := moveTree(src, filepath.Join(userMediaDir(), kind)); err != nil {
			return err
		}
		_ = os.RemoveAll(src)
	}
	return nil
}

// moveTree moves regular files under src into the same paths under dst,
// skipping files dst already has. Symlinks and other special files are left
// behind (and removed with src by the caller).
func moveTree(src, dst string) error {
	return filepath.WalkDir(src, func(path string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(src, path)
		if err != nil {
			return err
		}
		target := filepath.Join(dst, rel)
		if d.IsDir() {
			return os.MkdirAll(target, 0o755)
		}
		if !d.Type().IsRegular() {
			return nil
		}
		if info, err := os.Lstat(target); err == nil {
			if info.Mode().IsRegular() {
				return nil
			}
			// Not a usable copy: keep the source (the caller only removes
			// it when every file moved).
			return fmt.Errorf("%s exists and is not a file", target)
		}
		if err := os.Rename(path, target); err == nil {
			return nil
		}
		// Cache and config may be on different filesystems. Write the copy
		// whole or not at all: a partial file would count as moved, and the
		// source is removed after.
		data, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		return writeFileAtomic(target, data, 0o644, 0o755)
	})
}

type desktopStorageUsage struct {
	StorageUsage
	// Local folders are the only copy of that mail and are never cleared here.
	ArchiveBytes int64 `json:"archiveBytes"`
}

// storageUsage reports disk used by the clearable attachment cache and by the
// SQLite DB. They are returned separately so the UI can offer to clear the
// cache while making clear the DB (the user's mail) is not touched here.
func (a *App) storageUsage() (*desktopStorageUsage, error) {
	return &desktopStorageUsage{
		StorageUsage: StorageUsage{
			CacheBytes: dirSize(mediaDir()),
			DbBytes:    fileSize(filepath.Join(appConfigDir(), "meron.db")),
		},
		ArchiveBytes: fileSize(filepath.Join(appConfigDir(), "archive.db")),
	}, nil
}

// storageClearCache removes refetchable attachment media while preserving open
// document sessions and the database.
func (a *App) storageClearCache() (*desktopStorageUsage, error) {
	dir := mediaDir()
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return nil, err
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil, err
	}
	for _, entry := range entries {
		// External reader media is the window's working copy, not a refetchable
		// mailbox cache. Its owner removes it when the reader closes.
		if entry.Name() == "_eml" {
			continue
		}
		// Avatars and wallpapers an older version left here and that
		// migrateUserMedia couldn't move yet: the user's only copy.
		if slices.Contains(userMediaKinds, entry.Name()) {
			continue
		}
		if err := os.RemoveAll(filepath.Join(dir, entry.Name())); err != nil {
			return nil, err
		}
	}
	return a.storageUsage()
}

// dirSize sums the sizes of all regular files under root. A missing dir is 0.
func dirSize(root string) int64 {
	var total int64
	_ = filepath.WalkDir(root, func(_ string, d os.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return nil
		}
		if info, err := d.Info(); err == nil {
			total += info.Size()
		}
		return nil
	})
	return total
}

// fileSize returns the size of a single file, or 0 if it is missing.
func fileSize(path string) int64 {
	if info, err := os.Stat(path); err == nil {
		return info.Size()
	}
	return 0
}

func appConfigDir() string {
	return filepath.Join(configHome(), appDirName())
}

func appCacheDir() string {
	return filepath.Join(cacheHome(), appDirName())
}

// The web version keeps a profile of its own, so it can run next to the
// desktop app without both syncing into, or cleaning up, the same files.
func appDirName() string {
	if serverMode {
		return "meron-web"
	}
	if isWailsDevLaunch() {
		return "meron-dev"
	}
	return "meron"
}

func appTitle() string {
	if isWailsDevLaunch() {
		return "Meron-dev"
	}
	return "Meron"
}

func appUniqueID() string {
	if serverMode {
		return "jp.nonbili.meron-web"
	}
	if isWailsDevLaunch() {
		return "jp.nonbili.meron-dev"
	}
	return "jp.nonbili.meron"
}

func isWailsDevLaunch() bool {
	return os.Getenv("FRONTEND_DEVSERVER_URL") != "" || os.Getenv("devserver") != "" || os.Getenv("frontenddevserverurl") != ""
}

func cacheHome() string {
	if dir, err := os.UserCacheDir(); err == nil {
		return dir
	}
	return "."
}

func configHome() string {
	if dir, err := os.UserConfigDir(); err == nil {
		return dir
	}
	return "."
}

// maxLogBytes caps the on-disk log. Rotation happens once, at open: if the file
// is over the cap it's renamed to meron.log.1 (replacing any prior .1) and a fresh
// file is started. A desktop app restarts often enough that open-time rotation is
// sufficient to keep the log from growing without bound.
const maxLogBytes = 5 << 20

func openAppLog() (*log.Logger, *os.File) {
	path := filepath.Join(appConfigDir(), "meron.log")
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return log.New(os.Stderr, "meron: ", log.LstdFlags|log.Lmicroseconds), nil
	}
	if info, err := os.Stat(path); err == nil && info.Size() > maxLogBytes {
		_ = os.Rename(path, path+".1")
	}
	file, err := os.OpenFile(path, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		return log.New(os.Stderr, "meron: ", log.LstdFlags|log.Lmicroseconds), nil
	}
	return log.New(logSinks{os.Stderr, file}, "meron: ", log.LstdFlags|log.Lmicroseconds), file
}

func (a *App) logWriter() io.Writer {
	if a.logFile == nil {
		return os.Stderr
	}
	return logSinks{os.Stderr, a.logFile}
}

// coreLogWriter timestamps each line the core writes to stderr, in the same
// format as the app's own log lines, so the two can be read in order.
func (a *App) coreLogWriter() io.Writer {
	return newTimestampLines(a.logWriter(), time.Now)
}

// timestampLines prefixes every complete line written through it with the
// time it completed. A partial line waits for its newline, up to
// maxPendingLine bytes, so a write split mid-line keeps a single stamp.
type timestampLines struct {
	mu      sync.Mutex
	out     io.Writer
	now     func() time.Time
	pending []byte
}

const maxPendingLine = 64 << 10

func newTimestampLines(out io.Writer, now func() time.Time) *timestampLines {
	return &timestampLines{out: out, now: now}
}

func (w *timestampLines) Write(p []byte) (int, error) {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.pending = append(w.pending, p...)
	var out []byte
	for {
		i := bytes.IndexByte(w.pending, '\n')
		if i < 0 {
			if len(w.pending) < maxPendingLine {
				break
			}
			i = len(w.pending) - 1
		}
		out = w.now().AppendFormat(out, "2006/01/02 15:04:05.000000 ")
		out = append(out, w.pending[:i+1]...)
		if w.pending[i] != '\n' {
			out = append(out, '\n')
		}
		w.pending = w.pending[i+1:]
	}
	if len(w.pending) == 0 {
		w.pending = nil
	}
	if len(out) > 0 {
		if _, err := w.out.Write(out); err != nil {
			return 0, err
		}
	}
	return len(p), nil
}

func (a *App) logf(format string, args ...any) {
	if a.logger != nil {
		a.logger.Printf(format, args...)
	}
}

func fileExists(path string) bool {
	if path == "" {
		return false
	}
	_, err := os.Stat(path)
	return err == nil
}

func jsonString(value any) string {
	out, _ := value.(string)
	return out
}

func jsonBool(value any) bool {
	out, _ := value.(bool)
	return out
}

func jsonNumber(value any) int64 {
	switch v := value.(type) {
	case float64:
		return int64(v)
	case json.Number:
		n, _ := v.Int64()
		return n
	case int64:
		return v
	default:
		return 0
	}
}
