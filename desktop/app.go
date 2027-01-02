package meron

import (
	"context"
	"errors"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	wailsRuntime "meron/internal/desktopruntime"
)

type App struct {
	// lastSystemResume is when onSystemResumed last kicked the sidecar, in
	// Unix nanoseconds; 0 before the first resume.
	lastSystemResume        atomic.Int64
	composeOpenMu           sync.Mutex
	composeMu               sync.Mutex
	composeWindow           *composeWindow
	mainComposeDrafts       map[string]bool
	threadWindows           map[string]*threadWindow
	expiredComposerSessions map[string]bool

	// openThreadForMCP stands in for showing a thread in the UI, in tests.
	openThreadForMCP func(threadID, messageID, window, subject string) error

	mcp           *mcpService
	translateMu   sync.Mutex
	translate     *translateService
	sync          *syncManager
	ctx           context.Context
	sidecar       *Sidecar
	logger        *log.Logger
	logFile       *os.File
	tray          trayRenderer
	trayInit      sync.Once
	trayStylePath string
	trayStyleMu   sync.Mutex
	trayStop      func()
	appIcon       appIconState
	// servers are the meron-servers the app signed in to (server_profiles.go).
	servers      *serverProfiles
	trayStopOnce sync.Once
	// closeToTray is pushed by the frontend. Tray style is restored from
	// native storage before publication.
	closeToTray atomic.Bool
	// ctxSet is set once Startup has set ctx, for code that can run before it
	// (an early notification click) to read ctx without a race.
	ctxSet   atomic.Bool
	quitting atomic.Bool
	closing  atomic.Bool
	// mustQuit is set once the app has to go, whatever is left unsent.
	mustQuit    atomic.Bool
	quitHold    quitHold
	coreRestart coreRestart
	// The core keeps the passwords in a file (key_file.go).
	passwordsInKeyFile atomic.Bool
	windowHidden       atomic.Bool
	windowReadyOnce    sync.Once
	startInBackground  bool

	windowMu        sync.Mutex
	window          windowState
	windowSaved     windowState
	windowSaveTimer *time.Timer
	windowStatePath string

	// Document windows have their own lifecycle and never use the main window's
	// close-to-tray or persisted geometry.
	emlStartOnce sync.Once
	emlOpenMu    sync.Mutex
	emlMu        sync.Mutex
	emlReaders   map[string]*emlReader
	emlReady     bool
	pendingEml   []string

	// "Show original" windows, by session token.
	sourceOpenMu  sync.Mutex
	sourceMu      sync.Mutex
	sourceViewers map[string]*sourceViewer

	// At most one bulk .eml export runs at a time.
	emlExportMu     sync.Mutex
	emlExportCancel context.CancelFunc

	filePickerMu sync.Mutex
	lastFileDir  string
	lastImageDir string
	lastSaveDir  string

	// The paths of the latest native file drop (Linux), see filedrop.go.
	fileDropMu   sync.Mutex
	droppedPaths []string
	droppedAt    time.Time

	oauthMu       sync.Mutex
	oauthState    string
	oauthProvider string
	oauthProfile  *ExchangedProfile
	// oauthErr is why the mailbox sign-in in flight failed, for the poll.
	oauthErr string

	mailtoMu      sync.Mutex
	pendingMailto []string

	// Notification clicks that came before the frontend listened for them,
	// such as the click that launched Meron; see openThreadFromNotification.
	notificationClickMu       sync.Mutex
	notificationClickListened bool
	pendingNotificationClicks []map[string]string

	// What to do to the chats' notifications, in order.
	chatNotificationsOnce sync.Once
	chatNotifications     chan<- func(*chatNotifications)

	updaterOnce        sync.Once
	updater            *updater
	updateChannelOnce  sync.Once
	updateChannelValue updateChannel

	coreErrorMu sync.Mutex
	coreError   string
}

// setCoreError remembers the last fatal condition the core reported, so the
// generic "engine unavailable" replies can name the actual cause.
func (a *App) setCoreError(message string) {
	a.coreErrorMu.Lock()
	a.coreError = message
	a.coreErrorMu.Unlock()
}

func (a *App) lastCoreError() string {
	a.coreErrorMu.Lock()
	defer a.coreErrorMu.Unlock()
	return a.coreError
}

// engineUnavailable is the error every handler returns when the core isn't
// usable. It carries the core's own error message when there is one: without
// it the UI can only say the engine is unavailable, which is true of a missing
// binary, a crashed process, and an unreachable keychain alike.
func (a *App) engineUnavailable() error {
	if message := a.lastCoreError(); message != "" {
		return fmt.Errorf("mail engine unavailable: %s", message)
	}
	return errors.New("mail engine unavailable")
}

func NewApp() *App {
	loadDotEnvLocal()
	logger, logFile := openAppLog()
	captureCrashes(logFile)
	app := &App{logger: logger, logFile: logFile, windowStatePath: windowStatePath()}
	app.window = loadWindowState(app.windowStatePath)
	app.windowSaved = app.window
	app.closeToTray.Store(true)
	app.trayStylePath = filepath.Join(appConfigDir(), "tray.json")
	app.tray.desired.monochrome = loadTrayStyle(app.trayStylePath)
	app.appIcon.path = filepath.Join(appConfigDir(), "appicon.json")
	app.appIcon.choice = loadAppIconChoice(app.appIcon.path)
	app.servers = newServerProfiles(filepath.Join(appConfigDir(), serverProfilesFileName), sidecarServerTokens{app: app})
	return app
}

func (a *App) Startup(ctx context.Context) {
	a.ctx = ctx
	a.ctxSet.Store(true)
	a.armStartupWindowFallback(startupWindowRevealDelay)
	a.quitOnSignal()
	a.queueStartupMailtoURLs(os.Args[1:])
	// With an icon colour of the user's own the entry is written by
	// applyAppIcon, once the icon is rendered; writing the shipped one first
	// would make the launcher flash it on every start.
	if !serverMode && wailsRuntime.Environment(ctx).BuildType != "dev" && !a.launcherIconPending() {
		installDesktopEntry("", nil)
	}
	// A staged update either landed on the last quit or was abandoned; either
	// way it is re-downloadable, so start clean.
	sweepReplacedExecutable()
	cleanupUpdateCache()
	if err := migrateUserMedia(); err != nil {
		a.logf("startup: move avatars and wallpapers out of the cache: %v", err)
	}
	if serverMode {
		webTransfers.cleanStaleTransfers()
	} else {
		a.startTray()
	}
	// Resolve any persisted macOS App Store security-scoped sync folder
	// bookmark before starting meron-core, so the sandboxed helper inherits
	// folder access at exec time.
	a.restoreSyncFolderBookmark()
	a.logf("startup: core path=%s", coreBinaryPath())
	a.sidecar = NewSidecar(coreBinaryPath(), a.coreLogWriter())
	a.sidecar.onEvent = a.handleSidecarEvent
	a.sidecar.onExit = a.coreRestart.exited(a)
	if err := a.sidecar.Start(ctx); err != nil {
		a.setCoreError(fmt.Sprintf("core failed to start: %v (path: %s)", err, coreBinaryPath()))
		a.logf("core failed to start: %v", err)
		fmt.Fprintf(os.Stderr, "meron: core failed to start: %v (path: %s)\n", err, coreBinaryPath())
	} else {
		a.logf("core started")
	}
	_ = os.RemoveAll(filepath.Join(mediaDir(), "_eml"))
	// After the core: the profile's token is in its keyring.
	a.openServerSession()
	if serverMode {
		go a.runReminders()
	} else {
		a.startDesktopIntegration(ctx)
	}
}

func (a *App) startDesktopIntegration(ctx context.Context) {
	a.startMCP()
	a.setupNotificationListener()
	go a.requestNotificationPermissionIfAccounts()
	go a.runReminders()
	a.setupResumeListener()
	a.setupFileDrop(ctx)
	a.setupAppearanceListener()
}

// resumeBurstWindow is how close together resume reports count as one.
const resumeBurstWindow = 15 * time.Second

// onSystemSuspending is called by the per-platform listeners as the host goes
// to sleep. Sockets can die in this sleep, so the resume that ends it must
// kick even if the previous one was just now.
func (a *App) onSystemSuspending() {
	a.lastSystemResume.Store(0)
}

// onSystemResumed tells the sidecar the host woke from suspend so its IDLE
// watchers drop sockets that died during sleep and reconnect immediately,
// instead of waiting out TCP keepalive / the IDLE timeout. Called from the
// per-platform resume listeners, in the order the OS reports them: the burst
// is decided here before returning, so a suspend reported after this resume
// can't be undone by it, and only the sidecar round-trip runs in the
// background, off the caller's thread (AppKit's main thread on macOS).
func (a *App) onSystemResumed() {
	// One return from sleep can report itself several times (on macOS: the
	// wake, the displays waking, then the screen unlocking; on Windows: both
	// resume broadcasts), and each resume drops and redials every account's
	// connections. Only the first of a burst does. A last resume in the future
	// means the clock moved backwards, so it doesn't hold this one back. last
	// is read before the clock so that a resume stored in between fails the
	// swap below instead of looking like a clock moved back.
	last := a.lastSystemResume.Load()
	now := time.Now().UnixNano()
	if last != 0 && now >= last && time.Duration(now-last) < resumeBurstWindow {
		return
	}
	if !a.lastSystemResume.CompareAndSwap(last, now) {
		return
	}
	a.logf("resume: system woke, kicking IDLE watchers")
	go a.kickSidecarAfterResume()
}

func (a *App) kickSidecarAfterResume() {
	if a.sidecar != nil && a.sidecar.Started() {
		if _, err := a.sidecar.Call("system.resumed", nil); err != nil {
			a.logf("resume: system.resumed failed: %v", err)
		}
	}
}

// HandleSecondInstanceLaunch brings the running window forward when Meron is
// launched again, so a window closed to the tray is found again from the app
// launcher instead of the launch appearing to do nothing.
func (a *App) HandleSecondInstanceLaunch(args []string) {
	eml := a.openEmlArguments(args)
	urls := mailtoURLs(args)
	if len(urls) == 0 && !eml && !backgroundRequested(args) {
		a.showMainWindow()
		return
	}
	for _, raw := range urls {
		a.openMailtoURL(raw)
	}
}

func (a *App) Shutdown(ctx context.Context) {
	a.logf("shutdown")
	if s := currentServerSession(); s != nil {
		s.close()
	}
	// The core first: calls still waiting for it then fail at once instead
	// of holding up whatever below waits on them (the core may never have
	// started, waiting for another Meron app or for a choice).
	a.coreRestart.stop()
	if a.sidecar != nil {
		a.sidecar.Close()
	}
	if a.mcp != nil {
		a.mcp.close()
	}
	a.closeTranslate()
	a.stopTray()
	a.releaseSyncFolderBookmark()
	// Decrypted attachments exist only while Meron runs. They are this app's
	// only if its core had the store: otherwise another Meron app shows them.
	if a.sidecar != nil && a.sidecar.HoldsStore() {
		wipeSecureMedia()
	}
	_ = os.RemoveAll(filepath.Join(mediaDir(), "_eml"))
	a.closeNotificationListener()
	a.closeResumeListener()
	a.closeAppearanceListener()
	if a.logFile != nil {
		_ = a.logFile.Close()
	}
}

// coreCommands are frontend commands the core answers itself, in the shape
// the frontend reads (meron-core/src/commands), so the bridge passes them
// through unchanged. Each gives what the frontend gets while the core is not
// running.
var coreCommands = map[string]func(a *App, payload map[string]any) (any, error){
	"account.list":    answer(map[string]any{"accounts": []Account{}}),
	"mail.folderList": answer(map[string]any{"folders": []Folder{}}),
	// No page: no folder_unread either, so the cached badge stays.
	"mail.threadList": answer(map[string]any{"threads": []ThreadCard{}}),
	"mail.search":     answer(map[string]any{"threads": []ThreadCard{}}),
	"mail.threadRead": answer(map[string]any{"messages": []Message{}}),
	// Nothing to mark is done; anything else waits for the core.
	"mail.markRead": func(a *App, payload map[string]any) (any, error) {
		if threadID, _ := payload["thread_id"].(string); threadID == "" {
			return map[string]any{"ok": true}, nil
		}
		return nil, a.engineUnavailable()
	},
	"mail.markStarred": answer(map[string]any{"ok": true}),
	"chat.accounts":    answer(map[string]any{"services": []any{}, "accounts": []any{}}),
	// The rest of chat is the core's.
	"chat.signIn":           waitsForCore,
	"chat.signOut":          waitsForCore,
	"chat.list":             waitsForCore,
	"chat.messages":         waitsForCore,
	"chat.fetch":            waitsForCore,
	"chat.search":           waitsForCore,
	"chat.download":         waitsForCore,
	"chat.edit":             waitsForCore,
	"chat.delete":           waitsForCore,
	"chat.react":            waitsForCore,
	"chat.markRead":         waitsForCore,
	"chat.resend":           waitsForCore,
	"chat.discard":          waitsForCore,
	"chat.join":             waitsForCore,
	"chat.writeTo":          waitsForCore,
	"chat.answerInvitation": waitsForCore,
	"chat.members":          waitsForCore,
	"chat.forward":          waitsForCore,
	"chat.saveDraft":        waitsForCore,
	"chat.typing":           waitsForCore,
	"chat.set":              waitsForCore,
	"chat.setAccount":       waitsForCore,
	"chat.leave":            waitsForCore,
	"chat.verify":           waitsForCore,
	// The outbox is the core's: nothing to show or change without it.
	"scheduled.list":       waitsForCore,
	"scheduled.read":       waitsForCore,
	"scheduled.reschedule": waitsForCore,
	"scheduled.sendNow":    waitsForCore,
	"scheduled.cancel":     waitsForCore,
	"scheduled.dismiss":    waitsForCore,
	// Folders are the core's: none to change without it. Nothing is marked
	// read or emptied, and nothing is starred, while it is down.
	"mail.folderCreate":    waitsForCore,
	"mail.folderDelete":    waitsForCore,
	"mail.folderRename":    waitsForCore,
	"mail.folderSetNotify": waitsForCore,
	"mail.emptyFolder":     answer(map[string]any{"ok": true}),
	"mail.markAllRead":     answer(map[string]any{"ok": true}),
	"mail.starredItems":    answer(map[string]any{"items": []any{}}),
	// No picture without the core to look one up.
	"avatar.resolve": answer(SenderImage{}),
	// Rules are the core's: none to show without it, and none to change or run.
	"mail.rules":       answer(map[string]any{"rules": []any{}}),
	"mail.ruleStatus":  answer(map[string]any{"log": []any{}, "running": map[string]any{}}),
	"mail.parseRule":   waitsForCore,
	"mail.ruleSource":  waitsForCore,
	"mail.setRules":    waitsForCore,
	"mail.ruleMatches": waitsForCore,
	"mail.runRule":     waitsForCore,
	"mail.stopRule":    waitsForCore,
	// Settings read as none and are not kept without the core.
	"app.prefsGet": answer(map[string]any{"prefs": map[string]any{}}),
	"app.prefsSet": answer(map[string]any{"ok": true}),
	// No correspondents to suggest without the core; their threads and
	// notes wait for it.
	"mail.suggestContacts": answer(map[string]any{"contacts": []any{}}),
	"mail.contactThreads":  waitsForCore,
	"mail.people":          waitsForCore,
	"mail.markPeopleRead":  waitsForCore,
	"mail.movePerson":      waitsForCore,
	"mail.personMessages":  waitsForCore,
	"contacts.noteGet":     waitsForCore,
	"contacts.noteSet":     waitsForCore,
	// So are the calendar and invitations.
	"calendar.events":           waitsForCore,
	"calendar.get":              waitsForCore,
	"calendar.guestSender":      waitsForCore,
	"calendar.create":           waitsForCore,
	"calendar.update":           waitsForCore,
	"calendar.delete":           waitsForCore,
	"calendar.restore":          waitsForCore,
	"invite.addToCalendar":      waitsForCore,
	"invite.removeFromCalendar": waitsForCore,
	"invite.respond":            waitsForCore,
	// Nothing is mailed without the core.
	"mail.react": waitsForCore,
	// So are an account's settings, and the accounts' order.
	"account.setImages":           waitsForCore,
	"account.setConversationHtml": waitsForCore,
	"account.setUnified":          waitsForCore,
	"account.setMuted":            waitsForCore,
	"account.setColor":            waitsForCore,
	"account.setName":             waitsForCore,
	"account.setSenderName":       waitsForCore,
	"account.setSignature":        waitsForCore,
	"account.setSaveSentCopy":     waitsForCore,
	"account.setInviteCalendar":   waitsForCore,
	"account.setComposeDefaults":  waitsForCore,
	"account.setChatWallpaper":    waitsForCore,
	"account.setRSSSyncInterval":  waitsForCore,
	"account.setRSSRetention":     waitsForCore,
	"account.setAliases":          waitsForCore,
	"account.reorder":             waitsForCore,
	"account.setPaused":           waitsForCore,
	// So are how accounts connect: their proxies, pinned certificates,
	// aliases' servers, and the settings an address suggests.
	"account.setProxy":     waitsForCore,
	"account.setCertPin":   waitsForCore,
	"account.probeCert":    waitsForCore,
	"account.setAliasSmtp": waitsForCore,
	"account.autodiscover": waitsForCore,
	// Searches' text and fields convert in the core, and new messages' ids
	// come from it.
	"search.parse":          waitsForCore,
	"search.build":          waitsForCore,
	"mail.allocateIdentity": waitsForCore,
	// So are a feed account's feeds.
	"rss.addFeed":       waitsForCore,
	"rss.removeFeed":    waitsForCore,
	"rss.moveFeed":      waitsForCore,
	"rss.renameFeed":    waitsForCore,
	"rss.setFeedFolder": waitsForCore,
	"rss.feedSettings":  waitsForCore,
	// The boards are the core's too.
	"tasks.lists":          waitsForCore,
	"tasks.items":          waitsForCore,
	"tasks.forThread":      waitsForCore,
	"tasks.listCreate":     waitsForCore,
	"tasks.listRename":     waitsForCore,
	"tasks.listDelete":     waitsForCore,
	"tasks.listReorder":    waitsForCore,
	"tasks.create":         waitsForCore,
	"tasks.update":         waitsForCore,
	"tasks.setDone":        waitsForCore,
	"tasks.delete":         waitsForCore,
	"tasks.reorder":        waitsForCore,
	"tasks.clearCompleted": waitsForCore,
	"tasks.restore":        waitsForCore,
	// Tags are the core's: none to list without it, and none to change.
	"mail.tagList": answer(TagCounts{Tags: []TagCount{}}),
	"mail.setTags": func(a *App, payload map[string]any) (any, error) {
		threadID, _ := payload["thread_id"].(string)
		if _, ok := parseImapThreadID(threadID); !ok {
			return nil, fmt.Errorf("not a mail thread: %s", threadID)
		}
		return waitsForCore(a, payload)
	},
	"mail.setMuted":   waitsForCore,
	"mail.replaceTag": waitsForCore,
	// Mail that names nothing to move stays put; any other waits.
	"mail.delete":  movesNothingWithout("thread_id"),
	"mail.archive": movesNothingWithout("thread_id"),
	"mail.move":    movesNothingWithout("thread_id", "target_folder_id"),
	"mail.copy":    movesNothingWithout("thread_id", "target_account_id", "target_folder_id"),
	// Nothing synced: the frontend keeps what it shows.
	"mail.sync": func(_ *App, payload map[string]any) (any, error) {
		accountID, _ := payload["account_id"].(string)
		engine := "meron_mail"
		if isRSSAccountID(accountID) {
			engine = "rss"
		}
		return SyncResult{Ok: true, SyncedAt: "now", Engine: engine, Online: false}, nil
	},
}

// movesNothingWithout is the offline answer of a command that moves mail:
// done when any of fields is missing, as the core answers it; otherwise it
// waits for the core.
func movesNothingWithout(fields ...string) func(*App, map[string]any) (any, error) {
	return func(a *App, payload map[string]any) (any, error) {
		for _, field := range fields {
			if value, _ := payload[field].(string); value == "" {
				return map[string]any{"ok": true}, nil
			}
		}
		return nil, a.engineUnavailable()
	}
}

// waitsForCore is the offline answer of a core command that has none
// without the core.
func waitsForCore(a *App, _ map[string]any) (any, error) {
	return nil, a.engineUnavailable()
}

// answer is a core command's offline answer that is always the same.
func answer(result any) func(*App, map[string]any) (any, error) {
	return func(*App, map[string]any) (any, error) { return result, nil }
}

// coreCommand passes one of the coreCommands to the core.
func (a *App) coreCommand(command string, payload map[string]any) (any, error) {
	if a.sidecar == nil || !a.sidecar.Started() {
		return coreCommands[command](a, payload)
	}
	return a.sidecar.Call(command, payload)
}

// quietCommands are frequent reads and UI updates (the folder list alone is
// refreshed per account every minute). They are logged only when they fail or
// take longer than slowInvoke; otherwise they would drown out everything else.
var quietCommands = map[string]bool{
	"window.resized":              true,
	"threadWindow.updateComposer": true,
	"window.chrome":               true,
	"mail.folderList":             true,
	"mail.threadList":             true,
	"mail.threadRead":             true,
	"scheduled.list":              true,
	"avatar.resolve":              true,
	"tray.setUnread":              true,
	"pgp.keys.forRecipients":      true,
	"app.prefsGet":                true,
	"sync.status":                 true,
	"sync.get_choices":            true,
}

// slowInvoke is how long a quiet command may take before it is logged anyway.
const slowInvoke = time.Second

func (a *App) Invoke(command string, payload map[string]any) (any, error) {
	return a.InvokeContext(a.ctx, command, payload)
}

// InvokeContext runs a command. In the web version its context ties the
// files the command saves, and the files it asks for, to the browser tab that
// called it (webtransfer.go). The desktop app's dialogs belong to the app.
func (a *App) InvokeContext(ctx context.Context, command string, payload map[string]any) (result any, err error) {
	start := time.Now()
	if serverMode {
		var end func(error)
		ctx, end = webTransfers.callStarted(ctx)
		// Registered before recoverInvoke, so it sees the error of a panic.
		defer func() { end(err) }()
	} else {
		ctx = a.ctx
	}
	defer a.recoverInvoke(command, &err)
	result, err = a.invoke(ctx, command, payload)
	if err == nil && windowMailMutations[command] && a.hasThreadWindows() {
		wailsRuntime.EventsEmit(a.ctx, "mail.windowChanged", windowMailChangeDetail(payload))
	}
	if err == nil && command == "chat.saveDraft" && a.hasThreadWindows() {
		wailsRuntime.EventsEmit(a.ctx, "chat.draftSaved", map[string]any{"account_id": payload["account_id"], "chat_id": payload["chat_id"]})
	}
	if notify, _ := payload["notify_windows"].(bool); err == nil && command == "app.prefsSet" && notify && a.hasThreadWindows() {
		if key, ok := payload["key"].(string); ok {
			wailsRuntime.EventsEmit(a.ctx, "configuration.changed", map[string]any{"keys": []string{key}, "session": payload["session"]})
		}
	}
	if err == nil && notifyReconcileCommands[command] {
		a.requestNotificationReconcile()
	}
	if step, ok := result.(map[string]any); ok && command == "chat.signIn" && step["kind"] == "done" {
		_, _ = afterAccountAdded(nil, err)
	}
	elapsed := time.Since(start)
	if err == nil && quietCommands[command] && elapsed < slowInvoke {
		return result, nil
	}
	if err != nil {
		a.logf("invoke %s failed after %s: %v", command, elapsed.Round(time.Millisecond), err)
	} else {
		a.logf("invoke %s ok after %s", command, elapsed.Round(time.Millisecond))
	}
	return result, err
}

// invoke runs a command of the page's: on the open server profile's server
// when there is one (server_session.go), else on this computer's mail.
func (a *App) invoke(ctx context.Context, command string, payload map[string]any) (any, error) {
	if payload == nil {
		payload = map[string]any{}
	}
	if s := currentServerSession(); s != nil && !serverMode {
		return a.invokeOnServer(ctx, s, command, payload)
	}
	return a.invokeLocal(ctx, command, payload)
}

func (a *App) invokeLocal(ctx context.Context, command string, payload map[string]any) (any, error) {
	if payload == nil {
		payload = map[string]any{}
	}
	if refusedInDemo(command, payload) {
		return nil, errAccountsLocked
	}
	if _, ok := coreCommands[command]; ok {
		return a.coreCommand(command, payload)
	}
	switch command {
	case "mcp.status", "mcp.enable", "mcp.setPort", "mcp.clientSave", "mcp.clientRegenerate", "mcp.clientRevoke", "mcp.pending", "mcp.resolve":
		return a.mcpSettings(command, payload)
	case "translate.status", "translate.languages", "translate.text", "translate.html", "translate.cancel", "translate.pair", "translate.pairCancel", "translate.forgetPairing", "translate.setPort", "translate.launch":
		return a.translateCommand(command, payload)
	// The bridge's own calls into the core's keyring, never the page's.
	case "translate.tokenGet", "translate.tokenSet", "translate.tokenDelete",
		"server.tokenGet", "server.tokenSet", "server.tokenDelete":
		return nil, fmt.Errorf("unknown command %q", command)
	case "system.check":
		return a.systemCheck()
	case "system.serverMode":
		return serverMode, nil
	case "notification.webSubscribe":
		// A browser tab that may show notifications (notify_web.go).
		if !serverMode {
			return nil, fmt.Errorf("unknown command: %s", command)
		}
		latest, _ := payload["latest"].(bool)
		webNotifications.subscribe(webNotificationClient(ctx, payload), latest)
		return map[string]any{"ok": true}, nil
	case "notification.webUnsubscribe":
		if !serverMode {
			return nil, fmt.Errorf("unknown command: %s", command)
		}
		webNotifications.unsubscribe(webNotificationClient(ctx, payload))
		return map[string]any{"ok": true}, nil
	case "system.openURL":
		// The web version opens links in the browser it runs in.
		if serverMode {
			return nil, fmt.Errorf("unknown command: %s", command)
		}
		return a.openExternalURL(payload)
	case "system.appearance":
		return a.systemAppearance()
	case "system.clock":
		return a.systemClock()
	case "system.dates":
		return a.systemDates()
	case "system.pickImageFile":
		return a.pickImageFile(ctx, payload)
	case "system.pickFiles":
		return a.pickFiles(ctx, payload, false, true)
	case "system.pickImageFiles":
		return a.pickFiles(ctx, payload, true, true)
	case "system.readDroppedFiles":
		return a.readDroppedFilesCommand(payload)
	case "eml.open", "eml.get", "eml.close", "eml.saveAttachment":
		return a.emlCommand(ctx, command, payload)
	case "source.open", "source.get", "source.save", "source.close":
		return a.sourceCommand(ctx, command, payload)
	case "composer.isOpen", "composer.setMainDrafts", "composer.claimDraft", "composer.closeResponded", "composer.discardDraft", "composer.getDraft", "composer.setDraft", "composer.focusDraft", "composer.closeWindow":
		return a.composeWindowCommand(command, payload)
	case "threadWindow.updateComposer", "threadWindow.activateComposer", "threadWindow.abortComposer", "threadWindow.setReady", "threadWindow.isReady", "threadWindow.open", "threadWindow.get", "threadWindow.sessions", "threadWindow.setSetting", "threadWindow.setRemoteSender", "threadWindow.close", "threadWindow.closeResponded", "threadWindow.setDrafts", "threadWindow.reserveDraft", "threadWindow.drafts", "threadWindow.focusDraft", "threadWindow.openDraft", "threadWindow.openCorrespondent", "threadWindow.openContact", "threadWindow.beginClose", "threadWindow.cancelClose", "threadWindow.discardDraft":
		return a.threadWindowCommand(command, payload)
	case "mailto.consumePending":
		return a.consumePendingMailto(), nil
	case "notification.consumePendingClicks":
		return a.consumePendingNotificationClicks(), nil
	case "profile.list", "profile.serverInfo", "profile.addServer", "profile.rename", "profile.switch", "profile.remove":
		return a.profileCommand(ctx, command, payload)
	case "core.status":
		status := map[string]any{
			"migrating": a.sidecar != nil && a.sidecar.Migrating(),
			"down":      a.coreRestart.down.Load(),
			"keyFile":   a.passwordsInKeyFile.Load(),
		}
		if a.sidecar != nil {
			if newer := a.sidecar.NewerSchema(); newer != nil {
				status["newerSchema"] = newer
			}
			if inUse := a.sidecar.InUse(); inUse != nil {
				status["inUse"] = inUse
			}
		}
		return status, nil
	// From the dialog shown while another Meron app has the accounts open.
	case "store.askOtherToQuit":
		if a.sidecar == nil || !a.sidecar.Started() {
			return nil, a.engineUnavailable()
		}
		return a.sidecar.Call("store.askOtherToQuit", map[string]any{})
	case "store.openNewer":
		if a.sidecar == nil || !a.sidecar.Started() {
			return nil, a.engineUnavailable()
		}
		backup, _ := payload["backup"].(bool)
		return a.sidecar.Call("store.openNewer", map[string]any{"backup": backup})
	case "app.notificationPermission":
		return map[string]any{"status": notificationPermission()}, nil
	case "app.requestNotificationPermission":
		return map[string]any{"status": requestNotificationPermissionAndWait()}, nil
	case "app.openNotificationSettings":
		openSystemNotificationSettings()
		return map[string]any{"ok": true}, nil
	case "tray.setUnread":
		return a.traySetUnread(payload)
	case "tray.getStyle":
		return a.trayGetStyle(), nil
	case "tray.setStyle":
		return a.traySetStyle(payload)
	case "appIcon.get":
		return a.appIconGet(), nil
	case "appIcon.set":
		return a.appIconSet(payload)
	case "window.resized":
		return a.windowResized()
	case "window.ready":
		a.revealWindow(false)
		return map[string]any{"ok": true}, nil
	case "window.chrome":
		return a.windowChrome()
	case "window.setTitlebar":
		return a.windowSetTitlebar(payload)
	case "window.minimise", "window.toggleMaximise", "window.close":
		return a.windowControl(command)
	case "window.setCloseToTray":
		return a.windowSetCloseToTray(payload)
	case "app.quit":
		a.requestQuit()
		return map[string]any{"ok": true}, nil
	// Quit for real, even with close-to-tray on: the newer-store prompt's
	// Quit, which must not leave the app waiting in the tray.
	case "app.holdQuit":
		return a.setQuitHold(payload)
	case "app.exit":
		a.quit()
		return map[string]any{"ok": true}, nil
	case "window.setAppearance":
		return a.setWindowAppearance(payload)
	case "i18n.setNativeLabels":
		return a.setNativeLabels(payload)
	case "changelog.fetch":
		return a.changelogFetch()
	case "update.status":
		return a.updateStatus()
	case "update.check":
		return a.updateCheck()
	case "update.download":
		return a.updateDownload()
	case "update.install":
		return a.updateInstall()
	case "log.read":
		return a.logRead()
	case "log.export":
		return a.logExport(ctx)
	case "storage.usage":
		return a.storageUsage()
	case "storage.clearCache":
		return a.storageClearCache()
	case "onlineAccounts.list":
		return a.onlineAccountsList(ctx)
	case "account.addPassword":
		payload, err := withOnlineAccountPassword(ctx, command, payload)
		if err != nil {
			return nil, err
		}
		return afterAccountAdded(a.accountAddPassword(payload))
	case "caldav.add", "carddav.add":
		payload, err := withOnlineAccountPassword(ctx, command, payload)
		if err != nil {
			return nil, err
		}
		return a.calendarInvoke(command, payload)
	case "account.addGmailOAuth", "oauth.gmailComplete":
		return afterAccountAdded(a.accountAddOAuth("gmail", payload))
	case "account.addOutlookOAuth", "oauth.outlookComplete":
		return afterAccountAdded(a.accountAddOAuth("outlook", payload))
	case "account.addRSS":
		return afterAccountAdded(a.accountAddRSS(payload))
	case "account.addLocal":
		return a.accountAddLocal(payload)
	case "account.localStats":
		return a.accountLocalStats()
	case "account.localBackup":
		return a.accountLocalBackup(ctx, payload)
	case "account.localRestore":
		return a.accountLocalRestore(ctx, payload)
	case "rss.exportOpml":
		return a.exportOpml(ctx, payload, a.callCore)
	case "rss.importOpml":
		return a.importOpml(ctx, payload, a.callCore)
	case "calendar.previewImport", "calendar.importIcs":
		return a.importCalendarFile(ctx, command, payload)
	case "calendar.exportIcs":
		return a.exportCalendarFile(ctx, payload)
	case "contacts.importVcf":
		return a.importContactsFile(ctx)
	case "contacts.exportVcf":
		return a.exportContactsFile(ctx)
	case "backup.export":
		return a.exportBackup(ctx, payload)
	case "backup.import":
		return a.importBackup(ctx, payload)
	case "account.remove":
		return a.accountRemove(payload)
	case "account.setAvatar":
		return a.accountSetAvatar(payload)
	case "oauth.gmailBegin":
		return a.beginOAuth(ctx, "gmail", payload)
	case "oauth.outlookBegin":
		return a.beginOAuth(ctx, "outlook", payload)
	case "oauth.completeRedirect", "oauth.cancelRedirect":
		// The web version's sign-in dialog (oauth_web.go).
		if !serverMode {
			return nil, fmt.Errorf("unknown command: %s", command)
		}
		if command == "oauth.cancelRedirect" {
			return cancelWebOAuth(payload)
		}
		return a.completeWebOAuth(payload)
	case "oauth.gmailPollProfile":
		return a.oauthPollProfile("gmail", payload), nil
	case "oauth.outlookPollProfile":
		return a.oauthPollProfile("outlook", payload), nil
	case "caldav.connectGoogle":
		return a.connectGoogleCalendar(ctx, payload)
	case "googleTasks.connect":
		return a.connectGoogleService(ctx, payload, "google_tasks", "googleTasks.add")
	case "googleTasks.accounts", "googleTasks.sync", "googleTasks.remove":
		return a.calendarInvoke(command, payload)
	case "carddav.connectGoogle":
		return a.connectGoogleService(ctx, payload, "google_contacts", "carddav.addGoogle")
	case "watch.start", "watch.stop":
		return a.watchFolder(command, payload)
	case "mail.send":
		return a.mailSend(payload)
	case "chat.send":
		return a.chatSend(payload)
	case "scheduled.create":
		return a.mailSchedule(payload)
	case "mail.saveDraft":
		return a.mailSaveDraft(payload)
	case "mail.discardDraft":
		return a.mailDiscardDraft(payload)
	case "mail.dragAttachment":
		return dragAttachment(payload)
	case "mail.saveAttachment":
		return a.saveAttachment(ctx, payload)
	case "mail.cacheRemoteImage":
		return a.cacheRemoteImage(payload)
	case "mail.openAttachment":
		return a.openAttachment(ctx, payload)
	case "mail.print":
		html, _ := payload["html"].(string)
		printed, fallback, err := printNativeMail(html)
		if fallback != "" {
			a.logf("mail.print: native print declined (%s), using the browser fallback", fallback)
		}
		return printed, err
	case "mail.saveEml":
		return a.saveMessageEml(ctx, payload)
	case "mail.exportEml":
		return a.exportEml(ctx, payload)
	case "mail.exportEmlCancel":
		a.cancelEmlExport()
		return map[string]any{"ok": true}, nil
	case "mail.copyImage":
		return a.copyImage(payload)
	case "composer.readClipboardImage":
		return a.readClipboardImageAttachment(payload)
	case "composer.stageAttachment":
		return a.stageAttachment(payload)
	case "composer.attachmentDigest":
		return a.attachmentDigest(payload)
	case "composer.openAttachment":
		return a.openComposerAttachment(ctx, payload)
	case "account.writeAvatarFile":
		return a.writeAvatarFile(payload)
	case "account.writeChatWallpaperFile":
		return a.writeChatWallpaperFile(payload)
	case "composer.releaseFiles":
		return a.releaseComposerFiles(payload)
	case "composer.claimFiles":
		return a.claimComposerFiles(payload)
	case "composer.sweepFiles":
		return a.sweepComposerFiles(payload)
	default:
		// End-to-end encryption settings and keys go straight to the core;
		// payloads (passphrases, key files) are never logged (Invoke logs
		// only the command name).
		if strings.HasPrefix(command, "pgp.") {
			return a.pgpInvoke(ctx, command, payload)
		}
		// Synced calendar accounts; the password in caldav.add, caldav.setPassword
		// and caldav.updateConnection is never logged (Invoke logs only the name).
		if strings.HasPrefix(command, "caldav.") && command != "caldav.addGoogle" {
			return a.calendarInvoke(command, payload)
		}
		if strings.HasPrefix(command, "carddav.") && command != "carddav.addGoogle" {
			return a.calendarInvoke(command, payload)
		}
		if strings.HasPrefix(command, "sync.") {
			return a.syncInvoke(command, payload)
		}
		return nil, fmt.Errorf("unknown command: %s", command)
	}
}

func (a *App) pgpInvoke(ctx context.Context, command string, payload map[string]any) (any, error) {
	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}
	switch command {
	case "pgp.account.exportPublic", "pgp.account.exportSecret":
		return a.pgpExport(ctx, command, payload)
	}
	return a.sidecar.Call(command, payload)
}

// pgpExport writes an exported key straight to a file the user picks, owner
// readable only, so even a passphrase-protected secret key never passes
// through the webview.
func (a *App) pgpExport(ctx context.Context, command string, payload map[string]any) (any, error) {
	res, err := a.sidecar.Call(command, payload)
	if err != nil {
		return nil, err
	}
	resMap, _ := res.(map[string]any)
	armored, _ := resMap["armored"].(string)
	if armored == "" {
		return nil, errors.New("nothing to export")
	}
	secret := command == "pgp.account.exportSecret"
	name, _ := payload["filename"].(string)
	if name == "" {
		name = "public-key.asc"
		if secret {
			name = "secret-key.asc"
		}
	}
	dest, err := saveFileDialog(ctx, wailsRuntime.SaveDialogOptions{
		Title:                "Export key",
		DefaultFilename:      filepath.Base(name),
		CanCreateDirectories: true,
		Filters: []wailsRuntime.FileFilter{
			{DisplayName: "OpenPGP key (*.asc)", Pattern: "*.asc"},
		},
	})
	if err != nil {
		return nil, err
	}
	if dest == "" {
		return map[string]any{"saved": false}, nil
	}
	if err := writePrivateFile(dest, []byte(armored)); err != nil {
		return nil, fmt.Errorf("write key: %w", err)
	}
	return map[string]any{"saved": true}, nil
}

func (a *App) systemCheck() (any, error) {
	dbPath := filepath.Join(appConfigDir(), "meron.db")
	return map[string]any{
		"platform":        runtime.GOOS,
		"tray_monochrome": a.trayState().state().monochrome,
		"mail_engine":     "meron_mail",
		"meron_mail": map[string]any{
			"configured":  coreBinaryPath() != "",
			"available":   fileExists(coreBinaryPath()),
			"server_path": coreBinaryPath(),
		},
		// The core carries Meron's own Google and Microsoft sign-in clients.
		"gmail_oauth_configured":   true,
		"outlook_oauth_configured": true,
		"database_path":            dbPath,
		"log_path":                 filepath.Join(appConfigDir(), "meron.log"),
		"accounts_locked":          accountsLocked(),
	}, nil
}
