package meron

import (
	"context"
	"errors"
	"net/url"
	"strings"
	"sync"
	"time"

	wailsRuntime "meron/internal/desktopruntime"
)

// The web version usually runs on another machine than the browser, so when
// the provider sends the browser back to the server's loopback listener, the
// browser looks for it on its own machine, where nothing listens. Instead, the
// tab that started a sign-in shows a dialog that opens the provider's page and
// takes the address the browser ended up on; the sign-in is finished from
// that. A sign-in lasts until it is finished, its dialog is cancelled, the
// next one starts, or webOAuthTimeout passes.

const (
	webOAuthEvent      = "web.oauth"
	webOAuthEndedEvent = "web.oauthEnded"
	// webOAuthTimeout frees a sign-in whose tab was closed with its dialog
	// open; it leaves time to sign in and paste the address.
	webOAuthTimeout = 30 * time.Minute
)

var webOAuth = struct {
	mu       sync.Mutex
	attempts map[string]*oauthAttempt
	emit     func(name string, data any)
}{
	attempts: map[string]*oauthAttempt{},
	emit:     func(name string, data any) { wailsRuntime.EventsEmit(context.Background(), name, data) },
}

var (
	errWebOAuthAddress  = errors.New("Paste the whole address from the browser's address bar.")
	errWebOAuthUnknown  = errors.New("That address belongs to no sign-in in progress. Start the sign-in again.")
	errWebOAuthEnded    = errors.New("This sign-in has already ended.")
	errWebOAuthReplaced = errors.New("A newer sign-in took this one's place.")
	errWebOAuthCanceled = errors.New("Sign-in was canceled")
	errWebOAuthNoTab    = errors.New("This browser tab isn't connected to Meron. Reload the page and try again.")
)

// startWebOAuthAttempt ends the sign-in in progress, if any, and asks the tab
// that started this one to show its dialog.
func startWebOAuthAttempt(ctx context.Context, at *oauthAttempt, authURL string) error {
	client := webClientOf(ctx)
	if client == "" {
		// No tab would show the dialog, and the sign-in would wait unseen.
		return errWebOAuthNoTab
	}
	webOAuth.mu.Lock()
	previous := webOAuth.attempts
	webOAuth.attempts = map[string]*oauthAttempt{at.state: at}
	if at.started != nil {
		at.started()
	}
	// Asked for under the lock, so a sign-in starting at the same time can't
	// end this one before its dialog is asked for.
	webOAuth.emit(webOAuthEvent, map[string]any{
		"client":   client,
		"url":      authURL,
		"state":    at.state,
		"provider": at.provider,
	})
	webOAuth.mu.Unlock()
	for _, old := range previous {
		endWebOAuthAttempt(old, errWebOAuthReplaced)
		// Already out of attempts, so claim did not close its dialog, which
		// may be in another tab.
		webOAuth.emit(webOAuthEndedEvent, map[string]any{"state": old.state})
	}
	return nil
}

func endWebOAuthAttempt(at *oauthAttempt, err error) {
	if at.claim() {
		_ = at.server.Close()
		at.complete(nil, err)
	}
}

// forgetWebOAuthAttempt drops a sign-in that has ended and closes its dialog,
// which is still open when the browser reached the listener after all.
func forgetWebOAuthAttempt(at *oauthAttempt) {
	webOAuth.mu.Lock()
	known := webOAuth.attempts[at.state] == at
	if known {
		delete(webOAuth.attempts, at.state)
	}
	webOAuth.mu.Unlock()
	if known {
		webOAuth.emit(webOAuthEndedEvent, map[string]any{"state": at.state})
	}
}

func webOAuthAttempt(state string) *oauthAttempt {
	webOAuth.mu.Lock()
	defer webOAuth.mu.Unlock()
	return webOAuth.attempts[state]
}

// completeWebOAuth finishes a sign-in from the address the browser was sent
// back to, as pasted from its address bar.
func (a *App) completeWebOAuth(payload map[string]any) (any, error) {
	raw, _ := payload["url"].(string)
	address, err := url.Parse(strings.TrimSpace(raw))
	if err != nil || address.Query().Get("state") == "" {
		return nil, errWebOAuthAddress
	}
	at := webOAuthAttempt(address.Query().Get("state"))
	if at == nil {
		return nil, errWebOAuthUnknown
	}
	// The provider's own sign-in page carries the state too: an address
	// copied from it, or cut short, must not use up the sign-in.
	redirect, _ := url.Parse(at.redirectURI)
	query := address.Query()
	if redirect == nil || address.Host != redirect.Host || (query.Get("code") == "" && query.Get("error") == "") {
		return nil, errWebOAuthAddress
	}
	if !at.claim() {
		return nil, errWebOAuthEnded
	}
	_ = at.server.Close()
	if err := a.finishOAuth(at, query); err != nil {
		return nil, err
	}
	return map[string]any{"ok": true}, nil
}

// cancelWebOAuth ends a sign-in whose dialog was closed.
func cancelWebOAuth(payload map[string]any) (any, error) {
	state, _ := payload["state"].(string)
	if at := webOAuthAttempt(state); at != nil {
		endWebOAuthAttempt(at, errWebOAuthCanceled)
	}
	return map[string]any{"ok": true}, nil
}
