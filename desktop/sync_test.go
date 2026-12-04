package meron

import (
	"bufio"
	"encoding/json"
	"errors"
	"io"
	"os"
	"os/exec"
	"strings"
	"sync"
	"testing"
	"time"
)

type recordedCall struct {
	Method string
	Params map[string]any
}

func newFakeSidecarApp(t *testing.T, handler func(method string, params map[string]any) (any, error)) (*App, *[]recordedCall, *sync.Mutex) {
	t.Helper()
	stdinR, stdinW := io.Pipe()
	stdoutR, stdoutW := io.Pipe()

	var mu sync.Mutex
	var calls []recordedCall

	go func() {
		defer stdoutW.Close()
		scanner := bufio.NewScanner(stdinR)
		for scanner.Scan() {
			var req struct {
				ID     uint64         `json:"id"`
				Method string         `json:"method"`
				Params map[string]any `json:"params"`
			}
			if err := json.Unmarshal(scanner.Bytes(), &req); err != nil {
				continue
			}
			mu.Lock()
			calls = append(calls, recordedCall{Method: req.Method, Params: req.Params})
			mu.Unlock()
			res, err := handler(req.Method, req.Params)
			resp := map[string]any{"id": req.ID}
			if err != nil {
				resp["error"] = map[string]any{"message": err.Error()}
			} else {
				resp["result"] = res
			}
			line, _ := json.Marshal(resp)
			_, _ = stdoutW.Write(append(line, '\n'))
		}
	}()

	s := &Sidecar{
		started: true,
		stdin:   stdinW,
		pending: map[uint64]chan sidecarResponse{},
	}
	app := &App{
		sidecar: s,
		sync:    newSyncManager(t.TempDir()),
	}
	s.onEvent = app.handleSidecarEvent
	go s.readLoop(nil, stdoutR, 0)

	t.Cleanup(func() {
		_ = stdinW.Close()
		_ = stdinR.Close()
	})
	return app, &calls, &mu
}

func TestSyncInvokeBindingsAndValidation(t *testing.T) {
	app, calls, mu := newFakeSidecarApp(t, func(method string, params map[string]any) (any, error) {
		switch method {
		case "account.list":
			return map[string]any{"accounts": []any{}}, nil
		case "sync.status":
			return map[string]any{"enabled": false}, nil
		case "sync.enable", "sync.join", "sync.disable", "sync.remove_device", "sync.now", "sync.update_webdav_password":
			return map[string]any{"enabled": method != "sync.disable"}, nil
		case "sync.invite":
			return map[string]any{"join_code": "meron1-abc", "expires_ms": 123456}, nil
		case "sync.devices":
			return map[string]any{"devices": []any{}}, nil
		case "sync.accounts_directory":
			return map[string]any{"accounts": []any{}}, nil
		case "sync.get_choices", "sync.set_choices":
			return map[string]any{"choices": map[string]any{"passwords": false}, "forwarding_device": nil}, nil
		default:
			return nil, errors.New("unexpected method: " + method)
		}
	})

	// Disable real darwin bookmark creation for pure dispatch test.
	app.sync.createBookmark = nil
	app.sync.resolveBookmark = nil

	if res, err := app.Invoke("sync.defaultDeviceName", nil); err != nil {
		t.Fatalf("sync.defaultDeviceName: %v", err)
	} else if name := jsonString(res.(map[string]any)["name"]); name == "" {
		t.Fatal("default device name is empty")
	}

	// Validation guards reject missing inputs before touching sidecar.
	for _, tc := range []struct {
		cmd     string
		payload map[string]any
	}{
		{"sync.enable", map[string]any{"folder_path": "", "device_name": "Desk"}},
		{"sync.enable", map[string]any{"folder_path": "/tmp/sync", "device_name": ""}},
		{"sync.join", map[string]any{"folder_path": "/tmp/sync", "device_name": "Desk"}},
		{"sync.remove_device", map[string]any{}},
		{"sync.set_choices", map[string]any{}},
	} {
		if _, err := app.Invoke(tc.cmd, tc.payload); err == nil {
			t.Errorf("%s(%v) succeeded, want validation error", tc.cmd, tc.payload)
		}
	}

	webdav := map[string]any{
		"url": "https://dav.example.test/shared/", "username": "fixture", "password": "fictional-password",
	}
	// Every sync.* sidecar method routes cleanly through Invoke.
	invocations := []struct {
		cmd     string
		payload map[string]any
	}{
		{"sync.status", nil},
		{"sync.enable", map[string]any{"folder_path": "/tmp/sync", "device_name": "Desk"}},
		{"sync.enable", map[string]any{"folder_path": "/tmp/sync", "webdav": nil, "device_name": "Desk"}},
		{"sync.invite", nil},
		{"sync.invite", map[string]any{"include_password": true}},
		{"sync.enable", map[string]any{"webdav": webdav, "device_name": "Desk"}},
		{"sync.update_webdav_password", map[string]any{"password": "fictional-replacement"}},
		{"sync.devices", nil},
		{"sync.accounts_directory", nil},
		{"sync.get_choices", nil},
		{"sync.set_choices", map[string]any{"choices": map[string]any{"passwords": false}, "forwarding_device": "dev-1"}},
		{"sync.now", nil},
		{"sync.remove_device", map[string]any{"device_id": "dev-2"}},
		{"sync.disable", nil},
		{"sync.join", map[string]any{"folder_path": "/tmp/sync", "device_name": "Desk", "join_code": "meron1-abc"}},
	}
	for _, inv := range invocations {
		if _, err := app.Invoke(inv.cmd, inv.payload); err != nil {
			t.Fatalf("Invoke(%q): %v", inv.cmd, err)
		}
	}

	mu.Lock()
	defer mu.Unlock()
	seen := map[string]bool{}
	includedPassword := false
	routedWebDAV := false
	for _, c := range *calls {
		seen[c.Method] = true
		if c.Method == "sync.invite" && c.Params["include_password"] == true {
			includedPassword = true
		}
		if c.Method == "sync.enable" {
			if credentials, ok := c.Params["webdav"].(map[string]any); ok {
				routedWebDAV = credentials["password"] == webdav["password"] && c.Params["folder_path"] == nil
			}
		}
		if c.Method == "sync.set_choices" && c.Params["forwarding_device"] != "dev-1" {
			t.Fatalf("sync.set_choices forwarding_device = %v, want dev-1", c.Params["forwarding_device"])
		}
	}
	if !includedPassword || !routedWebDAV {
		t.Fatal("WebDAV setup or include-password flag was not forwarded")
	}
	for _, inv := range invocations {
		if !seen[inv.cmd] {
			t.Errorf("sidecar never received %q", inv.cmd)
		}
	}
}

func TestSyncInvokeRequiresRunningSidecar(t *testing.T) {
	app := &App{sync: newSyncManager(t.TempDir())}
	if _, err := app.Invoke("sync.status", nil); err == nil || !strings.Contains(err.Error(), "unavailable") {
		t.Fatalf("Invoke(sync.status) without sidecar = %v, want unavailable error", err)
	}
}

func TestSyncBookmarkLifecycleAndStaleRefresh(t *testing.T) {
	dir := t.TempDir()
	mgr := newSyncManager(dir)

	released := 0
	mgr.resolveBookmark = func(data []byte) (string, []byte, func(), error) {
		switch string(data) {
		case "stale-bookmark":
			return "/Users/alex/Sync", []byte("refreshed-bookmark"), func() { released++ }, nil
		case "fresh-bookmark":
			return "/Users/alex/Sync", nil, func() { released++ }, nil
		default:
			return "", nil, nil, errors.New("corrupt bookmark")
		}
	}

	// Activate picked bookmark and verify file persistence with 0600 permissions.
	mgr.rememberPickedBookmark("/Users/alex/Sync", []byte("fresh-bookmark"))
	changed, rollback, err := mgr.activateBookmark("/Users/alex/Sync")
	if err != nil {
		t.Fatalf("activateBookmark: %v", err)
	}
	if !changed {
		t.Fatal("expected changed=true for initial bookmark")
	}
	info, err := os.Stat(mgr.bookmarkPath)
	if err != nil {
		t.Fatalf("stat bookmark: %v", err)
	}
	if info.Mode().Perm() != 0o600 {
		t.Fatalf("bookmark perms = %o, want 0600", info.Mode().Perm())
	}

	// Rollback releases active handle and removes newly written bookmark.
	rollback()
	if released != 1 {
		t.Fatalf("released = %d, want 1 after rollback", released)
	}
	if _, err := os.Stat(mgr.bookmarkPath); !os.IsNotExist(err) {
		t.Fatalf("bookmark still exists after rollback: %v", err)
	}
	// The picked grant survives so a retry needs no second pick.
	if mgr.pendingPath != "/Users/alex/Sync" || string(mgr.pendingBookmark) != "fresh-bookmark" {
		t.Fatalf("pending after rollback = %q %q", mgr.pendingPath, mgr.pendingBookmark)
	}

	// Stale bookmark on startup is resolved and atomically refreshed on disk.
	if err := os.WriteFile(mgr.bookmarkPath, []byte("stale-bookmark"), 0o600); err != nil {
		t.Fatal(err)
	}
	path, err := mgr.restoreBookmark()
	if err != nil {
		t.Fatalf("restoreBookmark: %v", err)
	}
	if path != "/Users/alex/Sync" {
		t.Fatalf("restored path = %q, want /Users/alex/Sync", path)
	}
	diskData, err := os.ReadFile(mgr.bookmarkPath)
	if err != nil {
		t.Fatal(err)
	}
	if string(diskData) != "refreshed-bookmark" {
		t.Fatalf("refreshed bookmark = %q, want refreshed-bookmark", diskData)
	}

	// Clearing releases the active handle and removes the file.
	mgr.clearBookmark()
	if released != 2 {
		t.Fatalf("released = %d, want 2 after clear", released)
	}
	if _, err := os.Stat(mgr.bookmarkPath); !os.IsNotExist(err) {
		t.Fatalf("bookmark still exists after clear: %v", err)
	}
}

func TestAccountListDecodesFromSyncFlagFromCore(t *testing.T) {
	app, _, _ := newFakeSidecarApp(t, func(method string, _ map[string]any) (any, error) {
		if method != "account.list" {
			return nil, errors.New("unexpected method: " + method)
		}
		return map[string]any{
			"accounts": []any{
				map[string]any{"id": "local@example.test", "email": "local@example.test", "from_sync": false},
				map[string]any{"id": "synced@example.test", "email": "synced@example.test", "from_sync": true},
			},
		}, nil
	})

	res, err := app.Invoke("account.list", nil)
	if err != nil {
		t.Fatalf("account.list: %v", err)
	}
	accounts := res.(map[string]any)["accounts"].([]Account)
	if len(accounts) != 2 {
		t.Fatalf("len(accounts) = %d, want 2", len(accounts))
	}
	if accounts[0].FromSync {
		t.Fatal("local@example.test FromSync = true, want false")
	}
	if !accounts[1].FromSync {
		t.Fatal("synced@example.test FromSync = false, want true")
	}
}

func TestSyncBookmarkCreationFailureIsAnErrorInTheSandbox(t *testing.T) {
	mgr := newSyncManager(t.TempDir())
	mgr.requireBookmark = true
	mgr.createBookmark = func(string) ([]byte, error) { return nil, errors.New("denied") }
	if _, _, err := mgr.activateBookmark("/Users/alex/Sync"); err == nil {
		t.Fatal("expected an error when no bookmark can be created")
	}
	mgr.requireBookmark = false
	if changed, _, err := mgr.activateBookmark("/Users/alex/Sync"); err != nil || changed {
		t.Fatalf("outside the sandbox: changed=%v err=%v", changed, err)
	}
}

func TestSidecarRestartKeepsTheSameSidecarRunning(t *testing.T) {
	cat, err := exec.LookPath("cat")
	if err != nil {
		t.Skip("cat not available")
	}
	s := NewSidecar(cat, io.Discard)
	if err := s.Start(nil); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(s.Close)
	for range 3 {
		if err := s.Restart(nil); err != nil {
			t.Fatalf("Restart: %v", err)
		}
	}
	// A replaced process exiting must not mark its successor stopped.
	time.Sleep(100 * time.Millisecond)
	if !s.Started() {
		t.Fatal("sidecar not running after restart")
	}
}
