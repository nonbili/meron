package meron

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
)

// syncManager holds the persisted macOS App Store security-scoped bookmark
// (and its live access handle) so meron-core inherits access to the chosen
// sync folder across launches.
type syncManager struct {
	mu           sync.Mutex
	bookmarkPath string

	// Pending bookmark returned by the most recent folder picker, keyed by the
	// chosen folder path until sync.enable / sync.join commits it.
	pendingPath     string
	pendingBookmark []byte

	// Active security-scoped resource handle for the persisted sync folder.
	activePath    string
	activeRelease func()

	// Injectable hooks for unit tests.
	resolveBookmark func([]byte) (string, []byte, func(), error)
	createBookmark  func(string) ([]byte, error)
	// requireBookmark makes a failed bookmark creation an error (sandbox).
	requireBookmark bool
}

func newSyncManager(configDir string) *syncManager {
	return &syncManager{
		bookmarkPath:    filepath.Join(configDir, "sync-folder.bookmark"),
		resolveBookmark: resolveSyncFolderBookmarkData,
		createBookmark:  createSyncFolderBookmark,
		requireBookmark: isMacAppSandbox(),
	}
}

func (a *App) syncMgr() *syncManager {
	if a.sync == nil {
		a.sync = newSyncManager(appConfigDir())
	}
	return a.sync
}

// restoreSyncFolderBookmark resolves any saved macOS security-scoped bookmark
// and starts accessing it. Called in Startup BEFORE spawning meron-core so the
// sandboxed helper (com.apple.security.inherit) inherits access at exec time.
func (a *App) restoreSyncFolderBookmark() {
	m := a.syncMgr()
	path, err := m.restoreBookmark()
	if err != nil {
		a.logf("sync: could not restore folder bookmark: %v", err)
		return
	}
	if path != "" {
		a.logf("sync: restored folder bookmark for %s", path)
	}
}

func (a *App) releaseSyncFolderBookmark() {
	if a.sync == nil {
		return
	}
	a.sync.releaseBookmark()
}

func (m *syncManager) restoreBookmark() (string, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	data, err := os.ReadFile(m.bookmarkPath)
	if err != nil {
		if os.IsNotExist(err) {
			return "", nil
		}
		return "", err
	}
	if len(data) == 0 || m.resolveBookmark == nil {
		return "", nil
	}
	path, refreshed, release, err := m.resolveBookmark(data)
	if err != nil {
		return "", err
	}
	if m.activeRelease != nil {
		m.activeRelease()
	}
	m.activePath = path
	m.activeRelease = release
	if len(refreshed) > 0 {
		_ = writeFileAtomic(m.bookmarkPath, refreshed, 0o600, 0o700)
	}
	return path, nil
}

func (m *syncManager) releaseBookmark() {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.activeRelease != nil {
		m.activeRelease()
		m.activeRelease = nil
		m.activePath = ""
	}
}

func (m *syncManager) rememberPickedBookmark(path string, bookmark []byte) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.pendingPath = path
	if len(bookmark) > 0 {
		m.pendingBookmark = append([]byte(nil), bookmark...)
	} else {
		m.pendingBookmark = nil
	}
}

// activateBookmark persists and activates a security-scoped bookmark for
// folderPath when one is available (from the picker or freshly created). It
// returns changed=true when a new security-scoped access grant was activated,
// and a rollback closure in case the subsequent sync.enable / sync.join fails.
func (m *syncManager) activateBookmark(folderPath string) (changed bool, rollback func(), err error) {
	m.mu.Lock()
	defer m.mu.Unlock()

	var bookmark []byte
	if m.pendingPath == folderPath && len(m.pendingBookmark) > 0 {
		bookmark = append([]byte(nil), m.pendingBookmark...)
	} else if m.createBookmark != nil {
		b, bErr := m.createBookmark(folderPath)
		if bErr != nil && m.requireBookmark {
			// Without a bookmark the sandboxed core cannot reach the folder.
			return false, func() {}, fmt.Errorf("create sync folder bookmark: %w", bErr)
		}
		if bErr == nil && len(b) > 0 {
			bookmark = b
		}
	}
	if len(bookmark) == 0 {
		return false, func() {}, nil
	}
	pickedPath := m.pendingPath
	pickedBookmark := m.pendingBookmark

	prevData, prevErr := os.ReadFile(m.bookmarkPath)
	hadPrev := prevErr == nil
	prevRelease := m.activeRelease
	prevActivePath := m.activePath

	if err := writeFileAtomic(m.bookmarkPath, bookmark, 0o600, 0o700); err != nil {
		return false, func() {}, fmt.Errorf("save sync folder bookmark: %w", err)
	}

	var nextPath string
	var nextRelease func()
	if m.resolveBookmark != nil {
		resolved, refreshed, release, rErr := m.resolveBookmark(bookmark)
		if rErr != nil {
			if hadPrev {
				_ = writeFileAtomic(m.bookmarkPath, prevData, 0o600, 0o700)
			} else {
				_ = os.Remove(m.bookmarkPath)
			}
			return false, func() {}, fmt.Errorf("activate sync folder bookmark: %w", rErr)
		}
		nextPath = resolved
		nextRelease = release
		if len(refreshed) > 0 {
			_ = writeFileAtomic(m.bookmarkPath, refreshed, 0o600, 0o700)
		}
	}
	m.activePath = nextPath
	m.activeRelease = nextRelease
	m.pendingPath = ""
	m.pendingBookmark = nil

	if prevRelease != nil {
		prevRelease()
	}

	rollbackFn := func() {
		m.mu.Lock()
		defer m.mu.Unlock()
		if m.activeRelease != nil {
			m.activeRelease()
			m.activeRelease = nil
			m.activePath = ""
		}
		if hadPrev {
			_ = writeFileAtomic(m.bookmarkPath, prevData, 0o600, 0o700)
			if m.resolveBookmark != nil {
				if p, _, rel, err := m.resolveBookmark(prevData); err == nil {
					m.activePath = p
					m.activeRelease = rel
				}
			}
		} else {
			_ = os.Remove(m.bookmarkPath)
		}
		// Keep the picked folder's grant so a retry (for example after a
		// mistyped join code) does not need the folder picked again.
		if m.pendingPath == "" {
			m.pendingPath = pickedPath
			m.pendingBookmark = pickedBookmark
		}
	}
	return nextPath != prevActivePath || !hadPrev, rollbackFn, nil
}

func (m *syncManager) clearBookmark() {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.activeRelease != nil {
		m.activeRelease()
		m.activeRelease = nil
		m.activePath = ""
	}
	m.pendingPath = ""
	m.pendingBookmark = nil
	_ = os.Remove(m.bookmarkPath)
}

// restartSidecarForSyncBookmark respawns meron-core inside the Mac App Store
// sandbox after a new security-scoped folder bookmark is activated, because
// com.apple.security.inherit copies sandbox extensions only at exec time. The
// sidecar restarts in place so concurrent callers never see it swapped.
func (a *App) restartSidecarForSyncBookmark() error {
	if a.sidecar == nil || a.ctx == nil {
		return nil
	}
	a.logf("sync: restarting sidecar so sandboxed helper inherits folder access")
	if err := a.sidecar.Restart(a.ctx); err != nil {
		a.setCoreError(fmt.Sprintf("core failed to restart: %v", err))
		return err
	}
	return nil
}

func defaultSyncDeviceName() string {
	host, err := os.Hostname()
	if err != nil {
		return "Desktop"
	}
	host = strings.TrimSpace(host)
	host = strings.TrimSuffix(host, ".local")
	host = strings.TrimSuffix(host, ".lan")
	if host == "" {
		return "Desktop"
	}
	return host
}

func (a *App) pickSyncFolder(payload map[string]any) (any, error) {
	title, _ := payload["title"].(string)
	if title == "" {
		title = "Choose sync folder"
	}
	defaultDir, _ := payload["default_dir"].(string)
	defaultDir = filePickerDefaultDir(defaultDir)

	path, bookmark, err := pickSyncFolderNative(a.ctx, title, defaultDir)
	if err != nil {
		return nil, err
	}
	if path == "" {
		return map[string]any{"cancelled": true}, nil
	}
	a.syncMgr().rememberPickedBookmark(path, bookmark)
	return map[string]any{"path": path}, nil
}

func (a *App) syncInvoke(command string, payload map[string]any) (any, error) {
	switch command {
	case "sync.pickFolder":
		return a.pickSyncFolder(payload)
	case "sync.defaultDeviceName":
		return map[string]any{"name": defaultSyncDeviceName()}, nil
	}

	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}

	switch command {
	case "sync.status", "sync.devices", "sync.get_choices", "sync.accounts_directory", "sync.now":
		return a.sidecar.Call(command, map[string]any{})
	case "sync.invite":
		params := map[string]any{}
		if include, ok := payload["include_password"]; ok {
			params["include_password"] = include
		}
		return a.sidecar.Call(command, params)
	case "sync.update_webdav_password":
		return a.sidecar.Call(command, map[string]any{"password": payload["password"]})
	case "sync.set_webdav_proxy":
		return a.sidecar.Call(command, map[string]any{"proxy": payload["proxy"]})
	case "sync.enable", "sync.join":
		folderPath := strings.TrimSpace(jsonString(payload["folder_path"]))
		deviceName := strings.TrimSpace(jsonString(payload["device_name"]))
		webdav := payload["webdav"]
		hasWebDAV := webdav != nil
		if deviceName == "" {
			return nil, errors.New("device name is required")
		}
		params := map[string]any{"device_name": deviceName}
		if command == "sync.join" {
			joinCode := strings.TrimSpace(jsonString(payload["join_code"]))
			if qrPayload := payload["payload"]; qrPayload != nil {
				if joinCode != "" {
					return nil, errors.New("provide one sync join code or QR payload")
				}
				params["payload"] = qrPayload
			} else if joinCode != "" {
				params["join_code"] = joinCode
			} else {
				return nil, errors.New("sync join code is required")
			}
		}
		if hasWebDAV {
			if folderPath != "" {
				return nil, errors.New("provide one sync folder or WebDAV setup")
			}
			params["webdav"] = webdav
			res, err := a.sidecar.Call(command, params)
			if err != nil {
				return nil, err
			}
			// A folder bookmark from an earlier setup no longer applies.
			a.syncMgr().clearBookmark()
			return res, nil
		}
		if folderPath == "" {
			if command == "sync.join" {
				return a.sidecar.Call(command, params)
			}
			return nil, errors.New("sync folder path is required")
		}
		changed, rollback, err := a.syncMgr().activateBookmark(folderPath)
		if err != nil {
			return nil, err
		}
		restart := changed && isMacAppSandbox()
		undo := func() {
			rollback()
			// The running core holds the new folder's grant; respawn it so it
			// inherits the restored one instead.
			if restart {
				if err := a.restartSidecarForSyncBookmark(); err != nil {
					a.logf("sync: could not restart sidecar after rollback: %v", err)
				}
			}
		}
		if restart {
			if err := a.restartSidecarForSyncBookmark(); err != nil {
				undo()
				return nil, err
			}
		}
		params["folder_path"] = folderPath
		res, err := a.sidecar.Call(command, params)
		if err != nil {
			undo()
			return nil, err
		}
		return res, nil
	case "sync.disable":
		res, err := a.sidecar.Call("sync.disable", map[string]any{})
		if err != nil {
			return nil, err
		}
		a.syncMgr().clearBookmark()
		return res, nil
	case "sync.remove_device":
		deviceID := strings.TrimSpace(jsonString(payload["device_id"]))
		if deviceID == "" {
			return nil, errors.New("device id is required")
		}
		return a.sidecar.Call("sync.remove_device", map[string]any{"device_id": deviceID})
	case "sync.set_choices":
		choices, ok := payload["choices"]
		if !ok || choices == nil {
			return nil, errors.New("sync choices are required")
		}
		params := map[string]any{"choices": choices}
		if fd, exists := payload["forwarding_device"]; exists {
			params["forwarding_device"] = fd
		}
		return a.sidecar.Call("sync.set_choices", params)
	default:
		return nil, fmt.Errorf("unknown command: %s", command)
	}
}
