package meron

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	wailsRuntime "meron/internal/desktopruntime"
)

// A server session is the open server profile (server_profiles.go): while
// there is one, the page's commands, its /media/ and /composer/upload, and
// the events it hears are the server's, through Go, which adds the device
// token (docs/desktop-server-profiles.md). The page keeps calling Invoke as
// it does on this computer's mail; the token never reaches it. The local
// core keeps running for this computer's accounts, whose new mail is still
// notified, but nothing of it reaches the page.

var activeServerSession atomic.Pointer[serverSession]

// currentServerSession is the open server profile's session, or nil on this
// computer's mail.
func currentServerSession() *serverSession { return activeServerSession.Load() }

type serverSession struct {
	app     *App
	profile serverProfile
	// client's token is set before ready closes, and read only after.
	client    *serverClient
	ready     chan struct{}
	readyOnce sync.Once
	ctx       context.Context
	cancel    context.CancelFunc
	// endOnce is done once, the first caller's; the others wait for it.
	endOnce sync.Once
	// ended: the session refuses all, until the main page loads again.
	ended atomic.Bool
	// toLocal: it ended by itself (signed out, its token unreadable), and
	// this computer's mail opens next, whatever servers.json could keep;
	// a switch since opens the profile chosen.
	toLocal atomic.Bool

	infoMu sync.Mutex
	info   *serverInfo
	takes  map[string]bool
	// infoErr is the last failure to ask, given to those who ask before
	// infoRetry rather than each waiting out a timeout of its own.
	infoErr   error
	infoRetry time.Time

	proxyOnce sync.Once
	handler   http.Handler

	// oauth is the mailbox sign-in under way (server_oauth.go).
	oauthMu sync.Mutex
	oauth   *serverOAuthAttempt
}

// openServerSession opens the active server profile, if one is chosen and
// signed in. Not in the web version, which is this computer's mail served
// to a browser.
func (a *App) openServerSession() {
	if serverMode || a.servers == nil {
		return
	}
	profile := a.servers.activeProfile()
	if profile == nil {
		return
	}
	s := newServerSession(a, *profile, newServerClient(profile.URL, ""))
	activeServerSession.Store(s)
	a.logf("profile: opened server profile %s", profile.ID)
	// Not waited for: the core may first need the page (a store another
	// Meron has open, or a newer one), whose answers are this app's own.
	go s.loadToken()
	go func() { _, _ = s.serverInfo() }()
	go s.runEvents()
}

// newServerSession is a session on client's server, ready once it has a
// token.
func newServerSession(a *App, profile serverProfile, client *serverClient) *serverSession {
	ctx, cancel := context.WithCancel(context.Background())
	s := &serverSession{app: a, profile: profile, client: client, ready: make(chan struct{}), ctx: ctx, cancel: cancel}
	if client.token != "" {
		s.readyOnce.Do(func() { close(s.ready) })
	}
	return s
}

func (s *serverSession) loadToken() {
	token := s.app.servers.token(s.profile)
	if token == "" {
		s.app.logf("profile: the token of server profile %s can't be read", s.profile.ID)
		// This computer's mail opens, not this one again and again: the
		// notice says so, and Settings opens it once the keyring answers.
		s.end(profileNotice{Kind: "could_not_open", Profile: s.profile.ID, Server: profileDisplayName(s.profile)}, false)
		return
	}
	s.client.token = token
	s.readyOnce.Do(func() { close(s.ready) })
}

// errProfileClosed answers what the page asks of a server profile that has
// ended: it is on this computer's mail again once it reloads.
var errProfileClosed = errors.New("the server profile is closed")

// wait holds a request to the server until the session has its token.
func (s *serverSession) wait(ctx context.Context) error {
	select {
	case <-s.ready:
	case <-ctx.Done():
		return ctx.Err()
	case <-s.ctx.Done():
	}
	if s.ended.Load() || s.ctx.Err() != nil {
		return errProfileClosed
	}
	return nil
}

// close ends the session: its event stream, and what it forwards.
func (s *serverSession) close() {
	s.cancel()
	activeServerSession.CompareAndSwap(s, nil)
}

// serverInfo is the server's /api/info, asked once it answers.
func (s *serverSession) serverInfo() (*serverInfo, error) {
	s.infoMu.Lock()
	defer s.infoMu.Unlock()
	if s.info != nil {
		return s.info, nil
	}
	if s.infoErr != nil && time.Now().Before(s.infoRetry) {
		return nil, s.infoErr
	}
	ctx, cancel := context.WithTimeout(s.ctx, 15*time.Second)
	defer cancel()
	info, err := s.client.info(ctx)
	if err != nil {
		s.infoErr, s.infoRetry = err, time.Now().Add(infoRetryAfter)
		return nil, err
	}
	s.info = &info
	s.takes = make(map[string]bool, len(info.Commands))
	for _, method := range info.Commands {
		s.takes[method] = true
	}
	return s.info, nil
}

// infoRetryAfter is how long a failure to reach the server answers for it.
const infoRetryAfter = 10 * time.Second

// serverTakes says whether the server runs command: only those it lists are
// sent to it, so nothing meant for this computer (a local file's path, say)
// goes to the server.
func (s *serverSession) serverTakes(command string) (bool, error) {
	if _, err := s.serverInfo(); err != nil {
		return false, err
	}
	s.infoMu.Lock()
	defer s.infoMu.Unlock()
	return s.takes[command], nil
}

func (s *serverSession) call(ctx context.Context, method string, params map[string]any) (any, error) {
	if err := s.wait(ctx); err != nil {
		return nil, err
	}
	result, err := s.client.call(ctx, method, params)
	if errors.Is(err, errSignedOut) {
		s.signedOut()
	}
	// Cut short by the event stream hearing it first.
	if err != nil && !errors.Is(err, errSignedOut) && s.ended.Load() {
		return nil, errProfileClosed
	}
	return result, err
}

// signedOut is the server refusing the token: the profile is signed out,
// listed still to sign in to again, and the window opens on this computer's
// mail, as Android's signedOutOfServer has it.
func (s *serverSession) signedOut() {
	s.end(profileNotice{Kind: "signed_out", Profile: s.profile.ID, Server: profileDisplayName(s.profile)}, true)
}

// end ends the session for the page: its windows close, and the main one
// opens on this computer's mail. Until it has, the session stays, refusing
// what the server's page asks (pageOpened): none of it reaches this
// computer's mail.
func (s *serverSession) end(notice profileNotice, signedOut bool) {
	first := false
	s.endOnce.Do(func() {
		first = true
		s.ended.Store(true)
		if notice.Kind != "" {
			// Ended by itself: this computer's mail opens next, whatever
			// servers.json can keep, and on the next start too; the
			// profile, signed in to again, opens when chosen.
			s.toLocal.Store(true)
			if p := s.app.servers.activeProfile(); p != nil && p.ID == s.profile.ID && p.TokenKey == s.profile.TokenKey {
				_ = s.app.servers.setActive(localProfileID)
			}
		}
		if signedOut {
			s.app.logf("profile: the server signed out server profile %s", s.profile.ID)
			if s.app.servers.signedOut(s.profile.ID, s.client.token) {
				// Of no use without the sign-in.
				removeFetchedFiles(s.profile.TokenKey)
			}
		}
		if notice.Kind != "" {
			setPageNotice(notice)
		}
		s.cancel()
	})
	// Ended already: only a switch (no notice) loads the page again, on
	// the profile chosen now.
	if !first && notice.Kind != "" {
		return
	}
	// A draft in them can't be saved to the server any more.
	s.app.closeDocumentWindows()
	if s.app.ctx != nil {
		wailsRuntime.WindowReload(s.app.ctx)
	}
}

// pageOpened is the main page opening, as it tells Go (profile_page.go):
// an ended session gives way to the profile open now. The page it ended
// under doesn't tell: it opened before.
func pageOpened() {
	if s := currentServerSession(); s != nil && s.ended.Load() {
		if activeServerSession.CompareAndSwap(s, nil) && s.app != nil && !s.toLocal.Load() {
			s.app.openServerSession()
		}
	}
}

// switchProfile opens the app on id: the window loads again on it, its
// other windows closed. Until its main page has opened, nothing the page
// before asks reaches either profile's mail: the session it was on ends, or
// one stands in for this computer's.
func (a *App) switchProfile(id string) error {
	if serverMode {
		return errors.New("profiles are the desktop app's")
	}
	if err := a.servers.setActive(id); err != nil {
		return err
	}
	s := currentServerSession()
	if s == nil {
		s = newServerSession(a, serverProfile{ID: localProfileID}, newServerClient("", ""))
		if !activeServerSession.CompareAndSwap(nil, s) {
			s.cancel()
			if s = currentServerSession(); s == nil {
				return errors.New("the profile changed meanwhile")
			}
		}
	}
	a.logf("profile: switching to %s", id)
	s.toLocal.Store(false)
	s.end(profileNotice{}, false)
	return nil
}

// closeDocumentWindows closes every window but the main one, without
// asking to keep their drafts: the composer's, threads', message sources'
// and .eml readers', all of the profile being left.
func (a *App) closeDocumentWindows() {
	a.composeMu.Lock()
	var windows []emlReaderWindow
	if a.composeWindow != nil {
		a.composeWindow.closing.Store(true)
		windows = append(windows, a.composeWindow.window)
	}
	for _, reader := range a.threadWindows {
		reader.closing.Store(true)
		windows = append(windows, reader.window)
	}
	a.composeMu.Unlock()
	for _, window := range windows {
		window.Close()
	}
	wailsRuntime.CloseOtherWindows()
}

// profileNotice is what the page is told as it opens after the profile
// changed under it: a server signed this app out (signed_out), or a
// profile's token couldn't be read (could_not_open).
type profileNotice struct {
	Kind    string `json:"kind"`
	Profile string `json:"profile"`
	Server  string `json:"server"`
}

var (
	pageNoticeMu sync.Mutex
	pageNotice   *profileNotice
)

func setPageNotice(notice profileNotice) {
	pageNoticeMu.Lock()
	pageNotice = &notice
	pageNoticeMu.Unlock()
}

// takePageNotice is the notice, told once.
func takePageNotice() *profileNotice {
	pageNoticeMu.Lock()
	defer pageNoticeMu.Unlock()
	notice := pageNotice
	pageNotice = nil
	return notice
}

// profileDisplayName is the name a profile goes by: the user's, the
// server's, or its host.
func profileDisplayName(p serverProfile) string {
	if p.Name != "" {
		return p.Name
	}
	if p.ServerName != "" {
		return p.ServerName
	}
	if u, err := url.Parse(p.URL); err == nil && u.Host != "" {
		return u.Host
	}
	return p.URL
}

// runEvents relays the server's event stream to the page, and its new mail,
// chat messages and reminders to the desktop's notifications, reconnecting
// until the session ends.
func (s *serverSession) runEvents() {
	if s.wait(s.ctx) != nil {
		return
	}
	// Its mail and reminders are notified here, with no account of this
	// computer's own to have asked for it.
	requestNotificationPermission()
	backoff := time.Second
	for s.ctx.Err() == nil {
		started := time.Now()
		ctx, cancel := context.WithCancel(s.ctx)
		reminds := remindersShown()
		go func() {
			// Notifications allowed or refused since: the stream says so anew.
			ticker := time.NewTicker(time.Minute)
			defer ticker.Stop()
			for remindersShown() == reminds {
				select {
				case <-ctx.Done():
					return
				case <-ticker.C:
				}
			}
			cancel()
		}()
		err := s.client.events(ctx, reminds, s.onEvent)
		cancel()
		if s.ctx.Err() != nil {
			return
		}
		if errors.Is(err, errSignedOut) {
			s.signedOut()
			return
		}
		// A stream that ran a while was fine: start over from a second.
		if time.Since(started) > time.Minute {
			backoff = time.Second
		}
		select {
		case <-s.ctx.Done():
			return
		case <-time.After(backoff):
		}
		backoff = min(backoff*2, 30*time.Second)
	}
}

// remindersShown says whether this computer shows reminders: the server keeps
// those due for an app that does.
func remindersShown() bool {
	switch notificationPermission() {
	case "granted", "unsupported":
		remindersWereShown.Store(true)
	case "denied":
		remindersWereShown.Store(false)
	}
	// Undetermined, it is not asked yet, or didn't say in time: as before.
	return remindersWereShown.Load()
}

// remindersWereShown is what remindersShown last learnt.
var remindersWereShown atomic.Bool

func (s *serverSession) onEvent(name string, detail any) {
	if currentServerSession() != s || s.app.ctx == nil {
		return
	}
	wailsRuntime.EventsEmit(s.app.ctx, name, detail)
	switch name {
	case "mail.newMessages":
		// Not withdrawn once read: that asks this computer's store.
		s.app.deliverNewMail(detail, s.profile.TokenKey)
	case "reminder.due":
		s.app.deliverServerReminder(detail, s.profile.TokenKey)
	case "chat.arrived", "chat.settled":
		s.app.handleChatEvent(s.profile.TokenKey, name, detail)
	case "gateway.streamOpened":
		s.withdrawSettledChats()
	}
}

// localOnServer are the commands this app answers itself on a server
// profile as on its own mail: its windows, tray, dialogs and system, and
// what it keeps of its own (the composer windows' drafts, translation).
var localOnServerPrefixes = []string{
	"window.", "tray.", "threadWindow.", "i18n.", "update.", "log.", "appIcon.", "translate.", "eml.", "storage.",
	// The app's profiles: the Settings page's, on any of them.
	"profile.",
}

var localOnServer = map[string]bool{
	"composer.isOpen": true, "composer.setMainDrafts": true, "composer.claimDraft": true,
	"composer.closeResponded": true, "composer.discardDraft": true, "composer.getDraft": true,
	"composer.setDraft": true, "composer.focusDraft": true, "composer.closeWindow": true,
	"composer.openAttachment": true,
	"mailto.consumePending":   true, "notification.consumePendingClicks": true,
	"store.askOtherToQuit": true, "store.openNewer": true,
	"app.notificationPermission": true, "app.requestNotificationPermission": true,
	"app.openNotificationSettings": true, "app.quit": true, "app.holdQuit": true, "app.exit": true,
	"changelog.fetch": true, "system.openURL": true, "system.appearance": true, "system.clock": true,
	"system.dates": true,
	// This computer's core, which keeps the profile's token: a store
	// another Meron has open, or a newer one, is the page's to answer.
	"core.status":       true,
	"system.serverMode": true, "system.pickImageFile": true,
	// Printed here; its images load from /media/, which is the server's.
	"mail.print": true,
	// Fetched from this computer, as on its own mail, and served from here.
	"mail.cacheRemoteImage": true,
}

func isLocalOnServer(command string) bool {
	if localOnServer[command] {
		return true
	}
	for _, prefix := range localOnServerPrefixes {
		if strings.HasPrefix(command, prefix) {
			return true
		}
	}
	return false
}

// offOnServer answer what a server doesn't offer, as the web page on it has
// them (lib/gateway.ts): no device sync or OpenPGP, no local store to
// migrate, and no send later, MCP or chat on a server from before it had them,
// or whose administrator doesn't offer chat. A board's folder needs no watch
// here: the server keeps its mailboxes synced.
var offOnServer = map[string]any{
	"watch.start": map[string]any{"ok": true},
	"watch.stop":  map[string]any{"ok": true},
	"sync.status": map[string]any{
		"enabled": false, "folder_path": nil, "transport_kind": nil, "webdav_url": nil,
		"webdav_username": nil, "error_kind": nil, "group_id": nil,
	},
	"scheduled.list":         map[string]any{"items": []any{}},
	"chat.accounts":          map[string]any{"services": []any{}, "accounts": []any{}},
	"chat.list":              map[string]any{"chats": []any{}, "folders": []any{}},
	"pgp.keys.forRecipients": map[string]any{"enabled": false, "own_key_unusable": false, "missing": []any{}},
	"mcp.pending":            []any{},
}

// stagingCommands put files the user picked, dropped or pasted in the
// composer's folder, given stage: on a server they go on to the server.
var stagingCommands = map[string]bool{
	"system.pickFiles": true, "system.pickImageFiles": true, "system.readDroppedFiles": true,
	"composer.readClipboardImage": true,
}

// keyedLocalCommands act here on a file of the server's, by its /media/ key:
// the file is fetched first.
var keyedLocalCommands = map[string]bool{
	"mail.saveAttachment": true, "mail.openAttachment": true, "mail.dragAttachment": true, "mail.copyImage": true,
}

// invokeOnServer runs a command of the page's on the open server profile.
// What it asks the server is under the session's context, which ends with
// it; ctx is the call's own, for what runs here (a dialog's window).
func (a *App) invokeOnServer(ctx context.Context, s *serverSession, command string, payload map[string]any) (any, error) {
	if s.ended.Load() {
		// The page of a server that signed this app out, as it goes:
		// only the app's own windows and system answer it.
		if isLocalOnServer(command) && !stagingCommands[command] && !keyedLocalCommands[command] {
			return a.invokeLocal(ctx, command, payload)
		}
		return nil, errProfileClosed
	}
	if stagingCommands[command] {
		if stage, _ := payload["stage"].(bool); stage {
			result, err := a.invokeLocal(ctx, command, payload)
			if err != nil {
				return nil, err
			}
			return s.stageOnServer(s.ctx, result)
		}
		return a.invokeLocal(ctx, command, payload)
	}
	if keyedLocalCommands[command] {
		key, _ := payload["key"].(string)
		local, err := s.keyHere(s.ctx, key)
		if err != nil {
			return nil, err
		}
		here := make(map[string]any, len(payload))
		for k, v := range payload {
			here[k] = v
		}
		here["key"] = local
		return a.invokeLocal(ctx, command, here)
	}
	if command == "system.check" {
		return a.systemCheckOnServer(s.ctx, s)
	}
	if provider, ok := serverSignInCommands[command]; ok {
		if takes, err := s.serverTakes("oauth." + provider + "Begin"); err != nil || !takes {
			return nil, errors.New("this server adds no Gmail or Outlook.com mailboxes")
		}
		return s.signInCommand(command, payload)
	}
	if command == "oauth.cancelRedirect" {
		// One this app began, waiting for the browser here; the server
		// ends it below.
		state, _ := payload["state"].(string)
		s.cancelOAuth(state)
	}
	if isLocalOnServer(command) {
		return a.invokeLocal(ctx, command, payload)
	}
	takes, err := s.serverTakes(command)
	if err != nil && s.ended.Load() {
		return nil, errProfileClosed
	}
	if err != nil {
		return nil, fmt.Errorf("the server can't be reached: %w", err)
	}
	if takes {
		call := func(method string, params map[string]any) (any, error) { return s.call(s.ctx, method, params) }
		switch command {
		// The server's feeds, a file of this computer's.
		case "rss.exportOpml":
			return a.exportOpml(ctx, payload, call)
		case "rss.importOpml":
			return a.importOpml(ctx, payload, call)
		}
		return s.call(s.ctx, command, payload)
	}
	if answer, ok := offOnServer[command]; ok {
		return answer, nil
	}
	return nil, fmt.Errorf("%s isn't offered on this server", command)
}

// systemCheckOnServer is this app's own check (its platform, its tray), with
// what the server says of its mail.
func (a *App) systemCheckOnServer(ctx context.Context, s *serverSession) (any, error) {
	local, err := a.systemCheck()
	if err != nil {
		return nil, err
	}
	merged, _ := local.(map[string]any)
	if merged == nil {
		return local, nil
	}
	remote, err := s.call(ctx, "system.check", nil)
	if err != nil {
		return nil, err
	}
	if m, ok := remote.(map[string]any); ok {
		for _, key := range []string{"mail_engine", "meron_mail", "accounts_locked"} {
			if v, ok := m[key]; ok {
				merged[key] = v
			}
		}
	}
	// What its own page can't do, this app can: add mailboxes, where the
	// server lets its users, and sign in to Gmail and Outlook.com, where
	// they may be on any server (server_oauth.go).
	takes := func(command string) bool {
		ok, _ := s.serverTakes(command)
		return ok
	}
	merged["mailboxes_addable"] = takes("account.addPassword")
	merged["feeds"] = takes("account.addRSS")
	merged["send_later"] = takes("scheduled.create")
	if m, ok := remote.(map[string]any); ok && m["send_later"] == false {
		// Off for this user alone.
		merged["send_later"] = false
	}
	if m, ok := remote.(map[string]any); ok {
		// A server from before says nothing: the app asks for feeds itself.
		merged["feeds_scheduled"] = m["feeds_scheduled"] == true
	}
	merged["mcp"] = takes("mcp.status")
	merged["gmail_oauth_configured"] = takes("oauth.gmailBegin")
	merged["outlook_oauth_configured"] = takes("oauth.outlookBegin")
	// Where mailboxes are on the server's own mail servers only, it adds
	// them there: the dialog's guesses would be refused.
	if info, err := s.serverInfo(); err == nil {
		merged["mailbox_hosts"] = info.MailboxHosts
	}
	// No database here: the mail is the server's.
	merged["database_path"] = ""
	return merged, nil
}

// stageOnServer sends the files a command staged here on to the server, and
// answers with the server's keys in place of the local ones, which go.
func (s *serverSession) stageOnServer(ctx context.Context, result any) (any, error) {
	if result == nil {
		return nil, nil
	}
	// The answer as JSON values: a map, or a struct (a pasted image).
	raw, err := json.Marshal(result)
	if err != nil {
		return nil, err
	}
	var answer any
	if err := json.Unmarshal(raw, &answer); err != nil {
		return nil, err
	}
	m, ok := answer.(map[string]any)
	if !ok {
		return answer, nil
	}
	var staged []map[string]any
	if files, ok := m["files"].([]any); ok {
		for _, f := range files {
			if file, ok := f.(map[string]any); ok {
				staged = append(staged, file)
			}
		}
	} else if key, _ := m["key"].(string); key != "" {
		staged = append(staged, m)
	}
	var failed error
	var uploaded []string
	for _, file := range staged {
		if failed == nil {
			failed = s.uploadStaged(ctx, file)
			if _, ok := file[localStagedKey]; ok {
				key, _ := file["key"].(string)
				uploaded = append(uploaded, key)
			}
		}
	}
	// What is left here, uploaded or not.
	for _, file := range staged {
		removeLocalStaged(file)
	}
	if failed != nil {
		// The page gets none of them: those the server has would only
		// take up its room for files until they expire.
		if len(uploaded) > 0 {
			_, _ = s.call(ctx, "composer.releaseFiles", map[string]any{"keys": uploaded})
		}
		return nil, failed
	}
	return m, nil
}

// localStagedKey keeps the key of a file staged here, while it is uploaded.
const localStagedKey = "_local_key"

func (s *serverSession) uploadStaged(ctx context.Context, file map[string]any) error {
	if err := s.wait(ctx); err != nil {
		return err
	}
	key, _ := file["key"].(string)
	if !isComposerFileKey(key) {
		return fmt.Errorf("not a staged file")
	}
	path, err := mediaFilePath(key)
	if err != nil {
		return err
	}
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer func() { _ = f.Close() }()
	info, err := f.Stat()
	if err != nil {
		return err
	}
	name, _ := file["name"].(string)
	if name == "" {
		name, _ = file["filename"].(string)
	}
	contentType, _ := file["mime"].(string)
	if contentType == "" {
		contentType = "application/octet-stream"
	}
	answer, err := s.client.upload(ctx, name, contentType, f, info.Size())
	if errors.Is(err, errSignedOut) {
		s.signedOut()
	}
	if err != nil {
		return fmt.Errorf("upload %s: %w", name, err)
	}
	file[localStagedKey] = key
	for _, field := range []string{"key", "size", "digest"} {
		if v, ok := answer[field]; ok {
			file[field] = v
		}
	}
	return nil
}

// removeLocalStaged removes the copy staged here of file.
func removeLocalStaged(file map[string]any) {
	key, _ := file[localStagedKey].(string)
	delete(file, localStagedKey)
	if key == "" {
		key, _ = file["key"].(string)
	}
	if !isComposerFileKey(key) {
		return
	}
	if path, err := mediaFilePath(key); err == nil {
		_ = os.Remove(path)
	}
}

// serverMediaFolder is where this app keeps the server files it fetched to
// act on here (save, open, drag, copy), under the profile's own folder of
// the media cache: decrypted mail's in the secure one.
const serverMediaFolder = "_server/"

// maxServerDownload bounds a server's file fetched here.
var maxServerDownload int64 = 4 << 30

// localServerMediaKey is the key, here, of the server's file key, under
// the profile's sign-in: signing in again, as someone else maybe, starts
// another folder.
func (s *serverSession) localServerMediaKey(key string) (string, error) {
	if key == "" || strings.Contains(key, "..") || strings.HasPrefix(key, "/") || strings.Contains(key, "\\") {
		return "", errors.New("invalid attachment key")
	}
	if rest, ok := strings.CutPrefix(key, secureMediaPrefix); ok {
		return secureMediaPrefix + serverMediaFolder + s.profile.TokenKey + "/" + rest, nil
	}
	return serverMediaFolder + s.profile.TokenKey + "/" + key, nil
}

// keyHere is the key here of a file the page names: one this app serves
// itself (a remote image it cached) as it is, a server's once fetched.
func (s *serverSession) keyHere(ctx context.Context, key string) (string, error) {
	if servedHereOnServer(key) {
		return key, nil
	}
	return s.fetchMedia(ctx, key)
}

// fetchMedia brings the server's file key here, if not here already, and
// answers with its key here.
func (s *serverSession) fetchMedia(ctx context.Context, key string) (string, error) {
	local, err := s.localServerMediaKey(key)
	if err != nil {
		return "", err
	}
	path, err := mediaFilePath(local)
	if err != nil {
		return "", err
	}
	if info, err := os.Stat(path); err == nil && info.Mode().IsRegular() {
		return local, nil
	}
	if err := s.wait(ctx); err != nil {
		return "", err
	}
	resp, err := s.client.media(ctx, key)
	if errors.Is(err, errSignedOut) {
		s.signedOut()
	}
	if err != nil {
		return "", fmt.Errorf("fetch the attachment: %w", err)
	}
	defer func() { _ = resp.Body.Close() }()
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return "", err
	}
	tmp, err := os.CreateTemp(filepath.Dir(path), ".fetch-*")
	if err != nil {
		return "", err
	}
	defer func() { _ = os.Remove(tmp.Name()) }()
	n, err := io.Copy(tmp, io.LimitReader(resp.Body, maxServerDownload+1))
	if err == nil && n > maxServerDownload {
		err = errors.New("it is too large")
	}
	if err != nil {
		_ = tmp.Close()
		return "", fmt.Errorf("fetch the attachment: %w", err)
	}
	if err := tmp.Close(); err != nil {
		return "", err
	}
	if err := os.Rename(tmp.Name(), path); err != nil {
		return "", err
	}
	return local, nil
}

// servedHereOnServer are the /media/ keys this app serves itself on a server
// profile: remote images it fetched, and avatars and wallpapers the user
// picked here. The rest are the server's.
func servedHereOnServer(key string) bool {
	// And an .eml file's, opened here (eml.*).
	if strings.HasPrefix(key, "remote-images/") || strings.HasPrefix(key, "_eml/") {
		return true
	}
	if isUserMediaKey(key) {
		path, err := mediaFilePath(key)
		if err != nil {
			return false
		}
		info, err := os.Stat(path)
		return err == nil && info.Mode().IsRegular()
	}
	return false
}

// proxy forwards the page's /media/ and /composer/upload to the server, with
// the token and none of the page's cookies, and with the headers this app
// gives its own media on media.
func (s *serverSession) proxy() http.Handler {
	target, err := url.Parse(s.client.base)
	if err != nil {
		return http.NotFoundHandler()
	}
	forward := &httputil.ReverseProxy{
		Rewrite: func(pr *httputil.ProxyRequest) {
			pr.SetURL(target)
			pr.Out.Host = target.Host
			for _, h := range []string{"Cookie", "Origin", "Referer", "Authorization"} {
				pr.Out.Header.Del(h)
			}
			pr.Out.Header.Set("Authorization", "Bearer "+s.client.token)
		},
		ModifyResponse: func(resp *http.Response) error {
			resp.Header.Del("Set-Cookie")
			if resp.StatusCode == http.StatusUnauthorized {
				go s.signedOut()
			}
			if key, ok := strings.CutPrefix(resp.Request.URL.Path, strings.TrimSuffix(target.Path, "/")+"/media/"); ok {
				resp.Header.Set("Content-Security-Policy", mediaContentSecurityPolicy)
				resp.Header.Set("X-Content-Type-Options", "nosniff")
				if resp.StatusCode == http.StatusOK || resp.StatusCode == http.StatusPartialContent {
					resp.Header.Set("Content-Type", mediaContentType(key))
				}
			}
			return nil
		},
		ErrorHandler: func(w http.ResponseWriter, _ *http.Request, err error) {
			http.Error(w, "the server can't be reached", http.StatusBadGateway)
		},
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case strings.HasPrefix(r.URL.Path, "/media/"):
			if r.Method != http.MethodGet && r.Method != http.MethodHead {
				w.Header().Set("Allow", "GET, HEAD")
				http.Error(w, http.StatusText(http.StatusMethodNotAllowed), http.StatusMethodNotAllowed)
				return
			}
		case r.URL.Path == composerUploadPath:
			// As here: a form in a message can't set the header.
			if r.Method != http.MethodPost || r.Header.Get(composerUploadHeader) == "" {
				http.Error(w, http.StatusText(http.StatusForbidden), http.StatusForbidden)
				return
			}
		default:
			http.NotFound(w, r)
			return
		}
		forward.ServeHTTP(w, r)
	})
}

// serveOnServer answers a /media/ or /composer/upload request of the page's
// from the open server profile, and says whether it did.
func serveOnServer(w http.ResponseWriter, r *http.Request) bool {
	s := currentServerSession()
	if s == nil {
		return false
	}
	if key, ok := strings.CutPrefix(r.URL.Path, "/media/"); ok {
		if servedHereOnServer(key) {
			return false
		}
	} else if r.URL.Path != composerUploadPath {
		return false
	}
	if err := s.wait(r.Context()); err != nil {
		http.Error(w, err.Error(), http.StatusServiceUnavailable)
		return true
	}
	// A transfer stops with the session.
	ctx, cancel := context.WithCancel(r.Context())
	defer cancel()
	defer context.AfterFunc(s.ctx, cancel)()
	r = r.WithContext(ctx)
	s.proxyOnce.Do(func() { s.handler = s.proxy() })
	s.handler.ServeHTTP(w, r)
	return true
}
