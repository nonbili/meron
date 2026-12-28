package meron

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"strings"
	"time"

	wailsRuntime "meron/internal/desktopruntime"
)

// A server whose users sign in at a provider of its own (sign_in "oidc")
// takes no password: this app opens its /sign-in/app in the browser and
// listens on a loopback port, where the browser comes back with a code to
// swap for the device's token (server/oidcapp.go).

// signInWithBrowser is serverInfo.SignIn where users sign in so.
const signInWithBrowser = "oidc"

// browserSignInTimeout is how long the sign-in waits for the browser: the
// server's own limit, for the user may have an account to make there first.
const browserSignInTimeout = 10 * time.Minute

// openInBrowser opens address in the user's browser; tests take its place.
var openInBrowser = func(a *App, address string) error {
	if a.ctx == nil {
		return errors.New("no window to open the browser from")
	}
	return wailsRuntime.BrowserOpenURL(a.ctx, address)
}

var errSignInCancelled = errors.New("Sign-in was cancelled.") //nolint:staticcheck // shown to the user as is

// beginBrowserSignIn is ctx for a sign-in in the browser, which ends the one
// before it, and is ended by cancelBrowserSignIn.
func (a *App) beginBrowserSignIn(ctx context.Context) (context.Context, func()) {
	ctx, cancel := context.WithCancelCause(ctx)
	a.browserSignInMu.Lock()
	before := a.browserSignIn
	a.browserSignIn = cancel
	a.browserSignInMu.Unlock()
	if before != nil {
		before(errSignInCancelled)
	}
	return ctx, func() { cancel(context.Canceled) }
}

func (a *App) cancelBrowserSignIn() {
	a.browserSignInMu.Lock()
	cancel := a.browserSignIn
	a.browserSignIn = nil
	a.browserSignInMu.Unlock()
	if cancel != nil {
		cancel(errSignInCancelled)
	}
}

func randomSecret() (string, error) {
	b := make([]byte, 32)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return base64.RawURLEncoding.EncodeToString(b), nil
}

// signInInBrowser signs this device in to the server at base through the
// browser, and returns its token and the name the server signed it in as.
func (a *App) signInInBrowser(ctx context.Context, base, device string) (token, signedInAs string, err error) {
	ctx, done := a.beginBrowserSignIn(ctx)
	defer done()
	ctx, cancel := context.WithTimeoutCause(ctx, browserSignInTimeout, errors.New("Sign-in timed out. Try again.")) //nolint:staticcheck // shown to the user as is
	defer cancel()
	state, err := randomSecret()
	if err != nil {
		return "", "", err
	}
	verifier, err := randomSecret()
	if err != nil {
		return "", "", err
	}
	listener, err := net.Listen("tcp", oauthLoopbackHost+":0")
	if err != nil {
		return "", "", fmt.Errorf("start sign-in listener: %w", err)
	}

	type outcome struct {
		token, name string
		err         error
	}
	// Taken once: the browser may ask for the address again.
	claimed := make(chan struct{}, 1)
	ended := make(chan outcome, 1)
	server := &http.Server{ReadHeaderTimeout: 10 * time.Second}
	server.Handler = http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		query := r.URL.Query()
		if r.Method != http.MethodGet || r.URL.Path != "/" || query.Get("state") != state || query.Get("code") == "" {
			http.Error(w, "This isn't the sign-in Meron is waiting for.", http.StatusBadRequest)
			return
		}
		select {
		case claimed <- struct{}{}:
		default:
			http.Error(w, "This sign-in has already ended.", http.StatusBadRequest)
			return
		}
		// Not ctx: given up on meanwhile, the server may still make a token,
		// which is then to be given up too.
		swap, cancel := context.WithTimeout(context.Background(), time.Minute)
		defer cancel()
		token, name, err := swapSignInCode(swap, base, query.Get("code"), verifier)
		title, text := "Signed in", "You can close this tab and return to Meron."
		if err != nil {
			title, text = "Sign-in failed", "Return to Meron and try again."
		}
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		w.Header().Set("Cache-Control", "no-store")
		_, _ = io.WriteString(w, `<!DOCTYPE html><html><body style="font-family:system-ui,sans-serif;text-align:center;padding-top:100px;background-color:#f8fafc;color:#1e293b"><h1>`+title+`</h1><p>`+text+`</p></body></html>`)
		ended <- outcome{token, name, err}
	})
	go func() { _ = server.Serve(listener) }()
	// Gracefully, so that the page above reaches the browser.
	defer func() {
		go func() {
			ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
			defer cancel()
			if server.Shutdown(ctx) != nil {
				_ = server.Close()
			}
		}()
	}()

	challenge := sha256.Sum256([]byte(verifier))
	page := newServerClient(base, "").endpoint("/sign-in/app", url.Values{
		"redirect_uri":   {"http://" + listener.Addr().String()},
		"state":          {state},
		"code_challenge": {base64.RawURLEncoding.EncodeToString(challenge[:])},
		"device":         {device},
	})
	if err := openInBrowser(a, page); err != nil {
		return "", "", fmt.Errorf("open the browser: %w", err)
	}
	select {
	case end := <-ended:
		return end.token, end.name, end.err
	case <-ctx.Done():
		// One the browser finished as this one ended is given up there.
		select {
		case claimed <- struct{}{}:
		default:
			go func() {
				if end := <-ended; end.token != "" {
					signOutOfServer(base, end.token)
				}
			}()
		}
		return "", "", context.Cause(ctx)
	}
}

// swapSignInCode swaps the code the browser came back with for the
// device's token.
func swapSignInCode(ctx context.Context, base, code, verifier string) (token, signedInAs string, err error) {
	body, _ := json.Marshal(map[string]string{"code": code, "code_verifier": verifier})
	return postSignIn(ctx, base, "/api/sign-in/code", body)
}

// postSignIn posts body to one of the server's sign-in endpoints, and
// returns the device's token and the name the server signed it in as.
func postSignIn(ctx context.Context, base, path string, body []byte) (token, signedInAs string, err error) {
	c := newServerClient(base, "")
	req, err := c.request(ctx, http.MethodPost, path, nil, bytes.NewReader(body))
	if err != nil {
		return "", "", err
	}
	req.Header.Set("Content-Type", "application/json")
	resp, err := c.http.Do(req)
	if err != nil {
		return "", "", err
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		if resp.StatusCode == http.StatusUnauthorized {
			return "", "", errors.New("wrong name or password")
		}
		return "", "", serverError(resp)
	}
	var answer struct {
		Token string `json:"token"`
		Name  string `json:"name"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&answer); err != nil || answer.Token == "" {
		return "", "", errors.New("the server gave no token")
	}
	return answer.Token, strings.TrimSpace(answer.Name), nil
}
