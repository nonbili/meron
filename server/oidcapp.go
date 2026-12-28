package main

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"html/template"
	"log"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"sync"
	"time"
)

// Where users sign in at a provider (oidc.go), an app signs in through the
// browser, and learns nothing of the provider:
//
//  1. It listens on 127.0.0.1 and opens /sign-in/app in the browser, with
//     that address (redirect_uri), a state, a device name, and the SHA-256 of
//     a secret it keeps (code_challenge, as RFC 7636's S256).
//  2. The user signs in at the provider, and on the page after it lets the
//     app in, by its device's name. That page is why another program on the
//     device can't have a token without the user seeing it: the provider,
//     still signed in to, may ask nothing.
//  3. The browser goes to the app's address with a code, good once and for
//     appCodeLife, which the app swaps at /api/sign-in/code, with its secret,
//     for the token a password gets elsewhere.

const (
	appStartPath = "/sign-in/app"
	appCodeLife  = 5 * time.Minute
	// maxAppCodes bounds the codes waiting to be swapped: past it, the one
	// closest to its end goes.
	maxAppCodes = 10_000
)

// appSignIn is an app's part of a sign-in under way (oidcFlow).
type appSignIn struct {
	Redirect  string `json:"redirect"`
	State     string `json:"state"`
	Challenge string `json:"challenge"`
	Device    string `json:"device"`
}

var (
	validAppState     = regexp.MustCompile(`^[A-Za-z0-9._~-]{16,256}$`)
	validAppChallenge = regexp.MustCompile(`^[A-Za-z0-9_-]{43}$`)
)

// parseAppSignIn reads an app's request to sign in; nil when it is no good.
func parseAppSignIn(query url.Values) *appSignIn {
	device, ok := parseDeviceName(query.Get("device"))
	app := &appSignIn{
		Redirect:  query.Get("redirect_uri"),
		State:     query.Get("state"),
		Challenge: query.Get("code_challenge"),
		Device:    device,
	}
	if !ok || !loopbackRedirect(app.Redirect) || !validAppState.MatchString(app.State) || !validAppChallenge.MatchString(app.Challenge) {
		return nil
	}
	return app
}

// appCode is a sign-in an app has yet to take up.
type appCode struct {
	user, name, device, challenge string
	expires                       time.Time
}

// appCodes are those codes, in memory: a restart in between has the user
// sign in again. The zero value is ready to use.
type appCodes struct {
	mu     sync.Mutex
	byCode map[string]appCode
}

func (c *appCodes) add(code appCode, now time.Time) string {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.byCode == nil {
		c.byCode = map[string]appCode{}
	}
	oldest := ""
	for key, have := range c.byCode {
		if !now.Before(have.expires) {
			delete(c.byCode, key)
		} else if oldest == "" || have.expires.Before(c.byCode[oldest].expires) {
			oldest = key
		}
	}
	if len(c.byCode) >= maxAppCodes {
		delete(c.byCode, oldest)
	}
	code.expires = now.Add(appCodeLife)
	key := randomURLToken()
	c.byCode[key] = code
	return key
}

// take is the sign-in key stands for, if verifier is its app's secret. The
// code is used up either way.
func (c *appCodes) take(key, verifier string, now time.Time) (appCode, bool) {
	c.mu.Lock()
	code, ok := c.byCode[key]
	delete(c.byCode, key)
	c.mu.Unlock()
	if !ok || !now.Before(code.expires) {
		return appCode{}, false
	}
	sum := sha256.Sum256([]byte(verifier))
	return code, hmac.Equal([]byte(base64.RawURLEncoding.EncodeToString(sum[:])), []byte(code.challenge))
}

// appStart is where an app has the browser start signing it in.
func (s *Server) appStart(w http.ResponseWriter, r *http.Request) {
	app := parseAppSignIn(r.URL.Query())
	if app == nil {
		s.renderSignIn(w, http.StatusBadRequest, "", "The app asked to sign in in a way this server doesn't know.")
		return
	}
	s.startFlow(w, r, app)
}

var appTemplate = template.Must(template.New("app").Parse(`<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Sign in · Meron</title>
<style>` + signInStyle + `</style>
</head>
<body>
<main>
<h1>Sign in to the Meron app?</h1>
<div><b>{{.Device}}</b> will be able to read and send mail as <b>{{.Name}}</b>.</div>
<div>Continue only if you just started signing in there.</div>
<a href="{{.Continue}}">Continue</a>
</main>
</body>
</html>
`))

// confirmApp asks the user to let app in, and gives it its code if they do.
func (s *Server) confirmApp(w http.ResponseWriter, app *appSignIn, user *User, name string) {
	code := s.appCodes.add(appCode{user: user.ID, name: name, device: app.Device, challenge: app.Challenge}, time.Now())
	pageHeaders(w)
	_ = appTemplate.Execute(w, struct{ Device, Name, Continue string }{
		app.Device, name,
		strings.TrimSuffix(app.Redirect, "/") + "/?" + url.Values{"state": {app.State}, "code": {code}}.Encode(),
	})
}

// codeSignIn swaps an app's code for its device's token.
func (s *Server) codeSignIn(w http.ResponseWriter, r *http.Request) {
	var request struct {
		Code     string `json:"code"`
		Verifier string `json:"code_verifier"`
	}
	if s.devices == nil {
		apiError(w, http.StatusNotFound, "not available")
		return
	}
	if !readSignInJSON(w, r, &request) {
		return
	}
	const expired = "This sign-in expired. Try again."
	code, ok := s.appCodes.take(request.Code, request.Verifier, time.Now())
	if !ok {
		apiError(w, http.StatusBadRequest, expired)
		return
	}
	// As they are now, not as they signed in: removed since, say.
	user, err := s.users.findOIDC(s.cfg.OIDC.Issuer, code.user)
	if errors.Is(err, errNoUser) {
		apiError(w, http.StatusBadRequest, expired)
		return
	}
	if err != nil {
		log.Printf("sign-in: %v", err)
		apiError(w, http.StatusInternalServerError, "Something went wrong. Try again later.")
		return
	}
	token := s.devices.createFor(user, code.name, code.device, "")
	s.signedIn(s.devices, token)
	writeJSON(w, http.StatusOK, map[string]string{"token": token, "name": code.name})
}

// readSignInJSON reads an app's sign-in request into request, or answers
// why not.
func readSignInJSON(w http.ResponseWriter, r *http.Request, request any) bool {
	if !isJSON(r) {
		apiError(w, http.StatusUnsupportedMediaType, "send JSON")
		return false
	}
	readBodyBefore(w, bodyTimeout)
	r.Body = http.MaxBytesReader(w, r.Body, 8<<10)
	if err := json.NewDecoder(r.Body).Decode(request); err != nil {
		apiError(w, http.StatusBadRequest, "bad request")
		return false
	}
	return true
}
