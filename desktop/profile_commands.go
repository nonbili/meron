package meron

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"
)

// The profile.* commands: the Settings page's list of profiles, adding a
// server (its address, then signing in), renaming, switching and removing.
// They are this app's own, answered on a server profile as on this
// computer's mail (server_session.go).

// profileListEntry is a profile as the page lists it.
type profileListEntry struct {
	ID         string `json:"id"`
	URL        string `json:"url"`
	SignedInAs string `json:"signed_in_as"`
	Name       string `json:"name"`
	ServerName string `json:"server_name"`
	Label      string `json:"label"`
	SignedOut  bool   `json:"signed_out"`
}

func (a *App) profileCommand(ctx context.Context, command string, payload map[string]any) (any, error) {
	if serverMode || a.servers == nil {
		return nil, errors.New("profiles are the desktop app's")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	str := func(key string) string {
		v, _ := payload[key].(string)
		return strings.TrimSpace(v)
	}
	// What closes the open profile closes its other windows: the user says
	// so first (windows_open), then asks again with force.
	force := func() bool {
		v, _ := payload["force"].(bool)
		return v
	}
	switch command {
	case "profile.list":
		return a.listProfiles(), nil
	case "profile.serverInfo":
		return a.probeServer(ctx, str("url"))
	case "profile.addServer":
		password, _ := payload["password"].(string)
		plain, _ := payload["plain_http"].(bool)
		return a.addServerProfile(ctx, addServerRequest{
			url: str("url"), user: str("user"), password: password, name: str("name"), into: str("into"),
			plainHTTP: plain, force: force(),
		})
	case "profile.cancelSignIn":
		a.cancelBrowserSignIn()
		return map[string]any{"ok": true}, nil
	case "profile.rename":
		if err := a.servers.rename(str("id"), str("name")); err != nil {
			return nil, err
		}
		return a.listProfiles(), nil
	case "profile.switch":
		// Its other windows close: the user says so first, a draft in one
		// being lost with it.
		if !force() && a.hasDocumentWindows() {
			return windowsOpen, nil
		}
		if err := a.switchProfile(str("id")); err != nil {
			return nil, err
		}
		return map[string]any{"ok": true}, nil
	case "profile.remove":
		id := str("id")
		if !force() && a.hasDocumentWindows() && a.isOpenProfile(id) {
			return windowsOpen, nil
		}
		if err := a.removeServerProfile(id); err != nil {
			return nil, err
		}
		return a.listProfiles(), nil
	}
	return nil, fmt.Errorf("unknown profile command: %s", command)
}

// windowsOpen answers a command that would close windows the user hasn't
// said may close.
var windowsOpen = map[string]any{"windows_open": true}

// isOpenProfile says whether id is the profile open, or the one opening.
func (a *App) isOpenProfile(id string) bool {
	if p := a.servers.activeProfile(); p != nil && p.ID == id {
		return true
	}
	s := currentServerSession()
	return s != nil && !s.ended.Load() && s.profile.ID == id
}

func (a *App) listProfiles() map[string]any {
	active := localProfileID
	if p := a.servers.activeProfile(); p != nil {
		active = p.ID
	}
	profiles := []profileListEntry{}
	for _, p := range a.servers.list() {
		profiles = append(profiles, profileListEntry{
			ID: p.ID, URL: p.URL, SignedInAs: p.SignedInAs, Name: p.Name, ServerName: p.ServerName,
			Label: profileDisplayName(p.serverProfile), SignedOut: p.SignedOut,
		})
	}
	return map[string]any{"active": active, "profiles": profiles}
}

// probeServer is what the server at rawURL is: its address as kept, its
// name, and how its users sign in (a user name, or a mailbox's address).
func (a *App) probeServer(ctx context.Context, rawURL string) (any, error) {
	base, err := normalizeServerURL(rawURL)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, 20*time.Second)
	defer cancel()
	info, err := newServerClient(base, "").info(ctx)
	if err != nil {
		return nil, fmt.Errorf("%s: %w", base, err)
	}
	return map[string]any{
		"url": base, "name": info.Name, "sign_in": info.SignIn, "mailbox_hosts": info.MailboxHosts,
	}, nil
}

// deviceName is how this computer is listed among the user's devices on
// the server.
func deviceName() string {
	if host, err := os.Hostname(); err == nil && host != "" {
		return "Meron on " + strings.TrimSuffix(host, ".local")
	}
	return "Meron desktop"
}

type addServerRequest struct {
	url, user, password, name, into string
	// plainHTTP: the user knows the password crosses the network readable.
	plainHTTP bool
	force     bool
}

// readableOnTheWay says whether base is reached over plain HTTP off this
// computer, where the password and token cross the network readable.
func readableOnTheWay(base string) bool {
	u, err := url.Parse(base)
	if err != nil || u.Scheme != "http" {
		return false
	}
	host := u.Hostname()
	if host == "localhost" {
		return false
	}
	ip := net.ParseIP(host)
	return ip == nil || !ip.IsLoopback()
}

// addServerProfile signs in to the server at the request's address and
// keeps the profile: into, signed in to again, or the one of the same
// server and user, or a new one. The tokens it replaced are given up on
// their servers.
func (a *App) addServerProfile(ctx context.Context, request addServerRequest) (any, error) {
	user, password, name, into := request.user, request.password, request.name, request.into
	base, err := normalizeServerURL(request.url)
	if err != nil {
		return nil, err
	}
	if readableOnTheWay(base) && !request.plainHTTP {
		return nil, errors.New("the server's address is http://: the password would cross the network readable")
	}
	// Signing in again to the open profile opens it again, its other
	// windows closed: asked before signing in.
	if !request.force && a.hasDocumentWindows() && a.wouldReopen(base, user, into) {
		return windowsOpen, nil
	}
	quick, cancel := context.WithTimeout(ctx, time.Minute)
	defer cancel()
	info, err := newServerClient(base, "").info(quick)
	if err != nil {
		return nil, fmt.Errorf("%s: %w", base, err)
	}
	var token, signedInAs string
	switch {
	case info.SignIn == signInWithBrowser:
		// Whoever signs in there: the server names them.
		token, signedInAs, err = a.signInInBrowser(ctx, base, deviceName())
	case user == "" || password == "":
		err = errors.New("a name and password are needed")
	default:
		token, signedInAs, err = signInToServer(quick, base, user, password, deviceName())
	}
	if err != nil {
		return nil, err
	}
	if signedInAs == "" {
		signedInAs = user
	}
	// A window opened while it signed in is asked about too, as the server
	// names the user: the token, not kept, is given up.
	if !request.force && a.hasDocumentWindows() && a.wouldReopen(base, signedInAs, into) {
		go signOutOfServer(base, token)
		return windowsOpen, nil
	}
	added, err := a.servers.add(base, signedInAs, token, name, info.Name, into)
	if err != nil {
		// Not kept: given up there too.
		go signOutOfServer(base, token)
		return nil, err
	}
	a.logf("profile: signed in to server profile %s", added.Profile.ID)
	// The open one, signed in to again, opens on the new sign-in: before
	// its old token goes, which it would hear of as a sign-out.
	var switchErr error
	if s := currentServerSession(); s != nil && !s.ended.Load() && replacesProfile(added, s.profile.ID) {
		switchErr = a.switchProfile(added.Profile.ID)
	}
	for _, replaced := range added.Replaced {
		go signOutOfServer(replaced.Profile.URL, replaced.Token)
		removeFetchedFiles(replaced.Profile.TokenKey)
	}
	// Gone from the list: their drafts and the rest of the page they kept,
	// and their files, go with them. The page swapping one out later
	// keeps nothing of it (profileStorageHandler).
	for _, id := range added.Displaced {
		removeProfileStorage(id)
		removeProfileFiles(id)
	}
	if switchErr != nil {
		return nil, switchErr
	}
	return map[string]any{"id": added.Profile.ID, "label": profileDisplayName(added.Profile)}, nil
}

// replacesProfile says whether added is id signed in to again, or takes
// its place, being of its server and user.
func replacesProfile(added addedServer, id string) bool {
	if added.Profile.ID == id {
		return true
	}
	return slices.Contains(added.Displaced, id)
}

// wouldReopen says whether signing in to base as user (into a profile)
// changes the profile open: signs in to it again, or displaces it, being
// of the same server and user (as the server may name the user, roughly).
func (a *App) wouldReopen(base, user, into string) bool {
	if into != "" && a.isOpenProfile(into) {
		return true
	}
	for _, id := range a.servers.ofServerUser(base, user) {
		if a.isOpenProfile(id) {
			return true
		}
	}
	return false
}

// hasDocumentWindows says whether a composer or thread window is open.
func (a *App) hasDocumentWindows() bool {
	a.composeMu.Lock()
	defer a.composeMu.Unlock()
	return a.composeWindow != nil || len(a.threadWindows) > 0
}

// removeServerProfile forgets the profile id, its token and what the app
// kept of it; this computer's mail opens if it was open.
func (a *App) removeServerProfile(id string) error {
	wasActive := false
	if p := a.servers.activeProfile(); p != nil && p.ID == id {
		wasActive = true
	}
	profile, token, err := a.servers.remove(id)
	if err != nil {
		return err
	}
	a.logf("profile: removed server profile %s", id)
	removeProfileStorage(id)
	removeProfileFiles(id)
	if token != "" {
		go signOutOfServer(profile.URL, token)
	}
	if s := currentServerSession(); wasActive || (s != nil && s.profile.ID == id) {
		return a.switchProfile(localProfileID)
	}
	return nil
}

// removeFetchedFiles drops the server's files a sign-in fetched here.
func removeFetchedFiles(tokenKey string) {
	if !signInPattern.MatchString(tokenKey) {
		return
	}
	for _, key := range []string{serverMediaFolder + tokenKey, secureMediaPrefix + serverMediaFolder + tokenKey} {
		if path, err := mediaFilePath(key); err == nil {
			_ = os.RemoveAll(path)
		}
	}
}

// removeProfileFiles drops the server's files every sign-in of the profile
// id fetched here: its sign-in keys are id-<suffix>.
func removeProfileFiles(id string) {
	if !profileIDPattern.MatchString(id) || id == localProfileID {
		return
	}
	for _, folder := range []string{serverMediaFolder, secureMediaPrefix + serverMediaFolder} {
		path, err := mediaFilePath(folder)
		if err != nil {
			continue
		}
		entries, _ := os.ReadDir(path)
		for _, entry := range entries {
			if signInPattern.MatchString(entry.Name()) && strings.HasPrefix(entry.Name(), id+"-") {
				_ = os.RemoveAll(filepath.Join(path, entry.Name()))
			}
		}
	}
}

// signOutOfServer tells the server at base the device gave token up. A
// courtesy, so it is listed no longer there: the token goes either way.
func signOutOfServer(base, token string) {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	c := newServerClient(base, token)
	req, err := c.request(ctx, http.MethodPost, "/api/sign-out", nil, nil)
	if err != nil {
		return
	}
	resp, err := c.http.Do(req)
	if err != nil {
		return
	}
	_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 64<<10))
	_ = resp.Body.Close()
}
