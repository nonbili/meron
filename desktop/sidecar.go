package meron

import (
	"bufio"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"

	wailsRuntime "meron/internal/desktopruntime"
)

type Sidecar struct {
	path    string
	cmd     *exec.Cmd
	stdin   io.WriteCloser
	started bool
	mu      sync.Mutex
	nextID  uint64
	pending map[uint64]chan sidecarResponse
	cancel  context.CancelFunc
	stderr  io.Writer
	onEvent func(name string, detail any)
	// onExit is told when the core exits though nobody closed it.
	onExit func()

	// gen identifies the running process so a process that Restart replaced
	// cannot touch the state of its successor. exited closes once the
	// current process has been reaped.
	gen    uint64
	exited chan struct{}

	// coreUp closes once the core can answer requests (see awaitCore), and
	// releaseCore is what closes it. Both are nil for a sidecar never Started.
	coreUp      chan struct{}
	releaseCore func()
	// migrating is true while the core reports upgrading its store.
	migrating bool
	// awaitingKeychain is true while the core waits on the keychain for its
	// store key, which may mean an unlock prompt is up.
	awaitingKeychain bool
	// newerSchema is the store a newer Meron last used, while the core waits
	// for the user to choose whether to open it (`core.newerSchema`); nil
	// otherwise.
	newerSchema map[string]any
	// inUse names the other Meron app that has the store open while the core
	// waits for it to close (`core.inUse`); nil otherwise.
	inUse map[string]any
	// holdsStore is true while this app's core has the store open, so the
	// decrypted attachments in the secure media dir are this app's own.
	holdsStore bool
}

type sidecarResponse struct {
	Result any
	Error  any
}

func NewSidecar(path string, stderr io.Writer) *Sidecar {
	if stderr == nil {
		stderr = os.Stderr
	}
	return &Sidecar{path: path, stderr: stderr, pending: map[uint64]chan sidecarResponse{}}
}

func (s *Sidecar) Started() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.started
}

func (s *Sidecar) Start(ctx context.Context) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.started {
		return nil
	}
	runCtx, cancel := context.WithCancel(context.Background())
	cmd := exec.CommandContext(runCtx, s.path)
	cmd.Env = sidecarEnv()
	hideSidecarConsole(cmd)
	cmd.Stderr = s.stderr
	stdin, err := cmd.StdinPipe()
	if err != nil {
		cancel()
		return err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		cancel()
		return err
	}
	if err := cmd.Start(); err != nil {
		cancel()
		return err
	}
	s.cmd = cmd
	s.stdin = stdin
	s.cancel = cancel
	s.started = true
	s.gen++
	gen := s.gen
	exited := make(chan struct{})
	s.exited = exited
	coreUp := make(chan struct{})
	s.coreUp = coreUp
	s.releaseCore = sync.OnceFunc(func() { close(coreUp) })
	go s.readLoop(ctx, stdout, gen)
	go func() {
		defer close(exited)
		_ = cmd.Wait()
		s.mu.Lock()
		if s.gen != gen {
			s.mu.Unlock()
			return
		}
		// Close clears started before it kills the core.
		died := s.started
		s.started = false
		for id, ch := range s.pending {
			delete(s.pending, id)
			ch <- sidecarResponse{Error: "sidecar exited"}
		}
		s.mu.Unlock()
		s.finishStarting(ctx, gen)
		if died && s.onExit != nil {
			s.onExit()
		}
	}()
	return nil
}

// Restart replaces the core process in place, so callers holding this
// Sidecar keep using it. Requests in flight fail with "sidecar exited".
func (s *Sidecar) Restart(ctx context.Context) error {
	s.Close()
	s.mu.Lock()
	exited := s.exited
	s.mu.Unlock()
	if exited != nil {
		select {
		case <-exited:
		case <-time.After(10 * time.Second):
			return errors.New("sidecar did not exit")
		}
	}
	return s.Start(ctx)
}

// Migrating reports whether the core is upgrading its store right now.
func (s *Sidecar) Migrating() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.migrating
}

// awaitingKeychainUnlock reports whether the core is waiting on the keychain
// for its store key. The core bounds that wait itself.
func (s *Sidecar) awaitingKeychainUnlock() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.awaitingKeychain
}

// NewerSchema reports the store a newer Meron last used while the core waits
// for the user's choice about it, or nil.
func (s *Sidecar) NewerSchema() map[string]any {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.newerSchema
}

// HoldsStore reports whether this app's core has the store open. Until it
// has, the secure media dir may belong to another Meron app.
func (s *Sidecar) HoldsStore() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.holdsStore
}

// InUse reports the other Meron app the core waits for while that app has
// the store open, or nil.
func (s *Sidecar) InUse() map[string]any {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.inUse
}

// finishStarting lets waiting calls through: the core is ready, has reported it
// cannot start (and now answers every call with the reason), or has exited.
func (s *Sidecar) finishStarting(ctx context.Context, gen uint64) {
	s.mu.Lock()
	if s.gen != gen {
		s.mu.Unlock()
		return
	}
	release := s.releaseCore
	s.mu.Unlock()
	if release != nil {
		release()
	}
	// After the release, so awaitCore can trust a cleared flag to mean coreUp is
	// closed.
	s.mu.Lock()
	wasMigrating := s.migrating
	s.migrating = false
	s.awaitingKeychain = false
	s.newerSchema = nil
	s.inUse = nil
	s.mu.Unlock()
	if wasMigrating && ctx != nil {
		wailsRuntime.EventsEmit(ctx, "core.migrationDone")
	}
}

// awaitCore holds a call until the core reads its stdin, so that a request's
// timeout measures the request and not the startup in front of it. A store
// upgrade is waited out however long it takes, because the UI says what is
// happening; so is a store key read waiting on the keychain, which may be
// showing an unlock prompt and which the core bounds itself, and the user's
// choice about a store a newer Meron last used, which is what that choice
// itself (`store.openNewer`) goes through to, and another Meron app closing
// that has the store open, which asking it to quit (`store.askOtherToQuit`)
// goes through to. Any other stall still fails after the call's own timeout,
// with the same error a late response would give.
func (s *Sidecar) awaitCore(method string, timeout time.Duration) error {
	if method == "store.openNewer" || method == "store.askOtherToQuit" {
		return nil
	}
	s.mu.Lock()
	coreUp := s.coreUp
	s.mu.Unlock()
	if coreUp == nil {
		return nil
	}
	start := time.Now()
	ticker := time.NewTicker(timeout)
	defer ticker.Stop()
	for {
		select {
		case <-coreUp:
			return nil
		case <-ticker.C:
			if s.Migrating() || s.awaitingKeychainUnlock() || s.NewerSchema() != nil || s.InUse() != nil {
				continue
			}
			select {
			case <-coreUp:
				return nil
			default:
			}
			return fmt.Errorf("sidecar %s timeout after %s", method, time.Since(start).Round(time.Millisecond))
		}
	}
}

func sidecarEnv() []string {
	// Pass storage/media paths explicitly so the Go bridge and Rust sidecar use
	// the same dev or production profile.
	env := append(os.Environ(),
		"MERON_CORE_DB="+filepath.Join(appConfigDir(), "meron.db"),
		"MERON_MEDIA_DIR="+mediaDir(),
		"MERON_SECURE_MEDIA_DIR="+secureMediaDir(),
		// How another Meron app names this one while it has the store open.
		"MERON_APP_NAME=Meron",
	)
	// A server has no keychain to unlock, so the web version keeps secrets in
	// the core's own encrypted file inside its profile, unless told otherwise.
	if serverMode && os.Getenv("MERON_KEYRING") == "" {
		env = append(env, "MERON_KEYRING=file")
	}
	return env
}

func (s *Sidecar) Close() {
	s.mu.Lock()
	cancel := s.cancel
	cmd := s.cmd
	gen := s.gen
	s.started = false
	s.mu.Unlock()
	if cancel != nil {
		cancel()
	}
	if cmd != nil && cmd.Process != nil {
		_ = cmd.Process.Kill()
	}
	// Calls held until the core is up give up now, rather than wait for an
	// exit to be noticed, or forever for a core that was still waiting.
	s.finishStarting(nil, gen)
}

func (s *Sidecar) Call(method string, params any) (any, error) {
	timeout := sidecarCallTimeout(method)
	if err := s.awaitCore(method, timeout); err != nil {
		return nil, err
	}
	s.mu.Lock()
	if !s.started {
		s.mu.Unlock()
		return nil, errors.New("sidecar not started")
	}
	s.nextID++
	id := s.nextID
	ch := make(chan sidecarResponse, 1)
	s.pending[id] = ch
	req := map[string]any{"id": id, "method": method, "params": params}
	line, err := json.Marshal(req)
	if err != nil {
		delete(s.pending, id)
		s.mu.Unlock()
		return nil, err
	}
	line = append(line, '\n')
	start := time.Now()
	_, err = s.stdin.Write(line)
	s.mu.Unlock()
	if err != nil {
		return nil, err
	}
	var expired <-chan time.Time
	if !sidecarAwaitsAnswer(method) {
		expired = time.After(timeout)
	}
	select {
	case res := <-ch:
		if res.Error != nil {
			return nil, fmt.Errorf("sidecar %s error: %s", method, sidecarErrorMessage(res.Error))
		}
		return res.Result, nil
	case <-expired:
		s.mu.Lock()
		delete(s.pending, id)
		s.mu.Unlock()
		return nil, fmt.Errorf("sidecar %s timeout after %s", method, time.Since(start).Round(time.Millisecond))
	}
}

func (s *Sidecar) readLoop(ctx context.Context, stdout io.Reader, gen uint64) {
	// Not a Scanner: one line over its limit would end the loop, and with it
	// every later answer.
	reader := bufio.NewReaderSize(stdout, 64*1024)
	for {
		line, readErr := reader.ReadBytes('\n')
		if len(line) > 0 {
			s.handleLine(ctx, line, gen)
		}
		if readErr != nil {
			return
		}
	}
}

// handleLine takes in one line of the core's output: an event, or the answer
// to a call.
func (s *Sidecar) handleLine(ctx context.Context, line []byte, gen uint64) {
	var object map[string]any
	if err := json.Unmarshal(line, &object); err != nil {
		return
	}
	if eventName, ok := object["event"].(string); ok {
		switch eventName {
		case "core.migrating":
			s.mu.Lock()
			s.migrating = true
			s.mu.Unlock()
		case "core.keychainWait":
			s.mu.Lock()
			s.awaitingKeychain = true
			s.mu.Unlock()
		case "core.newerSchema":
			detail, _ := object["detail"].(map[string]any)
			if detail == nil {
				detail = map[string]any{}
			}
			s.mu.Lock()
			s.awaitingKeychain = false
			s.newerSchema = detail
			s.mu.Unlock()
		case "core.inUse":
			detail, _ := object["detail"].(map[string]any)
			if detail == nil {
				detail = map[string]any{}
			}
			s.mu.Lock()
			s.inUse = detail
			s.holdsStore = false
			s.mu.Unlock()
		case "ready":
			s.mu.Lock()
			s.holdsStore = true
			s.mu.Unlock()
			s.finishStarting(ctx, gen)
		case "core.fatal":
			s.finishStarting(ctx, gen)
		}
		// On a server profile the page is the server's: this computer's
		// mail isn't shown (server_session.go), but its core's own
		// state is, which keeps the profile's token.
		if ctx != nil && (currentServerSession() == nil || isCoreLifecycleEvent(eventName)) {
			wailsRuntime.EventsEmit(ctx, eventName, object["detail"])
		}
		if s.onEvent != nil {
			s.onEvent(eventName, object["detail"])
		}
		return
	}
	idFloat, ok := object["id"].(float64)
	if !ok {
		return
	}
	id := uint64(idFloat)
	s.mu.Lock()
	ch := s.pending[id]
	delete(s.pending, id)
	s.mu.Unlock()
	if ch == nil {
		return
	}
	if errValue, ok := object["error"]; ok {
		ch <- sidecarResponse{Error: errValue}
	} else {
		ch <- sidecarResponse{Result: object["result"]}
	}
}

// coreBinaryPath returns the path to the Rust core engine sidecar, resolving it
// once and caching the result. Resolution order:
//
//  1. MERON_CORE_SERVER env var (explicit override; used in dev and custom installs)
//  2. in a dev build, the freshly built debug binary in the sibling Rust project:
//     `wails dev` runs the app from build/bin/meron.app, which may still hold the
//     core a release build bundled there
//  3. a meron-core sitting beside the running executable (macOS builds, which
//     ship it inside the bundle so the bundle's signature covers it: signed,
//     notarized, and the same program to the keychain from one release to the
//     next; the App Store build has to, as a sandboxed app may not exec a binary
//     it wrote outside its own bundle)
//  4. the embedded sidecar, extracted to the cache dir (Linux and Windows releases)
//  5. the debug binary again, for a release-tagged build run from the repository
//
// Resolving relative to the working directory was the cause of the release
// binary showing the setup screen: launched outside the repo, it never found
// the sidecar, so account.list returned empty.
func coreBinaryPath() string {
	mailServerOnce.Do(func() {
		mailServerResolved = resolveMailServerPath()
	})
	return mailServerResolved
}

var (
	mailServerOnce     sync.Once
	mailServerResolved string
)

// sidecarExeSuffix is the extension an executable needs to be spawnable. On
// Windows a file without it is not executable at all: CreateProcess (and Go's
// exec, which applies PATHEXT even to an absolute path) refuses it with
// "executable file not found in %PATH%".
var sidecarExeSuffix = func() string {
	if runtime.GOOS == "windows" {
		return ".exe"
	}
	return ""
}()

// sidecarBinaryName is what the sidecar is called when it ships beside the
// executable rather than embedded.
var sidecarBinaryName = "meron-core" + sidecarExeSuffix

func resolveMailServerPath() string {
	if value := os.Getenv("MERON_CORE_SERVER"); value != "" {
		return value
	}
	if devBuild {
		if path := debugSidecarPath(); path != "" {
			return path
		}
	}
	if path := bundledSidecarPath(); path != "" {
		return path
	}
	if len(embeddedSidecar) > 0 {
		if path, err := extractEmbeddedSidecar(); err == nil {
			return path
		} else {
			fmt.Fprintf(os.Stderr, "meron: failed to extract embedded sidecar: %v\n", err)
		}
	}
	if path := debugSidecarPath(); path != "" {
		return path
	}
	return filepath.Join("..", "meron-core", "target", "debug", sidecarBinaryName)
}

// debugSidecarPath is the debug core built in the sibling Rust project, or ""
// without one. Wails runs with desktop/ as its working directory, while
// developers may invoke a locally built binary from the repository root, so
// both are tried; releases never get here unless nothing was shipped.
func debugSidecarPath() string {
	for _, path := range []string{
		filepath.Join("..", "meron-core", "target", "debug", sidecarBinaryName),
		filepath.Join("meron-core", "target", "debug", sidecarBinaryName),
	} {
		if _, err := os.Stat(path); err == nil {
			return path
		}
	}
	return ""
}

// bundledSidecarPath returns the sidecar shipped next to the running executable,
// or "" when there isn't one. macOS builds (the DMG and the App Store) put it at
// Meron.app/Contents/MacOS/meron-core and sign it as part of the bundle: a
// sandboxed app is not allowed to exec a binary it extracted to its cache dir,
// and App Review rejects executable code delivered outside the bundle anyway.
func bundledSidecarPath() string {
	exe, err := os.Executable()
	if err != nil {
		return ""
	}
	if resolved, err := filepath.EvalSymlinks(exe); err == nil {
		exe = resolved
	}
	return bundledSidecarPathIn(filepath.Dir(exe))
}

// bundledSidecarPathIn is the testable core of bundledSidecarPath: it takes the
// directory holding the running executable and returns "" when no sidecar sits
// beside it.
func bundledSidecarPathIn(dir string) string {
	path := filepath.Join(dir, sidecarBinaryName)
	info, err := os.Stat(path)
	if err != nil || info.IsDir() {
		return ""
	}
	return path
}

// extractEmbeddedSidecar writes the embedded sidecar to the cache dir under a
// content-hashed filename, so repeated launches reuse the same file and a new
// build lands in a new file without clobbering a running one. The write is
// atomic (temp file + rename) to survive concurrent or interrupted launches.
func extractEmbeddedSidecar() (string, error) {
	sum := sha256.Sum256(embeddedSidecar)
	name := "meron-core-" + hex.EncodeToString(sum[:8]) + sidecarExeSuffix
	dir := filepath.Join(appCacheDir(), "bin")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	path := filepath.Join(dir, name)
	if info, err := os.Stat(path); err == nil && info.Size() == int64(len(embeddedSidecar)) {
		return path, nil
	}
	if err := writeFileAtomic(path, embeddedSidecar, 0o755, 0o755); err != nil {
		return "", err
	}
	return path, nil
}

func sidecarErrorMessage(value any) string {
	switch typed := value.(type) {
	case map[string]any:
		if message, ok := typed["message"].(string); ok {
			return message
		}
		if data, err := json.Marshal(typed); err == nil {
			return string(data)
		}
	case string:
		return typed
	}
	return fmt.Sprint(value)
}

func sidecarCallTimeout(method string) time.Duration {
	switch method {
	case "account.connect":
		return 45 * time.Second
	// Saving an alias's own SMTP server: a keychain read and write (up to 10s
	// each on Linux) around a sign-in the core caps at 30s. The bridge must
	// outwait all of it, or the form reports a failure the core then saves.
	case "account.setAliasSmtp":
		return 75 * time.Second
	// A probe dials the server and shakes hands; the core caps that at 15s.
	case "account.probeCert":
		return 20 * time.Second
	// A full-folder STORE + EXPUNGE on a large Trash can take a while, asked
	// for by the core's name or the frontend's.
	case "messages.emptyFolder", "mail.emptyFolder", "mcp.prepareDelete", "mcp.delete", "mcp.organize":
		return 60 * time.Second
	// Autodiscover asks all its sources at once, then checks the servers
	// found (4s): the slowest is the MX lookup (5s), then Thunderbird's entry
	// for the mail provider (6s) and its check, about 15s at worst.
	case "account.autodiscover":
		return 60 * time.Second
	// Signing in and out waits for the chat service, twice at worst.
	case "chat.signIn", "chat.signOut", "chat.fetch":
		return 2 * time.Minute
	// A key lookup asks each source in turn, up to 10s each (WKD tries two hosts).
	case "pgp.lookup":
		return 60 * time.Second
	// Adding an account walks discovery: a few PROPFINDs and redirects, 30s
	// each at most in the core. A retry after a timeout updates the account
	// it added rather than adding it twice.
	case "googleTasks.add", "carddav.add", "caldav.add", "caldav.subscribe", "caldav.addGoogle", "caldav.setPassword", "caldav.createCalendar", "caldav.updateCalendar", "caldav.deleteCalendar":
		return 3 * time.Minute
	// A sync may fetch a whole calendar, and waits for one already running;
	// turning a calendar off, or removing or moving an account, first tries to send
	// what is unsent.
	case "googleTasks.sync", "googleTasks.remove", "carddav.sync", "carddav.addGoogle", "carddav.createContact", "carddav.updateContact", "carddav.deleteContact", "caldav.sync", "caldav.updateConnection", "caldav.remove", "caldav.setCalendarEnabled", "caldav.setTasksEnabled":
		return 5 * time.Minute
	// A batch is a handful of full messages, attachments included; a single
	// raw message (Save as .eml, Show original) can be as large as one.
	// A copy downloads every message in the thread in full, then APPENDs each
	// one to the target.
	// Moving into or out of local folders downloads or uploads every message
	// in full; so does a move between accounts. Archive looks up the
	// Archive folder, then moves.
	// The frontend's own commands for them (mail.*) do the same in the core.
	// A draft is uploaded with its files, which may first be downloaded from
	// the copy it replaces.
	case "eml.read", "messages.saveRaw", "messages.saveRawBatch", "messages.copy", "messages.move", "messages.archive", "mail.copy", "mail.move", "mail.archive", "mail.saveDraft":
		return 2 * time.Minute
	// Device sync can exchange and compact snapshots and segments, then apply records.
	case "sync.enable", "sync.disable", "sync.join", "sync.now", "sync.remove_device", "sync.update_webdav_password", "sync.set_webdav_proxy":
		return 2 * time.Minute
	// A snapshot or a restore copies every archived message; so does the
	// copy taken before opening a store a newer Meron last used.
	case "account.localBackup", "account.localRestore", "store.openNewer":
		return 10 * time.Minute
	// Reads the app cannot start without, served from the local store and
	// retried on timeout (invokeRetryingTimeout), so a busy core is noticed fast.
	case "account.list", "app.prefsGet", "tasks.lists", "tasks.items", "sync.status", "sync.get_choices":
		return 5 * time.Second
	// Anything else may go to a mail, calendar or feed server. The core bounds
	// its own network I/O (20s connect, 20s+ per protocol step), so the bridge
	// must not give up first on a slow link.
	default:
		return 30 * time.Second
	}
}

// sidecarAwaitsAnswer reports whether the bridge waits for the core's answer
// however long it takes, rather than giving up after sidecarCallTimeout (which
// then only bounds the wait for the core to come up). That is for sending:
// SMTP can't take a message back, so a timeout would only mean "unknown", and
// the composer would keep a message the core goes on to deliver (and file in
// Sent) as an unsent draft, inviting a duplicate resend. Some providers (GMX,
// Web.de) take tens of seconds to answer the end of DATA while they scan the
// message, and an encrypted send makes one delivery per Bcc. The core bounds
// each SMTP step itself (60s per command, 300s for DATA), and a core that
// exits fails the call, so the wait still ends.
func sidecarAwaitsAnswer(method string) bool {
	switch method {
	case "send", "mail.send", "mail.react", "invite.respond", "scheduled.create", "scheduled.cancel":
		return true
	// Only puts the message in the outbox, but giving up on that would invite
	// the same duplicate.
	case "chat.send":
		return true
	// As long as the file is large. It ends with the connection.
	case "chat.download", "chat.forward":
		return true
	}
	return false
}

// isCoreLifecycleEvent says whether a core event is of the core itself (it
// started, waits on the keychain, upgrades its store, finds it in use or
// newer, or failed) rather than of the mail.
func isCoreLifecycleEvent(name string) bool {
	return name == "ready" || strings.HasPrefix(name, "core.")
}
