package meron

import (
	"context"
	"crypto/sha256"
	"encoding/base64"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"strings"
	"sync/atomic"
	"time"

	wailsRuntime "meron/internal/desktopruntime"
)

// oauthMailbox is where a provider's OAuth account connects.
type oauthMailbox struct {
	label    string
	authType string
	imapHost string
	smtpHost string
	smtpPort uint16
	// SMTP over implicit TLS (Gmail) or STARTTLS (Outlook).
	smtpTLS bool
}

var oauthMailboxes = map[string]oauthMailbox{
	"gmail":   {label: "Google", authType: "gmail_oauth", imapHost: "imap.gmail.com", smtpHost: "smtp.gmail.com", smtpPort: 465, smtpTLS: true},
	"outlook": {label: "Outlook", authType: "outlook_oauth", imapHost: "outlook.office365.com", smtpHost: "smtp-mail.outlook.com", smtpPort: 587},
}

func (a *App) accountAddGmailOAuth(payload map[string]any) (any, error) {
	if googleClientID() == "" {
		return nil, errors.New("Google client ID missing")
	}
	if googleClientSecret() == "" {
		return nil, errors.New("Google client secret missing")
	}
	return a.accountAddOAuth("gmail", payload)
}

func (a *App) accountAddOutlookOAuth(payload map[string]any) (any, error) {
	if outlookClientID() == "" {
		return nil, errors.New("Outlook client ID missing")
	}
	return a.accountAddOAuth("outlook", payload)
}

// accountAddOAuth saves an OAuth account from the tokens the redirect
// exchanged. A new account, or one without an avatar, takes the provider's
// profile photo; an avatar already set, possibly chosen by the user, stays.
func (a *App) accountAddOAuth(provider string, payload map[string]any) (any, error) {
	box := oauthMailboxes[provider]
	var req AddOAuthRequest
	if err := decode(payload, &req); err != nil {
		return nil, err
	}
	if req.AccessToken == "" || req.RefreshToken == "" {
		return nil, fmt.Errorf("%s sign-in returned no tokens; sign in again", box.label)
	}
	if !strings.Contains(req.Email, "@") {
		return nil, errors.New("invalid email")
	}

	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}
	id, existing, err := a.accountSaveID(req.ID, req.Email)
	if err != nil {
		return nil, err
	}
	switch {
	case existing != nil && existing.AvatarURL != "":
		// The connect below keeps the stored avatar when it's sent none.
		req.AvatarURL = existing.AvatarURL
	case req.AvatarURL != "":
		req.AvatarURL = a.downloadAndSaveAvatar(id, req.AvatarURL)
	default:
		if photo, err := a.fetchOAuthPhoto(provider, req.AccessToken, req.RefreshToken); err != nil {
			a.logf("account.add%sOAuth: profile photo unavailable: %v", box.label, err)
		} else {
			req.AvatarURL = a.saveAvatar(id, photo)
		}
	}
	expiresAt := time.Now().Unix() + req.ExpiresIn
	a.logf("account.add%sOAuth: connecting account=%s email=%s token_present=%t refresh_present=%t", box.label, id, req.Email, req.AccessToken != "", req.RefreshToken != "")
	if _, err := a.sidecar.Call("account.connect", map[string]any{
		"id":               id,
		"host":             box.imapHost,
		"port":             993,
		"user":             req.Email,
		"password":         "",
		"tls":              true,
		"smtp_host":        box.smtpHost,
		"smtp_port":        box.smtpPort,
		"smtp_tls":         box.smtpTLS,
		"smtp_starttls":    !box.smtpTLS,
		"auth_type":        box.authType,
		"access_token":     req.AccessToken,
		"refresh_token":    req.RefreshToken,
		"token_expires_at": expiresAt,
		"validate":         false,
		"email":            req.Email,
		"display_name":     req.DisplayName,
		"sender_name":      req.SenderName,
		"avatar_url":       req.AvatarURL,
		"provider":         provider,
	}); err != nil {
		return nil, err
	}
	_, _ = a.sidecar.Call("watch.start", map[string]any{"account": id})

	account := Account{
		ID:                id,
		Email:             req.Email,
		DisplayName:       req.DisplayName,
		SenderName:        req.SenderName,
		AvatarURL:         req.AvatarURL,
		Provider:          provider,
		AuthType:          box.authType,
		IncludedInUnified: true,
		IMAPHost:          box.imapHost,
		IMAPPort:          993,
		SMTPHost:          box.smtpHost,
		SMTPPort:          box.smtpPort,
		TLS:               true,
		SMTPTLS:           box.smtpTLS,
		SMTPStartTLS:      !box.smtpTLS,
		AccessToken:       req.AccessToken,
		RefreshToken:      req.RefreshToken,
		TokenExpiresAt:    expiresAt,
	}
	a.logf("account.add%sOAuth: saved account=%s", box.label, id)
	return map[string]any{"account": account}, nil
}

func (a *App) gmailBegin(ctx context.Context) (any, error) {
	if googleClientID() == "" {
		return nil, errors.New("Google client ID missing")
	}
	if googleClientSecret() == "" {
		return nil, errors.New("Google client secret missing")
	}
	return a.beginOAuth(ctx, "gmail")
}

func (a *App) outlookBegin(ctx context.Context) (any, error) {
	if outlookClientID() == "" {
		return nil, errors.New("Outlook client ID missing")
	}
	return a.beginOAuth(ctx, "outlook")
}

// beginOAuth starts a mailbox sign-in whose result the account dialog polls.
func (a *App) beginOAuth(ctx context.Context, provider string) (any, error) {
	state := randomBase64URL(32)
	// Recorded once the sign-in is under way, and in the web version in step
	// with the one its dialog shows (oauth_web.go): a start that fails, or
	// loses to another tab's, leaves the sign-in in progress alone.
	started := func() {
		a.oauthMu.Lock()
		defer a.oauthMu.Unlock()
		a.oauthState = state
		a.oauthProvider = provider
		a.oauthProfile = nil
		a.oauthErr = ""
	}
	return a.startOAuth(ctx, provider, state, "", nil, started, func(profile *ExchangedProfile, err error) {
		if err != nil {
			a.logf("oauth callback failed (provider=%s): %v", provider, err)
		}
		a.oauthMu.Lock()
		defer a.oauthMu.Unlock()
		if a.oauthState != state {
			return
		}
		if err != nil {
			a.oauthErr = err.Error()
		} else {
			a.oauthProfile = profile
		}
	})
}

// oauthPollProfile reports the mailbox sign-in in flight: its profile once
// exchanged, or the error that ended it, each handed out once. A poll naming
// the state its sign-in began with learns when a newer one, maybe from
// another tab in the web version, took its place.
func (a *App) oauthPollProfile(provider string, payload map[string]any) any {
	a.oauthMu.Lock()
	defer a.oauthMu.Unlock()
	if state, _ := payload["state"].(string); state != "" && state != a.oauthState {
		return map[string]any{"exchanged": false, "error": errWebOAuthReplaced.Error()}
	}
	if a.oauthProvider != provider {
		return map[string]any{"exchanged": false}
	}
	if a.oauthErr != "" {
		err := a.oauthErr
		a.oauthErr = ""
		return map[string]any{"exchanged": false, "error": err}
	}
	if a.oauthProfile == nil {
		return map[string]any{"exchanged": false}
	}
	profile := a.oauthProfile
	a.oauthProfile = nil
	return map[string]any{"exchanged": true, "profile": profile}
}

// oauthAttempt is one sign-in waiting for the provider to send the browser
// back: to the loopback listener, or, in the web version, to an address the
// user pastes (oauth_web.go).
type oauthAttempt struct {
	provider    string
	state       string
	verifier    string
	redirectURI string
	started     func() // nil, or called as the sign-in gets under way
	complete    func(*ExchangedProfile, error)
	claimed     atomic.Bool
	server      *http.Server
}

// claim ends the wait; only the first of the listener, a pasted address and
// the timeout gets to finish the sign-in.
func (at *oauthAttempt) claim() bool {
	if !at.claimed.CompareAndSwap(false, true) {
		return false
	}
	forgetWebOAuthAttempt(at)
	return true
}

// startOAuth opens the browser and binds PKCE state to this attempt's
// listener. Calendar consent and mailbox sign-in can run independently,
// except in the web version, where a new sign-in ends the one in progress.
// scopes are the Google services sharing the account's grant (see
// connectGoogleService); nil for a mailbox sign-in. ctx names the browser tab
// that asked, in the web version. started, if not nil, is called once the
// sign-in is sure to start, before it can complete.
func (a *App) startOAuth(ctx context.Context, provider, state, loginHint string, scopes []any, started func(), complete func(*ExchangedProfile, error)) (any, error) {
	verifier := randomBase64URL(32)
	challengeBytes := sha256.Sum256([]byte(verifier))
	challenge := base64.RawURLEncoding.EncodeToString(challengeBytes[:])
	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}

	listener, err := net.Listen("tcp", oauthLoopbackHost+":0")
	if err != nil {
		return nil, fmt.Errorf("start OAuth callback listener: %w", err)
	}
	redirectURI := "http://" + listener.Addr().String()
	res, err := a.sidecar.Call("oauth.authorizeUrl", map[string]any{
		"provider":       provider,
		"redirect_uri":   redirectURI,
		"state":          state,
		"code_challenge": challenge,
		"login_hint":     loginHint,
		"scopes":         scopes,
	})
	if err != nil {
		listener.Close()
		return nil, err
	}
	authURL, _ := res.(map[string]any)["url"].(string)
	attempt := &oauthAttempt{
		provider: provider, state: state, verifier: verifier, redirectURI: redirectURI, started: started, complete: complete,
		server: &http.Server{ReadHeaderTimeout: 10 * time.Second},
	}
	if serverMode {
		// The browser is on another machine, most likely: its tab opens the
		// sign-in and takes the address the provider sends it back to.
		if err := startWebOAuthAttempt(ctx, attempt, authURL); err != nil {
			listener.Close()
			return nil, err
		}
	} else if started != nil {
		started()
	}
	go a.serveOAuthRedirect(listener, attempt)
	if !serverMode && a.ctx != nil {
		wailsRuntime.BrowserOpenURL(a.ctx, authURL)
	}
	return map[string]any{"url": authURL, "needs_external_browser": true, "state": state}, nil
}

func (a *App) serveOAuthRedirect(listener net.Listener, at *oauthAttempt) {
	defer listener.Close()

	server := at.server
	// The web version's sign-in usually ends with its dialog (oauth_web.go);
	// its longer timeout only frees a sign-in whose tab went away.
	timeout := 3 * time.Minute
	if serverMode {
		timeout = webOAuthTimeout
	}
	timer := time.AfterFunc(timeout, func() {
		if at.claim() {
			_ = server.Close()
			at.complete(nil, errors.New("Sign-in timed out. Try again."))
		}
	})
	defer timer.Stop()

	server.Handler = http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet || r.URL.Path != "/" || r.URL.Query().Get("state") != at.state {
			http.Error(w, "Authorization state did not match this sign-in.", http.StatusBadRequest)
			return
		}
		if !at.claim() {
			http.Error(w, "This sign-in has already ended.", http.StatusBadRequest)
			return
		}
		defer func() { go server.Shutdown(context.Background()) }()

		if err := a.finishOAuth(at, r.URL.Query()); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errOAuthExchange) {
				status = http.StatusBadGateway
			}
			http.Error(w, oauthFailurePage(err), status)
			return
		}
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		_, _ = io.WriteString(w, "<html><body style=\"font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;text-align:center;padding-top:100px;background-color:#f8fafc;color:#1e293b;\"><h1>Authenticated</h1><p>You can close this tab and return to Meron.</p></body></html>")
	})
	err := server.Serve(listener)
	if at.claim() {
		at.complete(nil, fmt.Errorf("OAuth callback listener: %w", err))
	}
}

var (
	errOAuthDeclined = errors.New("Sign-in was declined")
	errOAuthNoCode   = errors.New("Sign-in returned no authorization code")
	errOAuthExchange = errors.New("token exchange failed")
)

// finishOAuth completes a claimed sign-in from the query the provider sent
// the browser back with, and reports how it ended.
func (a *App) finishOAuth(at *oauthAttempt, query url.Values) error {
	if query.Get("error") != "" {
		at.complete(nil, errOAuthDeclined)
		return errOAuthDeclined
	}
	code := query.Get("code")
	if code == "" {
		at.complete(nil, errOAuthNoCode)
		return errOAuthNoCode
	}
	profile, err := a.exchangeOAuthCode(at.provider, code, at.verifier, at.redirectURI)
	if err != nil {
		at.complete(nil, err)
		return fmt.Errorf("%w: %v", errOAuthExchange, err)
	}
	at.complete(profile, nil)
	return nil
}

// oauthFailurePage is what the loopback page says when a sign-in fails.
func oauthFailurePage(err error) string {
	switch {
	case errors.Is(err, errOAuthExchange):
		return "Sign-in failed. Return to Meron and try again."
	case errors.Is(err, errOAuthDeclined):
		return "The provider did not authorize the request."
	default:
		return "Missing authorization code."
	}
}

// exchangeOAuthCode swaps an authorization code for tokens and the account
// profile, in the core shared with mobile (`oauth.exchangeCode`).
func (a *App) exchangeOAuthCode(provider, code, verifier, redirectURI string) (*ExchangedProfile, error) {
	if verifier == "" {
		return nil, errors.New("OAuth code verifier missing")
	}
	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}
	res, err := a.sidecar.Call("oauth.exchangeCode", map[string]any{
		"provider":      provider,
		"code":          code,
		"code_verifier": verifier,
		"redirect_uri":  redirectURI,
	})
	if err != nil {
		return nil, err
	}
	obj, _ := res.(map[string]any)
	var profile ExchangedProfile
	if err := decode(obj, &profile); err != nil {
		return nil, err
	}
	return &profile, nil
}

// fetchOAuthPhoto downloads the account's profile photo through the core:
// Google's userinfo picture, or Microsoft's from Graph.
func (a *App) fetchOAuthPhoto(provider, accessToken, refreshToken string) ([]byte, error) {
	res, err := a.sidecar.Call("oauth.fetchPhoto", map[string]any{
		"provider":      provider,
		"access_token":  accessToken,
		"refresh_token": refreshToken,
	})
	if err != nil {
		return nil, err
	}
	obj, _ := res.(map[string]any)
	data, _ := obj["data"].(string)
	return base64.StdEncoding.DecodeString(data)
}
