package meron

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"sync"
	"sync/atomic"
	"time"

	wailsRuntime "meron/internal/desktopruntime"
)

// A Gmail or Outlook.com mailbox added on a server profile: the server runs
// the sign-in and keeps the tokens (server/oauth.go), as it does for
// Android. This app listens on a loopback port, as for this computer's
// mailboxes, and names it to the server (redirect_uri); the browser sent
// back there finishes the sign-in on the server (oauth.completeRedirect).
// The account dialog polls as it does for this computer's, and hears the
// mailbox added (added) instead of tokens to keep: they never leave the
// server.

// serverSignInCommands are the page's mailbox sign-in commands this app
// answers on a server profile, with the server.
var serverSignInCommands = map[string]string{
	"oauth.gmailBegin":         "gmail",
	"oauth.outlookBegin":       "outlook",
	"oauth.gmailPollProfile":   "gmail",
	"oauth.outlookPollProfile": "outlook",
}

// providerSignInPages are where a server may send the browser to sign in:
// the providers' own pages (meron-core/src/oauth.rs), so a server can't
// have this app open another site, or another handler than the browser.
var providerSignInPages = map[string]string{
	"gmail":   "accounts.google.com/o/oauth2/v2/auth",
	"outlook": "login.microsoftonline.com/common/oauth2/v2.0/authorize",
}

// isProviderSignInPage says whether address is provider's sign-in page.
func isProviderSignInPage(provider, address string) bool {
	u, err := url.Parse(address)
	if err != nil || u.Scheme != "https" || u.User != nil || u.Port() != "" {
		return false
	}
	page, ok := providerSignInPages[provider]
	return ok && u.Host+u.Path == page
}

// serverOAuthTimeout is how long a sign-in waits for the browser to come
// back, as this computer's does.
const serverOAuthTimeout = 3 * time.Minute

// serverOAuthAttempt is a sign-in waiting for the browser: one per session,
// a new one taking the place of the one before.
type serverOAuthAttempt struct {
	provider    string
	state       string
	redirectURI string
	server      *http.Server
	claimed     atomic.Bool

	mu    sync.Mutex
	added any
	err   string
}

func (at *serverOAuthAttempt) finish(added any, err error) {
	at.mu.Lock()
	defer at.mu.Unlock()
	if err != nil {
		at.err = err.Error()
		return
	}
	at.added = added
}

func (s *serverSession) signInCommand(command string, payload map[string]any) (any, error) {
	provider := serverSignInCommands[command]
	if command == "oauth.gmailPollProfile" || command == "oauth.outlookPollProfile" {
		return s.pollOAuth(provider, payload), nil
	}
	return s.beginOAuth(command, provider, payload)
}

// beginOAuth starts a sign-in at provider on the server, for a mailbox to
// add, or for the one reconnect_id names, and opens the provider's page.
func (s *serverSession) beginOAuth(command, provider string, payload map[string]any) (any, error) {
	listener, err := net.Listen("tcp", oauthLoopbackHost+":0")
	if err != nil {
		return nil, fmt.Errorf("start OAuth callback listener: %w", err)
	}
	redirectURI := "http://" + listener.Addr().String()
	params := map[string]any{"redirect_uri": redirectURI}
	if id, _ := payload["reconnect_id"].(string); id != "" {
		params["id"] = id
	}
	res, err := s.call(s.ctx, command, params)
	if err != nil {
		_ = listener.Close()
		return nil, err
	}
	answer, _ := res.(map[string]any)
	authURL, _ := answer["url"].(string)
	state, _ := answer["state"].(string)
	if authURL == "" || state == "" {
		_ = listener.Close()
		return nil, errors.New("the server began no sign-in")
	}
	if !isProviderSignInPage(provider, authURL) {
		_ = listener.Close()
		go s.cancelOAuthOnServer(state)
		return nil, fmt.Errorf("the server's sign-in page isn't %s's", map[string]string{"gmail": "Google", "outlook": "Microsoft"}[provider])
	}
	at := &serverOAuthAttempt{
		provider: provider, state: state, redirectURI: redirectURI,
		server: &http.Server{ReadHeaderTimeout: 10 * time.Second},
	}
	s.oauthMu.Lock()
	before := s.oauth
	s.oauth = at
	s.oauthMu.Unlock()
	if before != nil && before.claimed.CompareAndSwap(false, true) {
		// The server ended it as this one began.
		_ = before.server.Close()
	}
	go s.serveOAuth(listener, at)
	if s.app.ctx != nil {
		_ = wailsRuntime.BrowserOpenURL(s.app.ctx, authURL)
	}
	return map[string]any{"url": authURL, "needs_external_browser": true, "state": state}, nil
}

// serveOAuth waits for the browser at the loopback address, and has the
// server finish the sign-in from the address it came back to.
func (s *serverSession) serveOAuth(listener net.Listener, at *serverOAuthAttempt) {
	defer func() { _ = listener.Close() }()
	server := at.server
	giveUp := func(err error) {
		if at.claimed.CompareAndSwap(false, true) {
			_ = server.Close()
			at.finish(nil, err)
			go s.cancelOAuthOnServer(at.state)
		}
	}
	timer := time.AfterFunc(serverOAuthTimeout, func() {
		giveUp(errors.New("Sign-in timed out. Try again.")) //nolint:staticcheck // shown to the user as is, as oauth.go's
	})
	defer timer.Stop()
	// The session ending ends it: the profile is gone from the window.
	stop := context.AfterFunc(s.ctx, func() { giveUp(errProfileClosed) })
	defer stop()

	server.Handler = http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet || r.URL.Path != "/" || r.URL.Query().Get("state") != at.state {
			http.Error(w, "Authorization state did not match this sign-in.", http.StatusBadRequest)
			return
		}
		if !at.claimed.CompareAndSwap(false, true) {
			http.Error(w, "This sign-in has already ended.", http.StatusBadRequest)
			return
		}
		defer func() { go func() { _ = server.Shutdown(context.Background()) }() }()
		ctx, cancel := context.WithTimeout(s.ctx, 2*time.Minute)
		defer cancel()
		added, err := s.call(ctx, "oauth.completeRedirect", map[string]any{"url": at.redirectURI + r.URL.RequestURI()})
		at.finish(added, err)
		if err != nil {
			http.Error(w, oauthFailurePage(err), http.StatusBadGateway)
			return
		}
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		_, _ = io.WriteString(w, "<html><body style=\"font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;text-align:center;padding-top:100px;background-color:#f8fafc;color:#1e293b;\"><h1>Authenticated</h1><p>You can close this tab and return to Meron.</p></body></html>")
	})
	err := server.Serve(listener)
	giveUp(fmt.Errorf("OAuth callback listener: %w", err))
}

// pollOAuth reports the sign-in in flight, as oauthPollProfile does for
// this computer's: the mailbox the server added, or the error that ended
// it, each told once.
func (s *serverSession) pollOAuth(provider string, payload map[string]any) any {
	s.oauthMu.Lock()
	at := s.oauth
	s.oauthMu.Unlock()
	if state, _ := payload["state"].(string); state != "" && (at == nil || state != at.state) {
		return map[string]any{"exchanged": false, "error": errWebOAuthReplaced.Error()}
	}
	if at == nil || at.provider != provider {
		return map[string]any{"exchanged": false}
	}
	at.mu.Lock()
	defer at.mu.Unlock()
	if at.err != "" {
		err := at.err
		at.err = ""
		return map[string]any{"exchanged": false, "error": err}
	}
	if at.added == nil {
		return map[string]any{"exchanged": false}
	}
	added := at.added
	at.added = nil
	return map[string]any{"exchanged": true, "added": added}
}

// cancelOAuthOnServer ends the sign-in state began on the server.
func (s *serverSession) cancelOAuthOnServer(state string) {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	_, _ = s.client.call(ctx, "oauth.cancelRedirect", map[string]any{"state": state})
}

// cancelOAuth ends the sign-in state names, the account dialog closed: the
// browser coming back later adds nothing. The server hears of it too, as
// the page asks it (oauth.cancelRedirect).
func (s *serverSession) cancelOAuth(state string) {
	s.oauthMu.Lock()
	at := s.oauth
	s.oauthMu.Unlock()
	if at == nil || state == "" || at.state != state {
		return
	}
	if at.claimed.CompareAndSwap(false, true) {
		_ = at.server.Close()
		at.finish(nil, errors.New("Sign-in was cancelled.")) //nolint:staticcheck // shown to the user as is
	}
}
