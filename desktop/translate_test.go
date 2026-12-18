package meron

import (
	"context"
	"encoding/json"
	"errors"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

type memSecretStore struct {
	mu    sync.Mutex
	token string
}

func (m *memSecretStore) Get() (string, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.token, nil
}

func (m *memSecretStore) Set(tok string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.token = tok
	return nil
}

func (m *memSecretStore) Delete() error {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.token = ""
	return nil
}

type fakeMeronpanServer struct {
	t      *testing.T
	server *httptest.Server
	port   int

	mu              sync.Mutex
	validToken      string
	protocolVersion string
	pairMode        string // "approve", "deny", "timeout", "block"
	pairBlockCh     chan struct{}
	pairStartedCh   chan string
	sawOriginHeader atomic.Bool
	sawAuthHeaders  []string

	translateBlockCh chan struct{}
	htmlEnabled      atomic.Bool
	htmlCalls        atomic.Int32
}

func newFakeMeronpanServer(t *testing.T) *fakeMeronpanServer {
	t.Helper()
	f := &fakeMeronpanServer{
		t:                t,
		validToken:       "tok-secret-123",
		protocolVersion:  meronpanProtocolVersion,
		pairMode:         "approve",
		pairBlockCh:      make(chan struct{}),
		pairStartedCh:    make(chan string, 4),
		translateBlockCh: make(chan struct{}),
	}

	mcpSrv := mcp.NewServer(&mcp.Implementation{Name: "meronpan-fake", Version: "0.1.0"}, nil)
	mcp.AddTool(mcpSrv, &mcp.Tool{Name: meronpanToolCapabilities}, func(_ context.Context, _ *mcp.CallToolRequest, input meronpanCapabilitiesInput) (*mcp.CallToolResult, meronpanCapabilitiesOutput, error) {
		f.mu.Lock()
		ver := f.protocolVersion
		f.mu.Unlock()
		if input.Backend == "bergamot" && f.htmlEnabled.Load() {
			return nil, meronpanCapabilitiesOutput{ProtocolVersion: ver, Backend: &meronpanBackendRef{ID: "bergamot", Name: "Local", OnDevice: true}, OnDevice: true, Features: []string{"translate", meronpanFeatureTranslateHTML}}, nil
		}
		return nil, meronpanCapabilitiesOutput{
			ProtocolVersion: ver,
			Backend:         &meronpanBackendRef{ID: "claude", Name: "Claude Code", OnDevice: false},
			OnDevice:        false,
			Features:        []string{"translate"},
		}, nil
	})
	mcp.AddTool(mcpSrv, &mcp.Tool{Name: meronpanToolBackends}, func(_ context.Context, _ *mcp.CallToolRequest, _ meronpanBackendsInput) (*mcp.CallToolResult, meronpanBackendsOutput, error) {
		return nil, meronpanBackendsOutput{
			Backends: []meronpanBackendInfo{
				{ID: "claude", Name: "Claude Code", Available: true, OnDevice: false},
				{ID: "codex", Name: "Codex", Available: false, OnDevice: false},
			},
		}, nil
	})
	mcp.AddTool(mcpSrv, &mcp.Tool{Name: meronpanToolTranslateLanguages}, func(_ context.Context, _ *mcp.CallToolRequest, _ meronpanLanguagesInput) (*mcp.CallToolResult, meronpanLanguagesOutput, error) {
		return nil, meronpanLanguagesOutput{Tags: []string{"en", "ja", "fr"}}, nil
	})
	mcp.AddTool(mcpSrv, &mcp.Tool{Name: meronpanToolTranslateText}, func(ctx context.Context, req *mcp.CallToolRequest, in meronpanTranslateTextInput) (*mcp.CallToolResult, meronpanTranslateTextOutput, error) {
		if req != nil && req.Session != nil && req.Params != nil && req.Params.GetProgressToken() != nil {
			_ = req.Session.NotifyProgress(ctx, &mcp.ProgressNotificationParams{
				ProgressToken: req.Params.GetProgressToken(),
				Progress:      1,
				Total:         2,
			})
		}
		if in.Text == "SLOW" {
			select {
			case <-ctx.Done():
				return nil, meronpanTranslateTextOutput{}, ctx.Err()
			case <-f.translateBlockCh:
			}
		}
		if in.Text == "AUTH_ERR" {
			return nil, meronpanTranslateTextOutput{Problem: meronpanProblemAgentAuth}, nil
		}
		return nil, meronpanTranslateTextOutput{
			Text:           "[" + in.TargetLanguage + "] " + in.Text,
			SourceLanguage: "fr",
			Backend:        "claude",
		}, nil
	})

	mcp.AddTool(mcpSrv, &mcp.Tool{Name: meronpanToolTranslateHTML}, func(_ context.Context, _ *mcp.CallToolRequest, in meronpanTranslateHTMLInput) (*mcp.CallToolResult, meronpanTranslateTextOutput, error) {
		f.htmlCalls.Add(1)
		return nil, meronpanTranslateTextOutput{Text: in.HTML, SourceLanguage: "fr", Backend: "bergamot"}, nil
	})

	mcpHandler := mcp.NewStreamableHTTPHandler(func(*http.Request) *mcp.Server { return mcpSrv }, nil)

	mux := http.NewServeMux()
	mux.HandleFunc("/meronpan", func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Origin") != "" {
			f.sawOriginHeader.Store(true)
			http.Error(w, "origin rejected", http.StatusForbidden)
			return
		}
		f.mu.Lock()
		ver := f.protocolVersion
		f.mu.Unlock()
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]string{
			"app":             "meronpan",
			"version":         "0.1.0",
			"protocolVersion": ver,
		})
	})
	mux.HandleFunc("/pair", func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Origin") != "" {
			f.sawOriginHeader.Store(true)
			http.Error(w, "origin rejected", http.StatusForbidden)
			return
		}
		var body struct {
			ClientName string `json:"clientName"`
			Code       string `json:"code"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			http.Error(w, "bad json", http.StatusBadRequest)
			return
		}
		if len(body.Code) != 6 {
			http.Error(w, "bad code", http.StatusBadRequest)
			return
		}

		f.mu.Lock()
		mode := f.pairMode
		tok := f.validToken
		f.mu.Unlock()

		switch mode {
		case "deny":
			http.Error(w, "denied", http.StatusForbidden)
		case "timeout":
			http.Error(w, "timeout", http.StatusRequestTimeout)
		case "block":
			select {
			case f.pairStartedCh <- body.Code:
			default:
			}
			select {
			case <-r.Context().Done():
				return
			case <-f.pairBlockCh:
				w.Header().Set("Content-Type", "application/json")
				_ = json.NewEncoder(w).Encode(map[string]string{
					"clientId":   "client-1",
					"clientName": body.ClientName,
					"token":      tok,
				})
			}
		default:
			w.Header().Set("Content-Type", "application/json")
			_ = json.NewEncoder(w).Encode(map[string]string{
				"clientId":   "client-1",
				"clientName": body.ClientName,
				"token":      tok,
			})
		}
	})

	mux.HandleFunc("/mcp", func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Origin") != "" {
			f.sawOriginHeader.Store(true)
			http.Error(w, "origin rejected", http.StatusForbidden)
			return
		}
		auth := r.Header.Get("Authorization")
		f.mu.Lock()
		f.sawAuthHeaders = append(f.sawAuthHeaders, auth)
		tok := f.validToken
		f.mu.Unlock()

		if tok == "" || auth != "Bearer "+tok {
			http.Error(w, "unauthorized", http.StatusUnauthorized)
			return
		}
		mcpHandler.ServeHTTP(w, r)
	})

	f.server = httptest.NewServer(mux)
	f.port = f.server.Listener.Addr().(*net.TCPAddr).Port
	t.Cleanup(func() {
		f.server.CloseClientConnections()
		f.server.Close()
	})
	return f
}

func newTestTranslateApp(t *testing.T, channelKind string, port int) (*App, *memSecretStore, *[]map[string]any, *sync.Mutex) {
	t.Helper()
	var eventsMu sync.Mutex
	var events []map[string]any
	secrets := &memSecretStore{}
	app := &App{}
	app.updateChannelOnce.Do(func() {
		app.updateChannelValue = updateChannel{Kind: channelKind}
	})
	app.translate = &translateService{
		app:            app,
		manualPort:     port,
		prefsLoaded:    true,
		inFlight:       make(map[string]context.CancelFunc),
		secrets:        secrets,
		readAppInfo:    func() (meronpanAppInfo, bool) { return meronpanAppInfo{}, false },
		findBinary:     func(string) (string, bool) { return "", false },
		launchBinary:   func(string) error { return errors.New("unexpected launch") },
		launchPollTime: 400 * time.Millisecond,
		launchPollTick: 20 * time.Millisecond,
		pairTimeout:    5 * time.Second,
		emitEvent: func(name string, data any) {
			if m, ok := data.(map[string]any); ok {
				cp := map[string]any{"_event": name}
				for k, v := range m {
					cp[k] = v
				}
				eventsMu.Lock()
				events = append(events, cp)
				eventsMu.Unlock()
			}
		},
	}
	t.Cleanup(app.closeTranslate)
	return app, secrets, &events, &eventsMu
}

func TestTranslatePairAndToolCallsOverHTTPMCP(t *testing.T) {
	fake := newFakeMeronpanServer(t)
	app, secrets, events, eventsMu := newTestTranslateApp(t, channelTarball, fake.port)

	// 1. Before pairing: status is needs_pairing.
	rawStatus, err := app.Invoke("translate.status", nil)
	if err != nil {
		t.Fatalf("translate.status: %v", err)
	}
	st := rawStatus.(translateStatusOutput)
	if st.State != translateStateNeedsPairing || st.Enabled {
		t.Fatalf("expected needs_pairing, got %+v", st)
	}

	// 2. Pair (approved) -> emits 6-digit code, stores token, returns ready.
	rawPaired, err := app.Invoke("translate.pair", nil)
	if err != nil {
		t.Fatalf("translate.pair: %v", err)
	}
	paired := rawPaired.(translateStatusOutput)
	if paired.State != translateStateReady || !paired.Enabled || paired.ProtocolVersion != meronpanProtocolVersion {
		t.Fatalf("expected ready after pair, got %+v", paired)
	}
	if len(paired.Backends) != 2 || paired.Backends[0].ID != "claude" || !paired.Backends[0].Available {
		t.Fatalf("unexpected backends: %+v", paired.Backends)
	}
	if tok, _ := secrets.Get(); tok != fake.validToken {
		t.Fatalf("expected token stored in secret store")
	}

	// Verify 6-digit pairing code was emitted to frontend.
	eventsMu.Lock()
	var emittedCode string
	for _, ev := range *events {
		if ev["_event"] == "translate.pairing" && ev["state"] == "pairing" {
			emittedCode, _ = ev["code"].(string)
		}
	}
	eventsMu.Unlock()
	if len(emittedCode) != 6 {
		t.Fatalf("expected 6-digit pairing code event, got %q", emittedCode)
	}

	// 3. Languages
	rawLangs, err := app.Invoke("translate.languages", nil)
	if err != nil {
		t.Fatalf("translate.languages: %v", err)
	}
	langs := rawLangs.(meronpanLanguagesOutput)
	if !slices.Contains(langs.Tags, "en") || !slices.Contains(langs.Tags, "ja") {
		t.Fatalf("unexpected languages: %+v", langs.Tags)
	}

	// 4. Translate text + progress event + structured problem
	rawRes, err := app.Invoke("translate.text", map[string]any{
		"requestId":      "req-1",
		"text":           "Bonjour",
		"targetLanguage": "en",
	})
	if err != nil {
		t.Fatalf("translate.text: %v", err)
	}
	res := rawRes.(meronpanTranslateTextOutput)
	if res.Problem != "" || res.Text != "[en] Bonjour" || res.SourceLanguage != "fr" || res.Backend != "claude" {
		t.Fatalf("unexpected translate result: %+v", res)
	}

	rawProb, err := app.Invoke("translate.text", map[string]any{
		"requestId":      "req-2",
		"text":           "AUTH_ERR",
		"targetLanguage": "en",
	})
	if err != nil {
		t.Fatalf("translate.text auth err: %v", err)
	}
	if prob := rawProb.(meronpanTranslateTextOutput).Problem; prob != meronpanProblemAgentAuth {
		t.Fatalf("problem = %q, want %q", prob, meronpanProblemAgentAuth)
	}

	if fake.sawOriginHeader.Load() {
		t.Fatalf("client must not send Origin header")
	}
	fake.mu.Lock()
	hasBearer := slices.Contains(fake.sawAuthHeaders, "Bearer "+fake.validToken)
	fake.mu.Unlock()
	if !hasBearer {
		t.Fatalf("expected Bearer authorization header on /mcp requests")
	}
}

func TestTranslatePairDenyTimeoutAndCancel(t *testing.T) {
	fake := newFakeMeronpanServer(t)
	app, secrets, _, _ := newTestTranslateApp(t, channelTarball, fake.port)

	// Deny
	fake.mu.Lock()
	fake.pairMode = "deny"
	fake.mu.Unlock()
	if _, err := app.Invoke("translate.pair", nil); !errors.Is(err, errMeronpanPairDenied) {
		t.Fatalf("expected errMeronpanPairDenied, got %v", err)
	}
	if tok, _ := secrets.Get(); tok != "" {
		t.Fatalf("denied pair must not store token")
	}

	// Timeout (HTTP 408)
	fake.mu.Lock()
	fake.pairMode = "timeout"
	fake.mu.Unlock()
	if _, err := app.Invoke("translate.pair", nil); !errors.Is(err, errMeronpanPairTimeout) {
		t.Fatalf("expected errMeronpanPairTimeout, got %v", err)
	}

	// Cancel via translate.pairCancel while blocked
	fake.mu.Lock()
	fake.pairMode = "block"
	fake.mu.Unlock()

	pairErrCh := make(chan error, 1)
	go func() {
		_, err := app.Invoke("translate.pair", nil)
		pairErrCh <- err
	}()

	select {
	case code := <-fake.pairStartedCh:
		if len(code) != 6 {
			t.Fatalf("unexpected pairing code %q", code)
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for POST /pair")
	}

	// While blocked, translate.status reports state=pairing with the code.
	rawSt, _ := app.Invoke("translate.status", nil)
	if st := rawSt.(translateStatusOutput); st.State != translateStatePairing || len(st.PairingCode) != 6 {
		t.Fatalf("expected pairing status while blocked, got %+v", st)
	}

	if _, err := app.Invoke("translate.pairCancel", nil); err != nil {
		t.Fatalf("translate.pairCancel: %v", err)
	}
	select {
	case err := <-pairErrCh:
		if err == nil {
			t.Fatalf("expected cancelled pair to return error")
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("translate.pair did not cancel promptly")
	}
}

func TestTranslate401ClearsTokenAndReportsNeedsPairing(t *testing.T) {
	fake := newFakeMeronpanServer(t)
	app, secrets, _, _ := newTestTranslateApp(t, channelTarball, fake.port)
	_ = secrets.Set("revoked-token")

	// Status hits /mcp -> 401 -> deletes token and reports needs_pairing.
	rawSt, err := app.Invoke("translate.status", nil)
	if err != nil {
		t.Fatalf("translate.status: %v", err)
	}
	st := rawSt.(translateStatusOutput)
	if st.State != translateStateNeedsPairing || st.Enabled {
		t.Fatalf("expected needs_pairing after 401, got %+v", st)
	}
	if tok, _ := secrets.Get(); tok != "" {
		t.Fatalf("expected revoked token to be deleted on 401, still have %q", tok)
	}
}

func TestTranslateProtocolMismatchReportsIncompatible(t *testing.T) {
	fake := newFakeMeronpanServer(t)
	fake.mu.Lock()
	fake.protocolVersion = "99"
	fake.mu.Unlock()

	app, secrets, _, _ := newTestTranslateApp(t, channelTarball, fake.port)
	_ = secrets.Set(fake.validToken)

	rawSt, err := app.Invoke("translate.status", nil)
	if err != nil {
		t.Fatalf("translate.status: %v", err)
	}
	st := rawSt.(translateStatusOutput)
	if st.State != translateStateIncompatible || st.Enabled || st.ProtocolVersion != "99" {
		t.Fatalf("expected incompatible status, got %+v", st)
	}
}

func TestTranslateCancelAndConcurrentDistinctIDs(t *testing.T) {
	fake := newFakeMeronpanServer(t)
	app, secrets, _, _ := newTestTranslateApp(t, channelTarball, fake.port)
	_ = secrets.Set(fake.validToken)

	errA := make(chan error, 1)
	resB := make(chan meronpanTranslateTextOutput, 1)
	errB := make(chan error, 1)

	go func() {
		_, err := app.Invoke("translate.text", map[string]any{
			"requestId":      "req-a",
			"text":           "SLOW",
			"targetLanguage": "en",
		})
		errA <- err
	}()
	go func() {
		out, err := app.Invoke("translate.text", map[string]any{
			"requestId":      "req-b",
			"text":           "SLOW",
			"targetLanguage": "ja",
		})
		if err != nil {
			errB <- err
			return
		}
		resB <- out.(meronpanTranslateTextOutput)
	}()

	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		app.translate.inFlightMu.Lock()
		_, hasA := app.translate.inFlight["req-a"]
		_, hasB := app.translate.inFlight["req-b"]
		app.translate.inFlightMu.Unlock()
		if hasA && hasB {
			break
		}
		time.Sleep(5 * time.Millisecond)
	}

	if _, err := app.Invoke("translate.cancel", map[string]any{"requestId": "req-a"}); err != nil {
		t.Fatalf("translate.cancel(req-a): %v", err)
	}
	select {
	case err := <-errA:
		if err == nil {
			t.Fatalf("expected req-a to be cancelled")
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("req-a did not cancel promptly")
	}

	close(fake.translateBlockCh)
	select {
	case err := <-errB:
		t.Fatalf("req-b should not have been cancelled: %v", err)
	case out := <-resB:
		if out.Text != "[ja] SLOW" || out.Problem != "" {
			t.Fatalf("unexpected req-b output: %+v", out)
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("req-b did not complete")
	}
}

func TestTranslateMASNeverLaunches(t *testing.T) {
	// Pick a closed port.
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("listen :0: %v", err)
	}
	closedPort := ln.Addr().(*net.TCPAddr).Port
	_ = ln.Close()

	app, _, _, _ := newTestTranslateApp(t, channelMAS, closedPort)
	var launchCalls atomic.Int32
	app.translate.findBinary = func(string) (string, bool) { return "/Applications/Meronpan.app/Contents/MacOS/Meronpan", true }
	app.translate.launchBinary = func(string) error {
		launchCalls.Add(1)
		return nil
	}

	rawSt, err := app.Invoke("translate.status", nil)
	if err != nil {
		t.Fatalf("translate.status on MAS: %v", err)
	}
	st := rawSt.(translateStatusOutput)
	if st.State != translateStateNotRunning || !st.IsMAS {
		t.Fatalf("expected not_running on MAS, got %+v", st)
	}

	// Explicit translate.launch must ALSO never launch on MAS.
	if _, err := app.Invoke("translate.launch", nil); err != nil {
		t.Fatalf("translate.launch on MAS: %v", err)
	}
	if launchCalls.Load() != 0 {
		t.Fatalf("MAS must never launch meronpan, got %d launch calls", launchCalls.Load())
	}
}

func TestTranslateDiscoveryAndLaunch(t *testing.T) {
	// Closed port + no binary -> not_installed
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("listen :0: %v", err)
	}
	closedPort := ln.Addr().(*net.TCPAddr).Port
	_ = ln.Close()

	app, _, _, _ := newTestTranslateApp(t, channelTarball, closedPort)
	rawSt, _ := app.Invoke("translate.status", nil)
	if st := rawSt.(translateStatusOutput); st.State != translateStateNotInstalled {
		t.Fatalf("expected not_installed, got %+v", st)
	}

	// Binary found but not running: translate.status is passive (must not launch)
	// and reports not_running.
	var launchedPath string
	var launchCalls atomic.Int32
	var probeReady atomic.Bool
	app.translate.findBinary = func(string) (string, bool) { return "/usr/bin/meronpan", true }
	app.translate.launchBinary = func(p string) error {
		launchCalls.Add(1)
		launchedPath = p
		probeReady.Store(true)
		return nil
	}
	app.translate.probePortFn = func(context.Context, int) meronpanProbeResult {
		if probeReady.Load() {
			return probeMeronpan
		}
		return probeUnreachable
	}

	rawSt, _ = app.Invoke("translate.status", nil)
	if st := rawSt.(translateStatusOutput); st.State != translateStateNotRunning {
		t.Fatalf("expected not_running on passive status, got %+v", st)
	}
	if launchCalls.Load() != 0 {
		t.Fatalf("translate.status must not launch meronpan, got %d launch calls", launchCalls.Load())
	}

	// Explicit translate.launch starts meronpan and polls -> needs_pairing.
	rawSt, _ = app.Invoke("translate.launch", nil)
	if st := rawSt.(translateStatusOutput); st.State != translateStateNeedsPairing || launchedPath != "/usr/bin/meronpan" || launchCalls.Load() != 1 {
		t.Fatalf("expected launch -> needs_pairing, got state=%q launched=%q calls=%d", st.State, launchedPath, launchCalls.Load())
	}

	// SetPort validation + update
	if _, err := app.Invoke("translate.setPort", map[string]any{"port": 80}); err == nil {
		t.Fatalf("expected error for privileged port 80")
	}
	if _, err := app.Invoke("translate.setPort", map[string]any{"port": 44000}); err != nil {
		t.Fatalf("translate.setPort(44000): %v", err)
	}
	if p, _, _, _, _ := app.translate.resolveConfig(); p != 44000 {
		t.Fatalf("port = %d, want 44000", p)
	}

	// Internal token RPCs must never be exposed via frontend Invoke.
	for _, cmd := range []string{"translate.tokenGet", "translate.tokenSet", "translate.tokenDelete"} {
		if _, err := app.Invoke(cmd, nil); err == nil {
			t.Fatalf("expected %s to be rejected by Invoke", cmd)
		}
	}
}

func TestMeronpanDiscoveryPathsPerOS(t *testing.T) {
	cases := []struct {
		name     string
		env      meronpanDiscoverEnv
		existing map[string]bool
		pathHit  string
		want     string
		wantOK   bool
	}{
		{
			name: "darwin_system_applications",
			env:  meronpanDiscoverEnv{goos: "darwin", homeDir: "/Users/alex"},
			existing: map[string]bool{
				"/Applications/Meronpan.app/Contents/MacOS/Meronpan": true,
			},
			want:   "/Applications/Meronpan.app/Contents/MacOS/Meronpan",
			wantOK: true,
		},
		{
			name: "darwin_user_applications",
			env:  meronpanDiscoverEnv{goos: "darwin", homeDir: "/Users/alex"},
			existing: map[string]bool{
				"/Users/alex/Applications/Meronpan.app/Contents/MacOS/meronpan": true,
			},
			want:   "/Users/alex/Applications/Meronpan.app/Contents/MacOS/meronpan",
			wantOK: true,
		},
		{
			name: "darwin_custom_app_bundle",
			env:  meronpanDiscoverEnv{goos: "darwin", homeDir: "/Users/alex", customPath: "/Custom/Meronpan.app"},
			existing: map[string]bool{
				"/Custom/Meronpan.app/Contents/MacOS/Meronpan": true,
			},
			want:   "/Custom/Meronpan.app/Contents/MacOS/Meronpan",
			wantOK: true,
		},
		{
			name: "linux_path_priority",
			env:  meronpanDiscoverEnv{goos: "linux", homeDir: "/home/alex"},
			existing: map[string]bool{
				"/home/alex/bin/meronpan": true,
				"/usr/bin/meronpan":       true,
			},
			pathHit: "/home/alex/bin/meronpan",
			want:    "/home/alex/bin/meronpan",
			wantOK:  true,
		},
		{
			name: "linux_local_bin_fallback",
			env:  meronpanDiscoverEnv{goos: "linux", homeDir: "/home/alex"},
			existing: map[string]bool{
				"/home/alex/.local/bin/meronpan": true,
			},
			want:   "/home/alex/.local/bin/meronpan",
			wantOK: true,
		},
		{
			name: "linux_opt_fallback",
			env:  meronpanDiscoverEnv{goos: "linux", homeDir: "/home/alex"},
			existing: map[string]bool{
				"/opt/meronpan/meronpan": true,
			},
			want:   "/opt/meronpan/meronpan",
			wantOK: true,
		},
		{
			name: "windows_localappdata",
			env: meronpanDiscoverEnv{
				goos:            "windows",
				localAppData:    `C:\Users\alex\AppData\Local`,
				programFiles:    `C:\Program Files`,
				programFilesX86: `C:\Program Files (x86)`,
			},
			existing: map[string]bool{
				`C:\Users\alex\AppData\Local\Programs\Meronpan\meronpan.exe`: true,
			},
			want:   `C:\Users\alex\AppData\Local\Programs\Meronpan\meronpan.exe`,
			wantOK: true,
		},
		{
			name: "windows_program_files",
			env: meronpanDiscoverEnv{
				goos:            "windows",
				localAppData:    `C:\Users\alex\AppData\Local`,
				programFiles:    `C:\Program Files`,
				programFilesX86: `C:\Program Files (x86)`,
			},
			existing: map[string]bool{
				`C:\Program Files\Meronpan\meronpan.exe`: true,
			},
			want:   `C:\Program Files\Meronpan\meronpan.exe`,
			wantOK: true,
		},
		{
			name:     "not_found",
			env:      meronpanDiscoverEnv{goos: "linux", homeDir: "/home/alex"},
			existing: map[string]bool{},
			want:     "",
			wantOK:   false,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			env := tc.env
			env.fileExists = func(p string) bool { return tc.existing[p] }
			env.lookPath = func(string) (string, error) {
				if tc.pathHit != "" {
					return tc.pathHit, nil
				}
				return "", errors.New("not found")
			}
			got, ok := resolveMeronpanBinary(env)
			if ok != tc.wantOK || got != tc.want {
				t.Fatalf("resolveMeronpanBinary = (%q, %v), want (%q, %v)", got, ok, tc.want, tc.wantOK)
			}
		})
	}
}

func TestTranslatePortFormat(t *testing.T) {
	if !strings.HasPrefix(meronpanToolCapabilities, "meron.") || meronpanDefaultPort != 43828 {
		t.Fatalf("unexpected protocol constants")
	}
}

func TestReadMeronpanAppInfoFrom(t *testing.T) {
	dir := t.TempDir()

	// Missing file.
	if _, ok := readMeronpanAppInfoFrom(dir + "/missing.json"); ok {
		t.Fatal("missing app.json should return false")
	}

	// Garbled JSON.
	garbled := dir + "/garbled.json"
	if err := os.WriteFile(garbled, []byte("{not json"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, ok := readMeronpanAppInfoFrom(garbled); ok {
		t.Fatal("garbled app.json should return false")
	}

	// Valid file.
	valid := dir + "/app.json"
	if err := os.WriteFile(valid, []byte(`{"executable":"/opt/meronpan/meronpan","port":44100,"version":"0.1.1","protocolVersion":"1"}`), 0o644); err != nil {
		t.Fatal(err)
	}
	info, ok := readMeronpanAppInfoFrom(valid)
	if !ok || info.Executable != "/opt/meronpan/meronpan" || info.Port != 44100 || info.Version != "0.1.1" {
		t.Fatalf("unexpected appInfo: %+v, ok=%v", info, ok)
	}

	// Out-of-range port is ignored, executable still kept.
	badPort := dir + "/badport.json"
	if err := os.WriteFile(badPort, []byte(`{"executable":"/opt/meronpan/meronpan","port":80}`), 0o644); err != nil {
		t.Fatal(err)
	}
	info, ok = readMeronpanAppInfoFrom(badPort)
	if !ok || info.Port != 0 || info.Executable != "/opt/meronpan/meronpan" {
		t.Fatalf("unexpected badPort appInfo: %+v, ok=%v", info, ok)
	}
}

func TestMeronpanDiscoveryAppJSONAndFallback(t *testing.T) {
	// app.json executable present -> wins over known paths.
	got, ok := resolveMeronpanBinary(meronpanDiscoverEnv{
		goos:    "linux",
		homeDir: "/home/alex",
		appInfo: &meronpanAppInfo{Executable: "/home/alex/Apps/Meronpan.AppImage", Port: 43828},
		fileExists: func(p string) bool {
			return p == "/home/alex/Apps/Meronpan.AppImage" || p == "/usr/bin/meronpan"
		},
		lookPath: func(string) (string, error) { return "/usr/bin/meronpan", nil },
	})
	if !ok || got != "/home/alex/Apps/Meronpan.AppImage" {
		t.Fatalf("app.json executable should win, got (%q, %v)", got, ok)
	}

	// app.json executable deleted/stale -> falls back to known paths.
	got, ok = resolveMeronpanBinary(meronpanDiscoverEnv{
		goos:    "linux",
		homeDir: "/home/alex",
		appInfo: &meronpanAppInfo{Executable: "/deleted/meronpan", Port: 43828},
		fileExists: func(p string) bool {
			return p == "/usr/bin/meronpan"
		},
		lookPath: func(string) (string, error) { return "", errors.New("not found") },
	})
	if !ok || got != "/usr/bin/meronpan" {
		t.Fatalf("stale app.json should fall back to /usr/bin/meronpan, got (%q, %v)", got, ok)
	}
}

func TestTranslatePortResolutionOrderAndMAS(t *testing.T) {
	// Order: (1) manual port -> (2) app.json port -> (3) default 43828.
	app, _, _, _ := newTestTranslateApp(t, channelTarball, 0)
	app.translate.readAppInfo = func() (meronpanAppInfo, bool) {
		return meronpanAppInfo{Executable: "/opt/meronpan/meronpan", Port: 44123}, true
	}

	port, src, _, _, _ := app.translate.resolveConfig()
	if port != 44123 || src != portSourceAppJSON {
		t.Fatalf("expected app_json port 44123, got (%d, %q)", port, src)
	}

	// Manual override wins.
	if err := app.translate.setPort(45000); err != nil {
		t.Fatalf("setPort(45000): %v", err)
	}
	port, src, _, _, _ = app.translate.resolveConfig()
	if port != 45000 || src != portSourceManual {
		t.Fatalf("expected manual port 45000, got (%d, %q)", port, src)
	}

	// setPort(0) returns to automatic.
	if err := app.translate.setPort(0); err != nil {
		t.Fatalf("setPort(0): %v", err)
	}
	port, src, _, _, _ = app.translate.resolveConfig()
	if port != 44123 || src != portSourceAppJSON {
		t.Fatalf("expected automatic app_json port 44123, got (%d, %q)", port, src)
	}

	// Without app.json -> default 43828.
	app.translate.readAppInfo = func() (meronpanAppInfo, bool) { return meronpanAppInfo{}, false }
	port, src, _, _, _ = app.translate.resolveConfig()
	if port != meronpanDefaultPort || src != portSourceDefault {
		t.Fatalf("expected default port 43828, got (%d, %q)", port, src)
	}

	// MAS never reads app.json and uses default 43828 unless manual port is set.
	masApp, _, _, _ := newTestTranslateApp(t, channelMAS, 0)
	masApp.translate.readAppInfo = func() (meronpanAppInfo, bool) {
		t.Error("MAS build must not read app.json")
		return meronpanAppInfo{Executable: "/Applications/Meronpan.app", Port: 44123}, true
	}
	port, src, _, _, appInfo := masApp.translate.resolveConfig()
	if port != meronpanDefaultPort || src != portSourceDefault || appInfo != nil {
		t.Fatalf("MAS expected default port without appInfo, got (%d, %q, %+v)", port, src, appInfo)
	}
}

func TestTranslateIdentityProbeAndPortInUse(t *testing.T) {
	// Foreign HTTP server on the port (returns 404 or non-meronpan JSON).
	foreign := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"app":"other-service"}`))
	}))
	defer foreign.Close()
	foreignPort := foreign.Listener.Addr().(*net.TCPAddr).Port

	app, _, _, _ := newTestTranslateApp(t, channelTarball, foreignPort)
	var launched atomic.Bool
	app.translate.findBinary = func(string) (string, bool) { return "/usr/bin/meronpan", true }
	app.translate.launchBinary = func(string) error {
		launched.Store(true)
		return nil
	}

	raw, err := app.Invoke("translate.status", nil)
	if err != nil {
		t.Fatalf("translate.status: %v", err)
	}
	st := raw.(translateStatusOutput)
	if st.State != translateStatePortInUse || st.Port != foreignPort || st.PortSource != portSourceManual {
		t.Fatalf("expected port_in_use on %d, got %+v", foreignPort, st)
	}

	// translate.launch must also report port_in_use and NOT launch meronpan.
	raw, err = app.Invoke("translate.launch", nil)
	if err != nil {
		t.Fatalf("translate.launch: %v", err)
	}
	if st := raw.(translateStatusOutput); st.State != translateStatePortInUse {
		t.Fatalf("expected port_in_use on launch, got %+v", st)
	}
	if launched.Load() {
		t.Fatal("must not launch meronpan when port is in use by another app")
	}

	// Real Meronpan identity server -> probeMeronpan.
	fake := newFakeMeronpanServer(t)
	if res := probeMeronpanIdentity(context.Background(), nil, fake.port); res != probeMeronpan {
		t.Fatalf("probeMeronpanIdentity(fake) = %v, want probeMeronpan", res)
	}
	if res := probeMeronpanIdentity(context.Background(), nil, foreignPort); res != probePortInUse {
		t.Fatalf("probeMeronpanIdentity(foreign) = %v, want probePortInUse", res)
	}
}

// Meronpan v0.1.0 predates GET /meronpan: it answers 404, but with the
// Cache-Control: no-store header its server sets on every response. That must
// read as an outdated Meronpan ("update it"), not as another app on the port,
// while a plain 404 from some other server stays port_in_use.
func TestProbeMeronpanIdentityRecognisesOutdatedMeronpan(t *testing.T) {
	portOf := func(srv *httptest.Server) int {
		u, err := url.Parse(srv.URL)
		if err != nil {
			t.Fatal(err)
		}
		p, err := strconv.Atoi(u.Port())
		if err != nil {
			t.Fatal(err)
		}
		return p
	}

	old := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Cache-Control", "no-store")
		http.NotFound(w, r)
	}))
	defer old.Close()
	if res := probeMeronpanIdentity(context.Background(), nil, portOf(old)); res != probeOutdatedMeronpan {
		t.Fatalf("v0.1.0-style 404 = %v, want probeOutdatedMeronpan", res)
	}

	other := httptest.NewServer(http.NotFoundHandler())
	defer other.Close()
	if res := probeMeronpanIdentity(context.Background(), nil, portOf(other)); res != probePortInUse {
		t.Fatalf("plain 404 = %v, want probePortInUse", res)
	}

	app, _, _, _ := newTestTranslateApp(t, "", 43828)
	app.translate.probePortFn = func(context.Context, int) meronpanProbeResult { return probeOutdatedMeronpan }
	raw, _ := app.Invoke("translate.status", nil)
	if st := raw.(translateStatusOutput); st.State != translateStateIncompatible {
		t.Fatalf("status with outdated Meronpan = %+v, want %q", st, translateStateIncompatible)
	}
}

func TestTranslateHTMLRequiresLocalCapability(t *testing.T) {
	fake := newFakeMeronpanServer(t)
	app, secrets, _, _ := newTestTranslateApp(t, channelTarball, fake.port)
	_ = secrets.Set(fake.validToken)
	html := `<p><span data-i="0">Bonjour</span></p>`
	call := func(backend string) meronpanTranslateTextOutput {
		t.Helper()
		out, err := app.Invoke("translate.html", map[string]any{
			"requestId": "html-test", "html": html, "targetLanguage": "es", "backend": backend,
		})
		if err != nil {
			t.Fatal(err)
		}
		return out.(meronpanTranslateTextOutput)
	}
	if out := call("claude"); out.Problem != meronpanProblemAgentNotFound {
		t.Fatalf("cloud backend not rejected: %+v", out)
	}
	if out := call("bergamot"); out.Problem != meronpanProblemAgentNotFound {
		t.Fatalf("old server not rejected: %+v", out)
	}
	if fake.htmlCalls.Load() != 0 {
		t.Fatal("HTML sent without capability")
	}
	fake.htmlEnabled.Store(true)
	if out := call("bergamot"); out.Problem != "" || out.Backend != "bergamot" || out.Text != html {
		t.Fatalf("unexpected HTML response: %+v", out)
	}
	if fake.htmlCalls.Load() != 1 {
		t.Fatal("expected one HTML call")
	}
}
