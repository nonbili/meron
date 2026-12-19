package meron

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/big"
	"net"
	"net/http"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/google/uuid"
	"github.com/modelcontextprotocol/go-sdk/mcp"
	wailsRuntime "meron/internal/desktopruntime"
)

type translateState string

const (
	translateStateNotInstalled translateState = "not_installed"
	translateStateNotRunning   translateState = "not_running"
	translateStatePortInUse    translateState = "port_in_use"
	translateStateNeedsPairing translateState = "needs_pairing"
	translateStatePairing      translateState = "pairing"
	translateStateIncompatible translateState = "incompatible"
	translateStateReady        translateState = "ready"
)

const (
	portSourceManual  = "manual"
	portSourceAppJSON = "app_json"
	portSourceDefault = "default"
)

type meronpanProbeResult int

const (
	probeUnreachable meronpanProbeResult = iota
	probeMeronpan
	probePortInUse
	// probeOutdatedMeronpan is a Meronpan from before GET /meronpan existed
	// (v0.1.0): it answers 404, but with the Cache-Control: no-store header its
	// HTTP server sets on every response. It is told to update, not reported as
	// another app on the port.
	probeOutdatedMeronpan
)

const (
	prefKeyMeronpanPort      = "meronpan_port"
	prefKeyMeronpanPath      = "meronpan_path"
	prefKeyMeronpanWasPaired = "meronpan_was_paired"

	meronpanLaunchPollTimeout  = 5 * time.Second
	meronpanLaunchPollInterval = 150 * time.Millisecond
	meronpanPairTimeout        = 2 * time.Minute
	meronpanProbeTimeout       = 250 * time.Millisecond
)

var (
	errMeronpanUnauthorized = errors.New("meronpan unauthorized")
	errMeronpanPairDenied   = errors.New("pairing denied in Meronpan")
	errMeronpanPairTimeout  = errors.New("pairing timed out")
)

type translateStatusOutput struct {
	State           translateState        `json:"state"`
	Enabled         bool                  `json:"enabled"`
	Port            int                   `json:"port"`
	PortSource      string                `json:"portSource,omitempty"`
	IsMAS           bool                  `json:"isMAS,omitempty"`
	WasPaired       bool                  `json:"wasPaired,omitempty"`
	PairingCode     string                `json:"pairingCode,omitempty"`
	ProtocolVersion string                `json:"protocolVersion,omitempty"`
	Backend         *meronpanBackendRef   `json:"backend,omitempty"`
	OnDevice        bool                  `json:"onDevice"`
	Features        []string              `json:"features,omitempty"`
	Backends        []meronpanBackendInfo `json:"backends"`
	Error           string                `json:"error,omitempty"`
}

// translateSecretStore abstracts OS keyring persistence for the meronpan bearer
// token (implemented via meron-core's sidecar in production, in-memory in tests).
type translateSecretStore interface {
	Get() (string, error)
	Set(token string) error
	Delete() error
}

type sidecarTokenStore struct {
	app *App
}

func (s sidecarTokenStore) Get() (string, error) {
	if s.app == nil || s.app.sidecar == nil || !s.app.sidecar.Started() {
		return "", nil
	}
	res, err := s.app.sidecar.Call("translate.tokenGet", map[string]any{})
	if err != nil {
		return "", err
	}
	if m, ok := res.(map[string]any); ok {
		return strings.TrimSpace(jsonString(m["token"])), nil
	}
	return "", nil
}

func (s sidecarTokenStore) Set(token string) error {
	if s.app == nil || s.app.sidecar == nil || !s.app.sidecar.Started() {
		return nil
	}
	_, err := s.app.sidecar.Call("translate.tokenSet", map[string]any{"token": token})
	return err
}

func (s sidecarTokenStore) Delete() error {
	if s.app == nil || s.app.sidecar == nil || !s.app.sidecar.Started() {
		return nil
	}
	_, err := s.app.sidecar.Call("translate.tokenDelete", map[string]any{})
	return err
}

type meronpanRoundTripper struct {
	base           http.RoundTripper
	getToken       func() string
	onUnauthorized func()
	sawUnauth      *atomic.Bool
}

func (rt *meronpanRoundTripper) RoundTrip(req *http.Request) (*http.Response, error) {
	clone := req.Clone(req.Context())
	clone.Header.Del("Origin")
	if rt.getToken != nil {
		if tok := rt.getToken(); tok != "" {
			clone.Header.Set("Authorization", "Bearer "+tok)
		}
	}
	base := rt.base
	if base == nil {
		base = http.DefaultTransport
	}
	resp, err := base.RoundTrip(clone)
	if err != nil {
		return nil, err
	}
	if resp.StatusCode == http.StatusUnauthorized {
		if rt.sawUnauth != nil {
			rt.sawUnauth.Store(true)
		}
		if rt.onUnauthorized != nil {
			rt.onUnauthorized()
		}
	}
	return resp, nil
}

type translateService struct {
	app *App

	mu          sync.Mutex
	manualPort  int // 0 = automatic (app.json -> default 43828)
	customPath  string
	wasPaired   bool
	prefsLoaded bool

	token       string
	tokenLoaded bool

	clientSess   *mcp.ClientSession
	sessionPort  int
	sessionToken string
	closed       bool

	pairMu      sync.Mutex
	pairingCode string
	pairCancel  context.CancelFunc

	inFlightMu sync.Mutex
	inFlight   map[string]context.CancelFunc

	// Injectable hooks for tests.
	secrets        translateSecretStore
	readAppInfo    func() (meronpanAppInfo, bool)
	findBinary     func(customPath string) (string, bool)
	launchBinary   func(binPath string) error
	probePortFn    func(ctx context.Context, port int) meronpanProbeResult
	httpTransport  http.RoundTripper
	launchPollTime time.Duration
	launchPollTick time.Duration
	pairTimeout    time.Duration
	emitEvent      func(name string, data any)
}

func (a *App) translateIsMAS() bool {
	return a.updateChannel().Kind == channelMAS
}

func (a *App) translateSvc() *translateService {
	a.translateMu.Lock()
	defer a.translateMu.Unlock()
	if a.translate == nil {
		svc := &translateService{
			app:            a,
			inFlight:       make(map[string]context.CancelFunc),
			secrets:        sidecarTokenStore{app: a},
			readAppInfo:    readMeronpanAppInfo,
			launchBinary:   launchMeronpanDetached,
			launchPollTime: meronpanLaunchPollTimeout,
			launchPollTick: meronpanLaunchPollInterval,
			pairTimeout:    meronpanPairTimeout,
			emitEvent: func(name string, data any) {
				if a.ctx != nil {
					wailsRuntime.EventsEmit(a.ctx, name, data)
				}
			},
		}
		a.translate = svc
	}
	return a.translate
}

func (a *App) closeTranslate() {
	a.translateMu.Lock()
	svc := a.translate
	a.translateMu.Unlock()
	if svc != nil {
		svc.close()
	}
}

func (s *translateService) close() {
	s.pairMu.Lock()
	if s.pairCancel != nil {
		s.pairCancel()
		s.pairCancel = nil
	}
	s.pairingCode = ""
	s.pairMu.Unlock()

	s.inFlightMu.Lock()
	for id, cancel := range s.inFlight {
		cancel()
		delete(s.inFlight, id)
	}
	s.inFlightMu.Unlock()

	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return
	}
	s.closed = true
	sess := s.clientSess
	s.clientSess = nil
	s.mu.Unlock()

	if sess != nil {
		_ = sess.Close()
	}
}

func (s *translateService) loadPrefsLocked() {
	if s.prefsLoaded {
		return
	}
	if s.app == nil || s.app.sidecar == nil || !s.app.sidecar.Started() {
		return
	}
	s.prefsLoaded = true
	res, err := s.app.coreCommand("app.prefsGet", map[string]any{
		"keys": []string{prefKeyMeronpanPort, prefKeyMeronpanPath, prefKeyMeronpanWasPaired},
	})
	if err != nil {
		return
	}
	resMap, _ := res.(map[string]any)
	prefs, _ := resMap["prefs"].(map[string]any)
	if prefs == nil {
		return
	}
	if p := translatePortArg(prefs[prefKeyMeronpanPort]); p >= 1024 && p <= 65535 {
		s.manualPort = p
	}
	if cp := strings.TrimSpace(jsonString(prefs[prefKeyMeronpanPath])); cp != "" {
		s.customPath = cp
	}
	if wp, ok := prefs[prefKeyMeronpanWasPaired].(bool); ok {
		s.wasPaired = wp
	}
}

func (s *translateService) loadAppInfo() *meronpanAppInfo {
	if s.isMAS() {
		return nil
	}
	readFn := s.readAppInfo
	if readFn == nil {
		readFn = readMeronpanAppInfo
	}
	info, ok := readFn()
	if !ok {
		return nil
	}
	return &info
}

func (s *translateService) resolveConfig() (port int, portSource string, customPath string, wasPaired bool, appInfo *meronpanAppInfo) {
	s.mu.Lock()
	s.loadPrefsLocked()
	manualPort := s.manualPort
	customPath = s.customPath
	wasPaired = s.wasPaired
	s.mu.Unlock()

	appInfo = s.loadAppInfo()

	if manualPort >= 1024 && manualPort <= 65535 {
		return manualPort, portSourceManual, customPath, wasPaired, appInfo
	}
	if appInfo != nil && appInfo.Port >= 1024 && appInfo.Port <= 65535 {
		return appInfo.Port, portSourceAppJSON, customPath, wasPaired, appInfo
	}
	return meronpanDefaultPort, portSourceDefault, customPath, wasPaired, appInfo
}

func (s *translateService) loadToken() string {
	s.mu.Lock()
	if s.tokenLoaded {
		tok := s.token
		s.mu.Unlock()
		return tok
	}
	secrets := s.secrets
	s.mu.Unlock()

	var tok string
	if secrets != nil {
		if loaded, err := secrets.Get(); err == nil {
			tok = strings.TrimSpace(loaded)
		}
	}

	s.mu.Lock()
	if !s.tokenLoaded {
		s.token = tok
		s.tokenLoaded = true
	}
	out := s.token
	s.mu.Unlock()
	return out
}

func (s *translateService) storeToken(token string) error {
	token = strings.TrimSpace(token)
	s.mu.Lock()
	s.token = token
	s.tokenLoaded = true
	s.wasPaired = true
	secrets := s.secrets
	oldSess := s.clientSess
	s.clientSess = nil
	s.mu.Unlock()

	if oldSess != nil {
		_ = oldSess.Close()
	}
	if s.app != nil && s.app.sidecar != nil && s.app.sidecar.Started() {
		_, _ = s.app.coreCommand("app.prefsSet", map[string]any{
			"key":   prefKeyMeronpanWasPaired,
			"value": true,
		})
	}
	if secrets != nil {
		return secrets.Set(token)
	}
	return nil
}

func (s *translateService) clearToken() {
	s.mu.Lock()
	s.token = ""
	s.tokenLoaded = true
	secrets := s.secrets
	oldSess := s.clientSess
	s.clientSess = nil
	s.mu.Unlock()

	if oldSess != nil {
		_ = oldSess.Close()
	}
	if secrets != nil {
		_ = secrets.Delete()
	}
}

func (s *translateService) dropSession() {
	s.mu.Lock()
	oldSess := s.clientSess
	s.clientSess = nil
	s.mu.Unlock()
	if oldSess != nil {
		_ = oldSess.Close()
	}
}

func (s *translateService) setPort(port int) error {
	if port != 0 && (port < 1024 || port > 65535) {
		return fmt.Errorf("port must be between 1024 and 65535")
	}
	s.mu.Lock()
	s.manualPort = port
	s.prefsLoaded = true
	oldSess := s.clientSess
	s.clientSess = nil
	s.mu.Unlock()

	if oldSess != nil {
		_ = oldSess.Close()
	}
	if s.app != nil && s.app.sidecar != nil && s.app.sidecar.Started() {
		_, err := s.app.coreCommand("app.prefsSet", map[string]any{
			"key":   prefKeyMeronpanPort,
			"value": port,
		})
		return err
	}
	return nil
}

func (s *translateService) isMAS() bool {
	return s.app != nil && s.app.translateIsMAS()
}

func probeMeronpanIdentity(ctx context.Context, transport http.RoundTripper, port int) meronpanProbeResult {
	probeCtx, cancel := context.WithTimeout(ctx, meronpanProbeTimeout)
	defer cancel()

	req, err := http.NewRequestWithContext(probeCtx, http.MethodGet, fmt.Sprintf("http://127.0.0.1:%d/meronpan", port), nil)
	if err != nil {
		return probeUnreachable
	}
	req.Header.Del("Origin")

	client := &http.Client{Transport: transport}
	resp, err := client.Do(req)
	if err != nil {
		var opErr *net.OpError
		if errors.As(err, &opErr) && opErr.Op == "dial" {
			return probeUnreachable
		}
		// If the context expired before connecting, check if anything is
		// listening; if a non-HTTP server accepted the TCP connection and spoke
		// non-HTTP, that's a foreign responder on the port.
		if errors.Is(err, context.DeadlineExceeded) || errors.Is(err, context.Canceled) {
			return probeUnreachable
		}
		return probePortInUse
	}
	defer func() { _ = resp.Body.Close() }()

	if resp.StatusCode == http.StatusNotFound && resp.Header.Get("Cache-Control") == "no-store" {
		return probeOutdatedMeronpan
	}
	if resp.StatusCode != http.StatusOK {
		return probePortInUse
	}
	var body struct {
		App string `json:"app"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 4096)).Decode(&body); err != nil {
		return probePortInUse
	}
	if body.App != "meronpan" {
		return probePortInUse
	}
	return probeMeronpan
}

func (s *translateService) probe(ctx context.Context, port int) meronpanProbeResult {
	if s.probePortFn != nil {
		return s.probePortFn(ctx, port)
	}
	return probeMeronpanIdentity(ctx, s.httpTransport, port)
}

// ensureReachable probes port for Meronpan. When allowLaunch is true and we are
// not on MAS, it discovers and launches meronpan --background and polls briefly.
// Returns (probeResult, installed, launchErr).
func (s *translateService) ensureReachable(ctx context.Context, allowLaunch bool) (meronpanProbeResult, bool, error) {
	port, _, customPath, _, appInfo := s.resolveConfig()
	res := s.probe(ctx, port)
	if res == probeMeronpan {
		return probeMeronpan, true, nil
	}
	if res == probePortInUse {
		return probePortInUse, false, nil
	}
	if res == probeOutdatedMeronpan {
		return probeOutdatedMeronpan, true, nil
	}
	if s.isMAS() {
		return probeUnreachable, false, nil
	}
	var (
		binPath string
		found   bool
	)
	if s.findBinary != nil {
		binPath, found = s.findBinary(customPath)
	} else {
		binPath, found = findMeronpanBinaryWithInfo(customPath, appInfo)
	}
	if !found {
		return probeUnreachable, false, nil
	}
	if !allowLaunch {
		return probeUnreachable, true, nil
	}
	launch := s.launchBinary
	if launch == nil {
		launch = launchMeronpanDetached
	}
	if err := launch(binPath); err != nil {
		return probeUnreachable, true, err
	}

	timeout := s.launchPollTime
	if timeout <= 0 {
		timeout = meronpanLaunchPollTimeout
	}
	tick := s.launchPollTick
	if tick <= 0 {
		tick = meronpanLaunchPollInterval
	}
	deadline := time.Now().Add(timeout)
	for {
		if r := s.probe(ctx, port); r != probeUnreachable {
			return r, true, nil
		}
		if time.Now().After(deadline) {
			return probeUnreachable, true, errors.New("meronpan did not start listening in time")
		}
		select {
		case <-ctx.Done():
			return probeUnreachable, true, ctx.Err()
		case <-time.After(tick):
		}
	}
}

func (s *translateService) ensureClient(ctx context.Context) (*mcp.ClientSession, *atomic.Bool, error) {
	token := s.loadToken()
	if token == "" {
		return nil, nil, errMeronpanUnauthorized
	}
	port, _, _, _, _ := s.resolveConfig()

	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return nil, nil, errors.New("translation service closed")
	}
	if s.clientSess != nil && s.sessionPort == port && s.sessionToken == token {
		sess := s.clientSess
		s.mu.Unlock()
		return sess, &atomic.Bool{}, nil
	}
	oldSess := s.clientSess
	s.clientSess = nil
	s.mu.Unlock()

	if oldSess != nil {
		_ = oldSess.Close()
	}

	sawUnauth := &atomic.Bool{}
	rt := &meronpanRoundTripper{
		base: s.httpTransport,
		getToken: func() string {
			return s.loadToken()
		},
		onUnauthorized: func() {
			s.clearToken()
		},
		sawUnauth: sawUnauth,
	}
	httpClient := &http.Client{Transport: rt}

	endpoint := fmt.Sprintf("http://127.0.0.1:%d/mcp", port)
	transport := &mcp.StreamableClientTransport{
		Endpoint:   endpoint,
		HTTPClient: httpClient,
	}
	client := mcp.NewClient(&mcp.Implementation{
		Name:    "meron-desktop",
		Version: appVersion(),
	}, &mcp.ClientOptions{
		ProgressNotificationHandler: func(_ context.Context, req *mcp.ProgressNotificationClientRequest) {
			if req == nil || req.Params == nil || s.emitEvent == nil {
				return
			}
			reqID, _ := req.Params.ProgressToken.(string)
			if reqID == "" {
				return
			}
			s.emitEvent("translate.progress", map[string]any{
				"requestId": reqID,
				"progress":  req.Params.Progress,
				"total":     req.Params.Total,
			})
		},
	})

	sess, err := client.Connect(ctx, transport, nil)
	if err != nil {
		if sawUnauth.Load() || isHTTPUnauthorizedErr(err) {
			s.clearToken()
			return nil, sawUnauth, errMeronpanUnauthorized
		}
		return nil, sawUnauth, err
	}

	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		_ = sess.Close()
		return nil, sawUnauth, errors.New("translation service closed")
	}
	s.clientSess = sess
	s.sessionPort = port
	s.sessionToken = token
	s.mu.Unlock()

	return sess, sawUnauth, nil
}

func isHTTPUnauthorizedErr(err error) bool {
	if err == nil {
		return false
	}
	if errors.Is(err, errMeronpanUnauthorized) {
		return true
	}
	msg := err.Error()
	return strings.Contains(msg, "401") || strings.Contains(strings.ToLower(msg), "unauthorized")
}

func (s *translateService) status(ctx context.Context, requestedBackend string, allowLaunch bool) translateStatusOutput {
	port, portSource, _, wasPaired, _ := s.resolveConfig()
	base := translateStatusOutput{
		Port:       port,
		PortSource: portSource,
		IsMAS:      s.isMAS(),
		WasPaired:  wasPaired,
		Backends:   []meronpanBackendInfo{},
	}

	// If a pairing flow is actively waiting for user approval in meronpan,
	// report it immediately with the active verification code.
	s.pairMu.Lock()
	code := s.pairingCode
	s.pairMu.Unlock()
	if code != "" {
		base.State = translateStatePairing
		base.PairingCode = code
		return base
	}

	probeRes, installed, launchErr := s.ensureReachable(ctx, allowLaunch)
	if probeRes == probePortInUse {
		base.State = translateStatePortInUse
		return base
	}
	if probeRes == probeOutdatedMeronpan {
		base.State = translateStateIncompatible
		return base
	}
	if probeRes != probeMeronpan {
		if s.isMAS() || installed {
			base.State = translateStateNotRunning
			if launchErr != nil {
				base.Error = launchErr.Error()
			}
		} else {
			base.State = translateStateNotInstalled
		}
		return base
	}

	if s.loadToken() == "" {
		base.State = translateStateNeedsPairing
		return base
	}

	session, _, err := s.ensureClient(ctx)
	if err != nil {
		if errors.Is(err, errMeronpanUnauthorized) {
			base.State = translateStateNeedsPairing
			return base
		}
		s.dropSession()
		base.State = translateStateNotRunning
		base.Error = err.Error()
		return base
	}

	capsOut, err := s.callToolCapabilities(ctx, session, requestedBackend)
	if err != nil {
		if errors.Is(err, errMeronpanUnauthorized) {
			base.State = translateStateNeedsPairing
			return base
		}
		s.dropSession()
		base.State = translateStateNotRunning
		base.Error = err.Error()
		return base
	}

	if capsOut.ProtocolVersion != meronpanProtocolVersion {
		base.State = translateStateIncompatible
		base.ProtocolVersion = capsOut.ProtocolVersion
		return base
	}

	backendsOut, err := callTranslateTool[meronpanBackendsOutput](ctx, session, meronpanToolBackends, meronpanBackendsInput{}, "")
	if err != nil {
		if isHTTPUnauthorizedErr(err) {
			s.clearToken()
			base.State = translateStateNeedsPairing
			return base
		}
		s.dropSession()
		base.State = translateStateNotRunning
		base.Error = err.Error()
		return base
	}

	backends := backendsOut.Backends
	if backends == nil {
		backends = []meronpanBackendInfo{}
	}
	base.State = translateStateReady
	base.Enabled = true
	base.ProtocolVersion = capsOut.ProtocolVersion
	base.Backend = capsOut.Backend
	base.OnDevice = capsOut.OnDevice
	base.Features = capsOut.Features
	base.Backends = backends
	return base
}

func (s *translateService) callToolCapabilities(ctx context.Context, session *mcp.ClientSession, requestedBackend string) (meronpanCapabilitiesOutput, error) {
	out, err := callTranslateTool[meronpanCapabilitiesOutput](ctx, session, meronpanToolCapabilities, meronpanCapabilitiesInput{
		Backend: requestedBackend,
	}, "")
	if err != nil && isHTTPUnauthorizedErr(err) {
		s.clearToken()
		return meronpanCapabilitiesOutput{}, errMeronpanUnauthorized
	}
	return out, err
}

func (s *translateService) languages(ctx context.Context) (meronpanLanguagesOutput, error) {
	probeRes, _, err := s.ensureReachable(ctx, true)
	if probeRes != probeMeronpan {
		if probeRes == probePortInUse {
			return meronpanLanguagesOutput{Tags: []string{}}, errors.New("another app is using Meronpan's port")
		}
		if err != nil {
			return meronpanLanguagesOutput{Tags: []string{}}, err
		}
		return meronpanLanguagesOutput{Tags: []string{}}, errors.New("meronpan is not running")
	}
	session, _, err := s.ensureClient(ctx)
	if err != nil {
		return meronpanLanguagesOutput{Tags: []string{}}, err
	}
	out, err := callTranslateTool[meronpanLanguagesOutput](ctx, session, meronpanToolTranslateLanguages, meronpanLanguagesInput{}, "")
	if err != nil {
		if isHTTPUnauthorizedErr(err) {
			s.clearToken()
			return meronpanLanguagesOutput{Tags: []string{}}, errMeronpanUnauthorized
		}
		s.dropSession()
		return meronpanLanguagesOutput{Tags: []string{}}, err
	}
	if out.Tags == nil {
		out.Tags = []string{}
	}
	return out, nil
}

func (s *translateService) translateText(ctx context.Context, requestID string, input meronpanTranslateTextInput) (meronpanTranslateTextOutput, error) {
	return s.translateTool(ctx, requestID, meronpanToolTranslateText, input)
}

func (s *translateService) translateHTML(ctx context.Context, requestID string, input meronpanTranslateHTMLInput) (meronpanTranslateTextOutput, error) {
	if input.Backend != "bergamot" {
		return meronpanTranslateTextOutput{Problem: meronpanProblemAgentNotFound}, nil
	}
	return s.translateTool(ctx, requestID, meronpanToolTranslateHTML, input)
}

func (s *translateService) translateTool(ctx context.Context, requestID string, tool string, input any) (meronpanTranslateTextOutput, error) {
	probeRes, _, err := s.ensureReachable(ctx, true)
	if probeRes != probeMeronpan {
		if probeRes == probePortInUse {
			return meronpanTranslateTextOutput{}, errors.New("another app is using Meronpan's port")
		}
		if err != nil {
			return meronpanTranslateTextOutput{}, err
		}
		return meronpanTranslateTextOutput{}, errors.New("meronpan is not running")
	}
	session, _, err := s.ensureClient(ctx)
	if err != nil {
		return meronpanTranslateTextOutput{}, err
	}

	callCtx, cancel := context.WithCancel(ctx)
	s.inFlightMu.Lock()
	if prev, ok := s.inFlight[requestID]; ok {
		prev()
	}
	s.inFlight[requestID] = cancel
	s.inFlightMu.Unlock()
	defer func() {
		cancel()
		s.inFlightMu.Lock()
		delete(s.inFlight, requestID)
		s.inFlightMu.Unlock()
	}()

	if tool == meronpanToolTranslateHTML {
		caps, err := s.callToolCapabilities(callCtx, session, "bergamot")
		if err != nil {
			return meronpanTranslateTextOutput{}, err
		}
		if caps.ProtocolVersion != meronpanProtocolVersion || !caps.OnDevice || caps.Backend == nil || !caps.Backend.OnDevice ||
			caps.Backend.ID != "bergamot" || !slices.Contains(caps.Features, meronpanFeatureTranslateHTML) {
			return meronpanTranslateTextOutput{Problem: meronpanProblemAgentNotFound}, nil
		}
	}
	out, err := callTranslateTool[meronpanTranslateTextOutput](callCtx, session, tool, input, requestID)
	if err != nil {
		if isHTTPUnauthorizedErr(err) {
			s.clearToken()
			return meronpanTranslateTextOutput{}, errMeronpanUnauthorized
		}
		if callCtx.Err() == nil {
			s.dropSession()
		}
		return meronpanTranslateTextOutput{}, err
	}
	return out, nil
}

func (s *translateService) cancel(requestID string) {
	s.inFlightMu.Lock()
	cancel, ok := s.inFlight[requestID]
	delete(s.inFlight, requestID)
	s.inFlightMu.Unlock()
	if ok {
		cancel()
	}
}

func generatePairingCode() (string, error) {
	n, err := rand.Int(rand.Reader, big.NewInt(1_000_000))
	if err != nil {
		return "", err
	}
	return fmt.Sprintf("%06d", n.Int64()), nil
}

func (s *translateService) pair(ctx context.Context) (translateStatusOutput, error) {
	probeRes, _, launchErr := s.ensureReachable(ctx, true)
	if probeRes != probeMeronpan {
		st := s.status(ctx, "", false)
		if probeRes == probePortInUse {
			return st, errors.New("another app is using Meronpan's port")
		}
		if launchErr != nil {
			return st, launchErr
		}
		return st, errors.New("meronpan is not running")
	}

	code, err := generatePairingCode()
	if err != nil {
		return s.status(ctx, "", false), err
	}

	timeout := s.pairTimeout
	if timeout <= 0 {
		timeout = meronpanPairTimeout
	}
	pairCtx, cancel := context.WithTimeout(ctx, timeout)

	s.pairMu.Lock()
	if s.pairCancel != nil {
		s.pairCancel()
	}
	s.pairingCode = code
	s.pairCancel = cancel
	s.pairMu.Unlock()

	defer func() {
		cancel()
		s.pairMu.Lock()
		if s.pairingCode == code {
			s.pairingCode = ""
			s.pairCancel = nil
		}
		s.pairMu.Unlock()
	}()

	if s.emitEvent != nil {
		s.emitEvent("translate.pairing", map[string]any{
			"state": string(translateStatePairing),
			"code":  code,
		})
	}

	port, _, _, _, _ := s.resolveConfig()
	bodyBytes, err := json.Marshal(map[string]string{
		"clientName": "Meron",
		"code":       code,
	})
	if err != nil {
		return s.status(ctx, "", false), err
	}

	req, err := http.NewRequestWithContext(pairCtx, http.MethodPost, fmt.Sprintf("http://127.0.0.1:%d/pair", port), bytes.NewReader(bodyBytes))
	if err != nil {
		return s.status(ctx, "", false), err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Del("Origin")

	client := &http.Client{Transport: s.httpTransport}
	resp, err := client.Do(req)
	if err != nil {
		if s.emitEvent != nil {
			s.emitEvent("translate.pairing", map[string]any{"state": string(translateStateNeedsPairing)})
		}
		if errors.Is(pairCtx.Err(), context.DeadlineExceeded) {
			return translateStatusOutput{State: translateStateNeedsPairing, Port: port, Backends: []meronpanBackendInfo{}}, errMeronpanPairTimeout
		}
		return translateStatusOutput{State: translateStateNeedsPairing, Port: port, Backends: []meronpanBackendInfo{}}, err
	}
	defer func() { _ = resp.Body.Close() }()

	if resp.StatusCode == http.StatusForbidden {
		if s.emitEvent != nil {
			s.emitEvent("translate.pairing", map[string]any{"state": string(translateStateNeedsPairing)})
		}
		return translateStatusOutput{State: translateStateNeedsPairing, Port: port, Backends: []meronpanBackendInfo{}}, errMeronpanPairDenied
	}
	if resp.StatusCode == http.StatusRequestTimeout {
		if s.emitEvent != nil {
			s.emitEvent("translate.pairing", map[string]any{"state": string(translateStateNeedsPairing)})
		}
		return translateStatusOutput{State: translateStateNeedsPairing, Port: port, Backends: []meronpanBackendInfo{}}, errMeronpanPairTimeout
	}
	if resp.StatusCode != http.StatusOK {
		raw, _ := io.ReadAll(io.LimitReader(resp.Body, 4096))
		if s.emitEvent != nil {
			s.emitEvent("translate.pairing", map[string]any{"state": string(translateStateNeedsPairing)})
		}
		return translateStatusOutput{State: translateStateNeedsPairing, Port: port, Backends: []meronpanBackendInfo{}}, fmt.Errorf("pairing failed (HTTP %d): %s", resp.StatusCode, strings.TrimSpace(string(raw)))
	}

	var pairResp struct {
		ClientID   string `json:"clientId"`
		ClientName string `json:"clientName"`
		Token      string `json:"token"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 64*1024)).Decode(&pairResp); err != nil {
		return translateStatusOutput{State: translateStateNeedsPairing, Port: port, Backends: []meronpanBackendInfo{}}, fmt.Errorf("decode pair response: %w", err)
	}
	if strings.TrimSpace(pairResp.Token) == "" {
		return translateStatusOutput{State: translateStateNeedsPairing, Port: port, Backends: []meronpanBackendInfo{}}, errors.New("meronpan returned empty pairing token")
	}

	if err := s.storeToken(pairResp.Token); err != nil {
		return translateStatusOutput{State: translateStateNeedsPairing, Port: port, Backends: []meronpanBackendInfo{}}, err
	}

	// Clear active pairing code before computing final status so status() doesn't
	// short-circuit to "pairing".
	s.pairMu.Lock()
	if s.pairingCode == code {
		s.pairingCode = ""
		s.pairCancel = nil
	}
	s.pairMu.Unlock()

	st := s.status(ctx, "", false)
	if s.emitEvent != nil {
		s.emitEvent("translate.pairing", map[string]any{"state": string(st.State)})
	}
	return st, nil
}

func (s *translateService) cancelPair() {
	s.pairMu.Lock()
	cancel := s.pairCancel
	s.pairCancel = nil
	s.pairingCode = ""
	s.pairMu.Unlock()
	if cancel != nil {
		cancel()
	}
	if s.emitEvent != nil {
		s.emitEvent("translate.pairing", map[string]any{"state": string(translateStateNeedsPairing)})
	}
}

func (a *App) translateCommand(command string, payload map[string]any) (any, error) {
	switch command {
	case "translate.status":
		return a.translateSvc().status(a.baseContext(), strings.TrimSpace(jsonString(payload["backend"])), false), nil

	case "translate.launch":
		return a.translateSvc().status(a.baseContext(), strings.TrimSpace(jsonString(payload["backend"])), true), nil

	case "translate.pair":
		return a.translateSvc().pair(a.baseContext())

	case "translate.pairCancel":
		a.translateSvc().cancelPair()
		return map[string]any{"ok": true}, nil

	case "translate.forgetPairing":
		a.translateSvc().clearToken()
		return a.translateSvc().status(a.baseContext(), "", false), nil

	case "translate.setPort":
		port := translatePortArg(payload["port"])
		if err := a.translateSvc().setPort(port); err != nil {
			return nil, err
		}
		return a.translateSvc().status(a.baseContext(), "", false), nil

	case "translate.languages":
		return a.translateSvc().languages(a.baseContext())

	case "translate.text":
		reqID := strings.TrimSpace(jsonString(payload["requestId"]))
		if reqID == "" {
			reqID = uuid.NewString()
		}
		return a.translateSvc().translateText(a.baseContext(), reqID, meronpanTranslateTextInput{
			Text:           jsonString(payload["text"]),
			TargetLanguage: strings.TrimSpace(jsonString(payload["targetLanguage"])),
			Backend:        strings.TrimSpace(jsonString(payload["backend"])),
		})

	case "translate.html":
		reqID := strings.TrimSpace(jsonString(payload["requestId"]))
		if reqID == "" {
			reqID = uuid.NewString()
		}
		return a.translateSvc().translateHTML(a.baseContext(), reqID, meronpanTranslateHTMLInput{
			HTML: jsonString(payload["html"]), TargetLanguage: strings.TrimSpace(jsonString(payload["targetLanguage"])),
			Backend: strings.TrimSpace(jsonString(payload["backend"])),
		})

	case "translate.cancel":
		reqID := strings.TrimSpace(jsonString(payload["requestId"]))
		if reqID != "" {
			a.translateSvc().cancel(reqID)
		}
		return map[string]any{"ok": true}, nil
	}
	return nil, fmt.Errorf("unknown translate command %q", command)
}

func translatePortArg(v any) int {
	switch n := v.(type) {
	case int:
		return n
	case int64:
		return int(n)
	case float64:
		return int(n)
	case json.Number:
		if i, err := n.Int64(); err == nil {
			return int(i)
		}
	}
	return 0
}

func (a *App) baseContext() context.Context {
	if a.ctx != nil {
		return a.ctx
	}
	return context.Background()
}

func callTranslateTool[Out any](ctx context.Context, session *mcp.ClientSession, name string, args any, progressToken string) (Out, error) {
	var zero Out
	params := &mcp.CallToolParams{
		Name:      name,
		Arguments: args,
	}
	if progressToken != "" {
		params.SetProgressToken(progressToken)
	}
	res, err := session.CallTool(ctx, params)
	if err != nil {
		return zero, err
	}
	if res.IsError {
		if len(res.Content) > 0 {
			if tc, ok := res.Content[0].(*mcp.TextContent); ok && tc.Text != "" {
				return zero, errors.New(tc.Text)
			}
		}
		return zero, fmt.Errorf("meronpan tool %s returned error", name)
	}
	if res.StructuredContent != nil {
		raw, err := json.Marshal(res.StructuredContent)
		if err != nil {
			return zero, err
		}
		if err := json.Unmarshal(raw, &zero); err != nil {
			return zero, err
		}
		return zero, nil
	}
	if len(res.Content) > 0 {
		if tc, ok := res.Content[0].(*mcp.TextContent); ok {
			if err := json.Unmarshal([]byte(tc.Text), &zero); err != nil {
				return zero, err
			}
			return zero, nil
		}
	}
	return zero, fmt.Errorf("meronpan tool %s returned empty content", name)
}
