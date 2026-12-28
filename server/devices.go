package main

import (
	"mime"
	"net/http"
	"strings"
	"time"
)

// Apps (Android, desktop, GNOME) sign in at /api/sign-in rather than with the
// web form: each device gets a token of its own, which it sends as
// "Authorization: Bearer <token>" on /api/call, /api/events, /media/ and
// /composer/upload, and gives up at /api/sign-out. A device's session is a
// browser's in all but how long it lasts: sealed on disk under its token
// (devices/), which only the device holds, so the disk gives away neither
// the password nor the user's vault without it.
//
// A request with a bearer token is the device's, whatever cookie it also
// carries, so the checks against other sites' pages a cookie needs don't
// apply: a page can't have a browser send a header like that to another
// site without asking (CORS), which the gateway never grants.

const (
	// deviceIdle signs a device out after this long unused.
	deviceIdle = 60 * 24 * time.Hour
	// maxDeviceLife signs a device out this long after it signed in: a lost
	// one isn't a way in for good.
	maxDeviceLife = 365 * 24 * time.Hour
)

// bearerToken is the token a request's Authorization header carries, and
// whether it carries one at all. Another scheme isn't the app's: a browser
// sends a proxy's Basic credentials with its cookie.
func bearerToken(r *http.Request) (string, bool) {
	scheme, token, _ := strings.Cut(r.Header.Get("Authorization"), " ")
	if !strings.EqualFold(scheme, "Bearer") {
		return "", false
	}
	return strings.TrimSpace(token), true
}

// fromApp reports whether a request comes from an app, with its device's
// token, rather than from a browser, with a cookie.
func fromApp(r *http.Request) bool {
	_, ok := bearerToken(r)
	return ok
}

// deviceSignInRequest is /api/sign-in's body.
type deviceSignInRequest struct {
	// Name is the email address or the user name, as /api/info's sign_in
	// says.
	Name     string `json:"name"`
	Password string `json:"password"`
	// Device names the device, for the user to tell their devices apart.
	Device string `json:"device"`
}

// isJSON reports whether r says it carries JSON: a form on another site
// can't send that without asking.
func isJSON(r *http.Request) bool {
	kind, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	return err == nil && kind == "application/json"
}

// parseDeviceName is the name an app gave its device, or false for one no
// device has.
func parseDeviceName(name string) (string, bool) {
	name = strings.TrimSpace(name)
	if len(name) > 100 || strings.ContainsFunc(name, func(c rune) bool { return c < ' ' || c == 0x7f }) {
		return "", false
	}
	return or(name, "Unnamed device"), true
}

func (s *Server) deviceSignIn(w http.ResponseWriter, r *http.Request) {
	if s.devices == nil {
		apiError(w, http.StatusNotFound, "not available")
		return
	}
	var request deviceSignInRequest
	if !readSignInJSON(w, r, &request) {
		return
	}
	device, ok := parseDeviceName(request.Device)
	if !ok {
		apiError(w, http.StatusBadRequest, "a device name is up to 100 characters")
		return
	}
	user, name, status, message := s.checkSignIn(r, strings.TrimSpace(request.Name), request.Password)
	if user == nil {
		apiError(w, status, message)
		return
	}
	token := s.devices.createFor(user, name, device, request.Password)
	s.signedIn(s.devices, token)
	writeJSON(w, http.StatusOK, map[string]string{"token": token, "name": name})
}

// deviceSignOut signs the device whose token the request carries out.
func (s *Server) deviceSignOut(w http.ResponseWriter, r *http.Request) {
	token, ok := bearerToken(r)
	if !ok || token == "" {
		apiError(w, http.StatusUnauthorized, "signed out")
		return
	}
	if s.devices != nil {
		device := s.devices.fileID(token)
		if user := s.devices.remove(token); user != "" {
			s.pool.Stop(user)
			if s.pushes != nil {
				_ = s.unregisterPush(user, device, "")
			}
		}
	}
	writeJSON(w, http.StatusOK, map[string]bool{"ok": true})
}
