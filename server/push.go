package main

import (
	"bytes"
	"context"
	"crypto/ecdh"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"hash/fnv"
	"io/fs"
	"log"
	"maps"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"
)

// A device an app signed in on can have new mail pushed to it, so the app
// needs no service of its own running to learn of it, and so can a browser
// with no page of the gateway's open. The app or page registers a push
// subscription (push.register): a Web Push endpoint, from a UnifiedPush
// distributor or the browser's push service say, and its keys. From then on the gateway watches the user's
// mail for as long as any of their devices is registered, with the
// credentials it keeps for background work (background.go), whether or not
// any session of theirs is around, and across restarts. When mail arrives it
// has the user's worker sync, and pushes the worker's mail.newMessages
// detail, sender, subject and a preview, encrypted to each device: the push
// service carries what it can't read. Reminders of tasks and events go the
// same way, to the devices that say they show them (reminders.go).

// pushCommands are the push commands the gateway answers itself.
var pushCommands = map[string]bool{
	"push.register":   true,
	"push.unregister": true,
}

// maxUserPushes bounds one user's registered devices.
const maxUserPushes = 20

// browserPush prefixes the registrations of browsers, named by their
// session's file name in the browsers' store; a device's is its file name in
// the devices' store alone.
const browserPush = "browser:"

// pushRegistration is a device's push subscription.
type pushRegistration struct {
	Endpoint string `json:"endpoint"`
	// P256DH is the device's key, an uncompressed P-256 point; Auth its
	// 16-byte secret.
	P256DH []byte `json:"p256dh"`
	Auth   []byte `json:"auth"`
	// Device names the device, as it signed in; empty for a browser.
	Device  string    `json:"device"`
	Created time.Time `json:"created"`
	// Expires is when the device's session ends however much it is used
	// (maxDeviceLife): pushes end with it, used or not.
	Expires time.Time `json:"expires"`
	// Reminders is whether the device shows reminders too: an app from before
	// they were pushed would drop them unseen.
	Reminders bool `json:"reminders,omitempty"`
	// Chats is whether it shows chat messages (chatpush.go), likewise.
	Chats bool `json:"chats,omitempty"`
}

// Pushes keeps each user's registered devices, in memory and in
// users/<id>/push.json, sealed under the record key for a purpose of its
// own (push:<id>), so it opens neither as a record nor in another folder. A device is named by
// its session's file name (Sessions.fileID): a keyed hash of its token,
// which gives the token away no more than the session's file does, and lets
// a registration whose device signed out or expired be found and dropped.
// A browser's is browserPush and its session's file name.
type Pushes struct {
	data   string
	keys   *Keys
	mu     sync.Mutex
	byUser map[string]map[string]pushRegistration
	// changed hears each device registered or no longer, loaded ones
	// included. Called with mu held.
	changed func(device string, registered bool)
}

func (p *Pushes) tell(device string, registered bool) {
	if p.changed != nil {
		p.changed(device, registered)
	}
}

func newPushes(data string, keys *Keys) *Pushes {
	return &Pushes{data: data, keys: keys, byUser: map[string]map[string]pushRegistration{}}
}

func (p *Pushes) path(user string) string {
	return filepath.Join(profileDir(p.data, user), "push.json")
}

// load reads every user's registrations, as the gateway starts. An error
// means some may be missing: none is dropped for it.
func (p *Pushes) load() error {
	paths, err := userFiles(p.data, "push.json")
	if err != nil {
		return err
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	var failed error
	for _, path := range paths {
		user := filepath.Base(filepath.Dir(path))
		if !validUserID.MatchString(user) {
			continue
		}
		sealed, err := os.ReadFile(path)
		if err != nil {
			failed = err
			continue
		}
		plain, err := p.keys.open(sealed, "push:"+user)
		if err != nil {
			log.Printf("push of %s: %v; dropped", shortUser(user), err)
			_ = os.Remove(path)
			continue
		}
		var devices map[string]pushRegistration
		if err := json.Unmarshal(plain, &devices); err != nil {
			log.Printf("push of %s: %v; dropped", shortUser(user), err)
			_ = os.Remove(path)
			continue
		}
		if len(devices) > 0 {
			p.byUser[user] = devices
		}
	}
	p.dedupe()
	for _, devices := range p.byUser {
		for device := range devices {
			p.tell(device, true)
		}
	}
	return failed
}

// dedupe keeps each endpoint with its newest registration only: register
// takes it from the others, but one of their files may not have been
// written for it. Called with p.mu held.
func (p *Pushes) dedupe() {
	type owner struct{ user, device string }
	newest := map[string]owner{}
	for user, devices := range p.byUser {
		for device, reg := range devices {
			if had, ok := newest[reg.Endpoint]; !ok || p.byUser[had.user][had.device].Created.Before(reg.Created) {
				newest[reg.Endpoint] = owner{user, device}
			}
		}
	}
	for user, devices := range p.byUser {
		changed := false
		for device, reg := range devices {
			if newest[reg.Endpoint] != (owner{user, device}) {
				delete(devices, device)
				changed = true
			}
		}
		if !changed {
			continue
		}
		if len(devices) == 0 {
			delete(p.byUser, user)
		}
		if err := p.save(user); err != nil {
			log.Printf("push of %s: %v", shortUser(user), err)
		}
	}
}

// save writes user's registrations. Called with p.mu held.
func (p *Pushes) save(user string) error {
	devices := p.byUser[user]
	if len(devices) == 0 {
		err := os.Remove(p.path(user))
		if errors.Is(err, fs.ErrNotExist) {
			return nil
		}
		return err
	}
	plain, err := json.Marshal(devices)
	if err != nil {
		return err
	}
	sealed, err := p.keys.seal(plain, "push:"+user)
	if err != nil {
		return err
	}
	return writeFileAtomic(p.path(user), sealed)
}

var errTooManyPushes = errors.New("too many devices registered for push")

// register keeps device's subscription, replacing one it had, and takes it
// from whoever else had it: a push subscription is a browser's or an app's,
// not a user's, and one that signed in as someone else, or again, has it
// now. It returns the other users that left with none.
func (p *Pushes) register(user, device string, reg pushRegistration) (emptied []string, err error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	devices := p.byUser[user]
	if devices == nil {
		devices = map[string]pushRegistration{}
	}
	if _, ok := devices[device]; !ok && len(devices) >= maxUserPushes {
		// Unless it takes over one of theirs, which leaves them as many.
		takesOver := false
		for _, theirs := range devices {
			takesOver = takesOver || theirs.Endpoint == reg.Endpoint
		}
		if !takesOver {
			return nil, errTooManyPushes
		}
	}
	old, had := devices[device]
	devices[device] = reg
	p.byUser[user] = devices
	if err := p.save(user); err != nil {
		if had {
			devices[device] = old
		} else {
			delete(devices, device)
		}
		if len(devices) == 0 {
			delete(p.byUser, user)
		}
		return nil, err
	}
	p.tell(device, true)
	for other, theirs := range p.byUser {
		changed := false
		for name, them := range theirs {
			if them.Endpoint == reg.Endpoint && (other != user || name != device) {
				delete(theirs, name)
				p.tell(name, false)
				changed = true
			}
		}
		if !changed {
			continue
		}
		if len(theirs) == 0 {
			delete(p.byUser, other)
			emptied = append(emptied, other)
		}
		if err := p.save(other); err != nil {
			log.Printf("push of %s: %v", shortUser(other), err)
		}
	}
	return emptied, nil
}

// unregister drops device's subscription, if it is still endpoint's (any,
// when endpoint is empty), and reports whether user has any left.
func (p *Pushes) unregister(user, device, endpoint string) (left bool, err error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	devices := p.byUser[user]
	if reg, ok := devices[device]; ok && (endpoint == "" || reg.Endpoint == endpoint) {
		delete(devices, device)
		if len(devices) == 0 {
			delete(p.byUser, user)
		}
		if err = p.save(user); err != nil {
			// Not gone on disk: not gone, so a retry finds it.
			devices[device] = reg
			p.byUser[user] = devices
		} else {
			p.tell(device, false)
		}
	}
	return len(p.byUser[user]) > 0, err
}

// has reports whether user has a device to push to.
func (p *Pushes) has(user string) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	return len(p.byUser[user]) > 0
}

// reminds reports whether user has a device to push reminders to.
func (p *Pushes) reminds(user string) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	for _, reg := range p.byUser[user] {
		if reg.Reminders {
			return true
		}
	}
	return false
}

// devices is a copy of user's registrations, by device.
func (p *Pushes) devices(user string) map[string]pushRegistration {
	p.mu.Lock()
	defer p.mu.Unlock()
	return maps.Clone(p.byUser[user])
}

// users are the users with a device to push to.
func (p *Pushes) users() []string {
	p.mu.Lock()
	defer p.mu.Unlock()
	return slices.Sorted(maps.Keys(p.byUser))
}

// prune drops the registrations of devices no longer signed in, or whose
// session is past its life at now, and returns the users left with none.
func (p *Pushes) prune(signedIn func(device string) bool, now time.Time) []string {
	p.mu.Lock()
	defer p.mu.Unlock()
	var emptied []string
	for user, devices := range p.byUser {
		changed := false
		for device, reg := range devices {
			if !signedIn(device) || (!reg.Expires.IsZero() && now.After(reg.Expires)) {
				delete(devices, device)
				p.tell(device, false)
				changed = true
			}
		}
		if !changed {
			continue
		}
		if len(devices) == 0 {
			delete(p.byUser, user)
			emptied = append(emptied, user)
		}
		if err := p.save(user); err != nil {
			log.Printf("push of %s: %v", shortUser(user), err)
		}
	}
	return emptied
}

// removeAll drops every registration: background work was turned off.
func (p *Pushes) removeAll() error {
	p.mu.Lock()
	defer p.mu.Unlock()
	for _, devices := range p.byUser {
		for device := range devices {
			p.tell(device, false)
		}
	}
	p.byUser = map[string]map[string]pushRegistration{}
	paths, err := userFiles(p.data, "push.json")
	if err != nil {
		return err
	}
	for _, path := range paths {
		if err := os.Remove(path); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
	}
	return nil
}

// fileID names the session token is in its store: a keyed hash of it, which
// the session's file is called. Kept elsewhere, it says whether the session
// is still signed in (stored), giving the token away no more than the file.
func (s *Sessions) fileID(token string) string {
	if s.store != nil {
		return filepath.Base(s.store.path(token))
	}
	sum := sha256.Sum256([]byte("meron-session-file:" + token))
	return hex.EncodeToString(sum[:])
}

// removeStored signs out the session named id (fileID).
func (s *Sessions) removeStored(id string) {
	s.mu.Lock()
	var live string
	for token := range s.byID {
		if s.fileID(token) == id {
			live = token
		}
	}
	s.mu.Unlock()
	if live != "" {
		s.remove(live)
	} else if s.store != nil && id != "" && filepath.Base(id) == id {
		if err := os.Remove(filepath.Join(s.store.dir, id)); err != nil && !errors.Is(err, fs.ErrNotExist) {
			log.Printf("sessions: delete: %v", err)
		}
	}
}

// stored reports whether the session named id (fileID) is still signed in.
func (s *Sessions) stored(id string) bool {
	if s.store == nil {
		s.mu.Lock()
		defer s.mu.Unlock()
		for token := range s.byID {
			if s.fileID(token) == id {
				return true
			}
		}
		return false
	}
	_, err := os.Stat(filepath.Join(s.store.dir, id))
	return err == nil
}

// pushRegisterRequest is push.register's params: a Web Push subscription,
// its keys base64url, as UnifiedPush and browsers give them.
type pushRegisterRequest struct {
	Endpoint string `json:"endpoint"`
	P256DH   string `json:"p256dh"`
	Auth     string `json:"auth"`
	// Reminders is whether the device shows reminders as well as mail.
	Reminders bool `json:"reminders"`
	// Chats is whether it shows chat messages.
	Chats bool `json:"chats"`
}

func decodeBase64URL(value string) ([]byte, error) {
	value = strings.TrimRight(strings.TrimSpace(value), "=")
	return base64.RawURLEncoding.DecodeString(value)
}

func (s *Server) pushCommand(w http.ResponseWriter, r *http.Request, session *Session, method string, params json.RawMessage) {
	// Unregistering is always possible where background work is: a device
	// withdraws even while nothing is pushed (no watchers).
	if s.pushes == nil || !s.cfg.Background || (s.pusher == nil && method != "push.unregister") {
		apiError(w, http.StatusForbidden, "not available")
		return
	}
	device, ok := s.pushDevice(session)
	if !ok {
		apiError(w, http.StatusForbidden, "not available")
		return
	}
	switch method {
	case "push.register":
		var request pushRegisterRequest
		if err := json.Unmarshal(params, &request); err != nil {
			apiError(w, http.StatusBadRequest, "bad request")
			return
		}
		if !validPushEndpoint(request.Endpoint, s.cfg.AllowPrivateHosts) {
			apiError(w, http.StatusUnprocessableEntity, "the push endpoint must be an HTTPS URL")
			return
		}
		p256dh, err := decodeBase64URL(request.P256DH)
		if err == nil {
			_, err = ecdh.P256().NewPublicKey(p256dh)
		}
		if err != nil {
			apiError(w, http.StatusUnprocessableEntity, "p256dh must be a P-256 public key, base64url")
			return
		}
		auth, err := decodeBase64URL(request.Auth)
		if err != nil || len(auth) != 16 {
			apiError(w, http.StatusUnprocessableEntity, "auth must be 16 bytes, base64url")
			return
		}
		allowed, err := s.users.backgroundAllowed(session.User, s.cfg.Background)
		if err != nil {
			log.Printf("push.register of %s: %v", shortUser(session.User), err)
			apiError(w, http.StatusInternalServerError, "something went wrong")
			return
		}
		if !allowed {
			apiError(w, http.StatusForbidden, "background work is off for this user")
			return
		}
		done, ok := s.inflight.take(session.User)
		if !ok {
			apiError(w, http.StatusTooManyRequests, "too many requests at once")
			return
		}
		defer done()
		reg := pushRegistration{
			Endpoint: request.Endpoint, P256DH: p256dh, Auth: auth, Device: session.Device,
			Created: time.Now().UTC(), Expires: session.created.Add(s.sessionsOf(session).life()).UTC(),
			Reminders: request.Reminders, Chats: request.Chats,
		}
		emptied, err := s.registerPush(r.Context(), session, device, reg)
		if errors.Is(err, errTooManyPushes) {
			apiError(w, http.StatusUnprocessableEntity, err.Error())
			return
		} else if errors.Is(err, errSignedOut) {
			apiError(w, http.StatusUnauthorized, "signed out")
			return
		} else if err != nil {
			log.Printf("push.register of %s: %v", shortUser(session.User), err)
			apiError(w, http.StatusInternalServerError, "something went wrong")
			return
		}
		// Whoever had this subscription before has it no longer: their
		// mail would show to whoever uses the browser now.
		for _, user := range emptied {
			lock := s.lifecycle(user)
			lock.Lock()
			if !s.pushes.has(user) {
				s.endBackground(user)
			}
			lock.Unlock()
		}
		s.remindersChanged(session.User)
		if session.Device == "" {
			// Kept signed in while unused (pushedBrowser), across the
			// browser's restarts too: the cookie lasts as long as the session.
			s.setSessionCookie(w, session.id, session.created.Add(s.sessions.life()))
		}
		writeJSON(w, http.StatusOK, map[string]any{"result": map[string]bool{"ok": true}})
	case "push.unregister":
		if err := s.unregisterPush(session.User, device, ""); err != nil {
			apiError(w, http.StatusInternalServerError, "something went wrong")
			return
		}
		if session.Device == "" {
			// Back to a browser's usual: signed out as it closes.
			s.setSessionCookie(w, session.id, time.Time{})
		}
		writeJSON(w, http.StatusOK, map[string]any{"result": map[string]bool{"ok": true}})
	}
}

// sessionsOf is the store session is in: the devices' for an app's, the
// browsers' for a page's.
func (s *Server) sessionsOf(session *Session) *Sessions {
	if session.Device != "" {
		return s.devices
	}
	return s.sessions
}

// pushDevice names session's registrations (Pushes): its file name in its
// store, prefixed with browserPush for a browser's.
func (s *Server) pushDevice(session *Session) (string, bool) {
	if session.Device != "" {
		if s.devices == nil {
			return "", false
		}
		return s.devices.fileID(session.id), true
	}
	return browserPush + s.sessions.fileID(session.id), true
}

// pushSignedIn reports whether the session that registered as device is
// still signed in.
func (s *Server) pushSignedIn(device string) bool {
	if id, ok := strings.CutPrefix(device, browserPush); ok {
		return s.sessions.stored(id)
	}
	return s.devices != nil && s.devices.stored(device)
}

// pushedBrowser keeps the session of a browser registered for push signed
// in while it goes unused (to its life's end), so the pushes don't stop with
// a tab closed for a night; once it is no longer registered, or while the
// gateway pushes nothing, its idle timeout is back. The user turned this on
// in the browser. Set before the pusher is, it sees it by the time the
// registrations are loaded (enableBackground).
func (s *Server) pushedBrowser(device string, registered bool) {
	if id, ok := strings.CutPrefix(device, browserPush); ok {
		// With nothing pushed (no watchers), nothing to stay signed in for.
		s.sessions.keep(id, registered && s.pusher != nil)
	}
}

// lifecycle orders the changes to a user's background work: the secrets
// kept for it must match their registrations, whatever sign-ins, sign-outs
// and registrations go on at once. Striped by user.
func (s *Server) lifecycle(user string) *sync.Mutex {
	hash := fnv.New32a()
	_, _ = hash.Write([]byte(user))
	return &s.lifecycles[hash.Sum32()%uint32(len(s.lifecycles))]
}

// registerPush registers a device of session's user for push, keeping the
// user's secrets for background work first: a device registered with
// nothing to watch with would wait for mail in vain.
// It returns the other users the subscription was taken from who are left
// with none (Pushes.register), whose background work is to end.
func (s *Server) registerPush(ctx context.Context, session *Session, device string, reg pushRegistration) ([]string, error) {
	lock := s.lifecycle(session.User)
	lock.Lock()
	defer lock.Unlock()
	// Signed out while it waited: the sign-out dropped what it had, and
	// nothing must come back.
	select {
	case <-session.Ended():
		return nil, errSignedOut
	default:
	}
	if err := s.checkSignInPassword(ctx, session); err != nil {
		return nil, err
	}
	changed, err := s.keepBackground(ctx, session)
	if err != nil {
		return nil, err
	}
	emptied, err := s.pushes.register(session.User, device, reg)
	if err != nil {
		if !s.needsBackground(session.User) {
			// Kept for this device only, which isn't registered.
			if err := s.background.remove(session.User); err != nil {
				log.Printf("background of %s: %v", shortUser(session.User), err)
			}
		}
		return nil, err
	}
	s.watchers.keep(session.User, true)
	if changed {
		s.pool.Stop(session.User)
		s.watchers.reload(session.User)
	}
	return emptied, nil
}

// checkSignInPassword checks on the mail server the password a session
// signed in with, when it isn't the one kept for background work: a device
// of the old password registering again must not bring it back.
func (s *Server) checkSignInPassword(ctx context.Context, session *Session) error {
	if s.cfg.SignIn == signInLocal || session.Credentials == nil {
		return nil
	}
	given, err := session.Credentials.Secrets(ctx, mailAccount)
	if err != nil {
		return nil
	}
	// The kept one is known good; with none kept (none yet, or dropped
	// for a new password), the session's is checked.
	if kept, err := s.background.secret(session.User, mailAccount); err == nil && bytes.Equal(bytes.TrimSpace(given), kept) {
		return nil
	}
	var secret struct {
		Password string `json:"password"`
	}
	if json.Unmarshal(given, &secret) != nil || secret.Password == "" {
		return errSignedOut
	}
	check, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	if err := s.login(check, session.Email, secret.Password); errors.Is(err, errBadCredentials) {
		go s.passwordRefused(session)
		return errSignedOut
	} else if err != nil {
		return err
	}
	return nil
}

// signInRefused ends the background work of a user whose kept password for
// the mailbox they sign in with the mail server refused: their devices
// signed in with it, and get none of their mail until they sign in again.
func (s *Server) signInRefused(user string, refused json.RawMessage) {
	lock := s.lifecycle(user)
	lock.Lock()
	defer lock.Unlock()
	if kept, err := s.background.secret(user, mailAccount); err != nil || !bytes.Equal(kept, bytes.TrimSpace(refused)) {
		// A sign-in kept a new one since: the refusal was of the old.
		return
	}
	for device := range s.pushes.devices(user) {
		if _, err := s.pushes.unregister(user, device, ""); err != nil {
			log.Printf("push of %s: %v", shortUser(user), err)
		}
	}
	if !s.pushes.has(user) {
		log.Printf("background of %s: the sign-in password was refused; pushes ended", shortUser(user))
		s.endBackground(user)
	}
}

// unregisterPush drops device's registration, if it is still endpoint's (any
// when empty), and ends the user's background work with their last.
func (s *Server) unregisterPush(user, device, endpoint string) error {
	lock := s.lifecycle(user)
	lock.Lock()
	defer lock.Unlock()
	left, err := s.pushes.unregister(user, device, endpoint)
	if err != nil {
		log.Printf("push of %s: %v", shortUser(user), err)
		return err
	}
	if !left {
		s.endBackground(user)
	}
	return nil
}

// keepBackground keeps the secrets of session's user for background work,
// as the session has them, and reports whether that changed them.
//
// A new password for the mailbox the user signs in with is no longer the
// one their other devices signed in with: those may be anyone's who had the
// old one, so their registrations go, and each registers again as its app
// opens, its session checked on the mail server then. Called with the
// user's lifecycle lock held.
func (s *Server) keepBackground(ctx context.Context, session *Session) (bool, error) {
	accounts, err := s.users.accountsOf(session.User)
	if err != nil {
		return false, err
	}
	before, beforeErr := s.background.secret(session.User, mailAccount)
	changed, err := s.background.refresh(ctx, session.User, accounts, session.Credentials)
	if err == nil {
		s.vaultNewerTokens(ctx, session, accounts)
	}
	if err != nil || !changed || beforeErr != nil {
		return changed, err
	}
	after, err := s.background.secret(session.User, mailAccount)
	if err == nil && !bytes.Equal(before, after) {
		keep, _ := s.pushDevice(session)
		for device := range s.pushes.devices(session.User) {
			if device == keep {
				continue
			}
			if _, err := s.pushes.unregister(session.User, device, ""); err != nil {
				log.Printf("push of %s: %v", shortUser(session.User), err)
			}
		}
	}
	return changed, nil
}

// refreshBackground keeps the background secrets of a user with background
// work as session has them, once they signed in again or changed their
// mailboxes, so a password changed since works in the background too; it
// reports whether they changed, for the watch to take them up.
func (s *Server) refreshBackground(session *Session) bool {
	if s.pushes == nil {
		return false
	}
	lock := s.lifecycle(session.User)
	lock.Lock()
	defer lock.Unlock()
	if !s.needsBackground(session.User) {
		return false
	}
	if allowed, err := s.users.backgroundAllowed(session.User, s.cfg.Background); err != nil || !allowed {
		// Turned off with mail of theirs still waiting: nothing is kept for it.
		if err == nil {
			err = s.background.remove(session.User)
		}
		if err != nil {
			log.Printf("background of %s: %v", shortUser(session.User), err)
		}
		return false
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
	defer cancel()
	changed, err := s.keepBackground(ctx, session)
	if err != nil {
		log.Printf("background of %s: %v", shortUser(session.User), err)
		return false
	}
	// Mail to send later may have waited for credentials.
	s.outbox.revive(session.User)
	if !s.pushes.has(session.User) {
		// A new password signed every device out of pushes.
		s.endBackground(session.User)
	}
	if !s.needsBackground(session.User) {
		return false
	}
	return changed
}

// signedIn takes up a new session of sessions, token's, for background
// work: in the background, as its vault key is slow to derive.
func (s *Server) signedIn(sessions *Sessions, token string) {
	if s.pushes == nil {
		return
	}
	session, ok := sessions.get(token)
	if !ok || !s.needsBackground(session.User) {
		return
	}
	go func() {
		if s.refreshBackground(session) {
			// The running worker has the old secrets: the next starts on
			// these.
			s.pool.Stop(session.User)
			s.watchers.reload(session.User)
			return
		}
		s.watchers.signedIn(session.User)
	}()
}

// endBackground ends a user's background work, their last device having
// gone: their mail is watched only while a page is open again, and the
// secrets kept for it are destroyed, once no mail of theirs waits to be sent
// later (tendOutboxOnce). Called with the user's lifecycle lock
// held, and their registrations seen to be none.
func (s *Server) endBackground(user string) {
	s.watchers.keep(user, false)
	if s.background != nil && !s.outbox.has(user) {
		if err := s.background.remove(user); err != nil {
			log.Printf("background of %s: %v", shortUser(user), err)
		}
	}
}

// enableBackground sets up background work and pushes, and takes them up:
// with background work off, it destroys what was kept for it.
func (s *Server) enableBackground(keys *Keys) error {
	s.background = newBackground(s.cfg.Data, keys)
	s.pushes = newPushes(s.cfg.Data, keys)
	s.pushes.changed = s.pushedBrowser
	s.outbox = newOutbox(s.cfg.Data, keys)
	s.feeds = newFeeds(s.cfg.Data, keys)
	if s.cfg.Background && s.cfg.MaxWatchers == 0 {
		// Mail no one watches is never pushed: nothing to offer devices.
		log.Printf("push: off, as MERON_SERVER_MAX_WATCHERS is 0")
	}
	if s.cfg.Background && s.cfg.MaxWatchers > 0 {
		v, err := newVAPID(keys)
		if err != nil {
			return err
		}
		s.pusher = newPusher(v, s.cfg.PushContact, &netGuard{allowPrivate: s.cfg.AllowPrivateHosts})
		s.watchers.background = s.background.credentials
		s.watchers.connected = s.watchConnected
		s.watchers.signInRefused = s.signInRefused
	}
	s.startBackground()
	return nil
}

// startBackground takes up background work as the gateway starts: it
// watches the mail of every user with a device to push to, or destroys what
// was kept for it if the administrator turned it off.
func (s *Server) startBackground() {
	if s.pushes == nil {
		return
	}
	if !s.cfg.Background {
		if err := s.pushes.removeAll(); err != nil {
			log.Printf("push: %v", err)
		}
		if err := s.background.removeAll(); err != nil {
			log.Printf("background: %v", err)
		}
		return
	}
	loaded := true
	if err := s.pushes.load(); err != nil {
		// Some registrations unread: the secrets of their users must stay.
		log.Printf("push: %v; keeping every user's background secrets", err)
		loaded = false
	}
	if err := s.outbox.load(); err != nil {
		log.Printf("outbox: %v; keeping every user's background secrets", err)
		loaded = false
	}
	if err := s.feeds.load(); err != nil {
		log.Printf("feeds: %v; fetched once their users open an app", err)
	}
	for _, user := range s.outbox.users() {
		allowed, err := s.users.backgroundAllowed(user, s.cfg.Background)
		if err == nil && !allowed {
			_ = s.background.remove(user)
			continue
		}
		if err := s.users.reconcile(s.cfg, user); err != nil {
			log.Printf("outbox of %s: %v; not sent until they sign in", shortUser(user), err)
			s.outbox.failed(user, true)
		}
	}
	s.prunePushes()
	unreconciled := map[string]bool{}
	for _, user := range s.pushes.users() {
		if err := s.users.reconcile(s.cfg, user); err != nil {
			// Its record may still name servers the administrator left:
			// not watched until a sign-in puts it right.
			log.Printf("background of %s: %v; not watched until they sign in", shortUser(user), err)
			unreconciled[user] = true
		}
		allowed, err := s.users.backgroundAllowed(user, s.cfg.Background)
		if err == nil && !allowed {
			// Turned off for them since they registered.
			for device := range s.pushes.devices(user) {
				_ = s.unregisterPush(user, device, "")
			}
		}
	}
	// Secrets kept for a user with no device left, nor mail to send (a
	// registration that failed, a crash in between), go.
	if orphans, err := s.background.users(); loaded && err == nil {
		for _, user := range orphans {
			if !s.needsBackground(user) {
				if err := s.background.remove(user); err != nil {
					log.Printf("background of %s: %v", shortUser(user), err)
				}
			}
		}
	}
	for _, user := range s.pushes.users() {
		if s.pusher == nil || unreconciled[user] || !s.background.has(user) {
			// Nothing to watch with: the device registers again as the app
			// next opens.
			continue
		}
		s.watchers.keep(user, true)
	}
}

// prunePushes drops the registrations of devices signed out or expired,
// and the background work of users left with none.
func (s *Server) prunePushes() {
	if s.pushes == nil {
		return
	}
	for _, user := range s.pushes.prune(s.pushSignedIn, time.Now()) {
		lock := s.lifecycle(user)
		lock.Lock()
		if !s.pushes.has(user) {
			s.endBackground(user)
		}
		lock.Unlock()
	}
	s.watchers.retry()
	s.pollUncovered()
}

// pollEvery is how often the mailboxes of a user with devices to push to
// that no connection idles on are synced instead.
const pollEvery = 5 * time.Minute

// pollUncovered syncs, each pollEvery, the mailboxes of users with devices
// to push to that no watch connection covers.
func (s *Server) pollUncovered() {
	if s.pusher == nil {
		return
	}
	now := time.Now()
	s.pollMu.Lock()
	defer s.pollMu.Unlock()
	if s.polled == nil {
		s.polled = map[string]time.Time{}
	}
	seen := map[string]bool{}
	for user, accounts := range s.watchers.uncovered() {
		for _, account := range accounts {
			key := user + "\x00" + account
			seen[key] = true
			if last, ok := s.polled[key]; ok && now.Sub(last) < pollEvery {
				continue
			}
			s.polled[key] = now
			s.syncs.run(key, func() { s.backgroundSync(user, account) })
		}
	}
	for key := range s.polled {
		if !seen[key] {
			delete(s.polled, key)
		}
	}
}

// mailChanged is a watch's news of a change in the INBOX of user's account:
// their pages sync it, and for a user with devices to push to, so does a
// worker, whose mail.newMessages is pushed (workerEvent).
func (s *Server) mailChanged(user, account string) {
	line, _ := json.Marshal(map[string]any{
		"event":  mailChangedEvent,
		"detail": map[string]string{"account_id": account},
	})
	s.events.publish(user, line)
	if s.pushes != nil && s.pushes.has(user) {
		s.syncs.run(user+"\x00"+account, func() { s.backgroundSync(user, account) })
	}
}

// watchConnected syncs the INBOX of a user with devices to push to as a
// watch of it connects: mail that came while none was connected (the
// gateway restarting, a lost connection) is pushed, and a mailbox never
// synced yet gets what the next arrivals are told apart from.
func (s *Server) watchConnected(user, account string) {
	if s.pushes.has(user) {
		s.syncs.run(user+"\x00"+account, func() { s.backgroundSync(user, account) })
	}
}

// backgroundSyncWait bounds how long a background sync is waited for.
const backgroundSyncWait = 2 * time.Minute

// backgroundSync has user's worker sync account's INBOX, with the secrets
// kept for background work, and waits for the sync to end: what arrived
// comes back as mail.newMessages. A sync asked for while another runs is
// dropped by the worker, so the next waits for this one (coalesce).
func (s *Server) backgroundSync(user, account string) {
	for attempt, wait := range backgroundSyncRetries {
		if attempt > 0 {
			time.Sleep(wait)
		}
		if !s.pushes.has(user) || !s.background.has(user) {
			// Queued before the last device went: nothing to sync for.
			return
		}
		if s.backgroundSyncOnce(user, account) {
			return
		}
	}
	log.Printf("background sync of %s: gave up; the next change syncs", shortUser(user))
}

// backgroundSyncRetries are the waits before each try of a background sync:
// a full pool, or a mail server that failed it, can be over soon, and no
// change will be announced again for what it missed.
var backgroundSyncRetries = []time.Duration{0, 30 * time.Second, 2 * time.Minute}

// backgroundSyncOnce is one try of backgroundSync, and reports whether the
// sync ended well.
func (s *Server) backgroundSyncOnce(user, account string) bool {
	key := user + "\x00" + account
	ended := s.syncEnds.wait(key)
	defer s.syncEnds.forget(key, ended)
	ctx, cancel := context.WithTimeout(context.Background(), backgroundSyncWait)
	defer cancel()
	session := &Session{User: user, Credentials: s.background.credentials(user), ended: s.neverEnded}
	params, _ := json.Marshal(map[string]string{"account_id": account, "folder": "inbox"})
	if _, err := s.pool.Call(ctx, session, "mail.sync", params); err != nil {
		log.Printf("background sync of %s: %v", shortUser(user), err)
		return false
	}
	select {
	case ok := <-ended:
		return ok
	case <-ctx.Done():
		return false
	}
}

// inboxSyncEnded reports whether a worker event ends a sync of the INBOX
// (sidecar/spawn.rs, spawn_message_sync): new mail, nothing new, or a
// failure, and gives the account. Other mail.synced events name no count
// (a rule's progress) or the inbox in lower case (a thread's gaps filled,
// a dispatch), and end no sync.
func inboxSyncEnded(event string, detail json.RawMessage) (string, bool) {
	var synced struct {
		Account string          `json:"account"`
		Folder  string          `json:"folder"`
		Synced  json.RawMessage `json:"synced"`
	}
	if json.Unmarshal(detail, &synced) != nil {
		return "", false
	}
	switch event {
	case "mail.newMessages":
		return synced.Account, synced.Folder == "inbox"
	case "mail.synced":
		return synced.Account, synced.Folder == "INBOX" && synced.Synced != nil
	case "mail.syncError":
		return synced.Account, synced.Folder == "INBOX"
	}
	return "", false
}

// workerEvent sees each event a worker sends its user's pages: an INBOX's
// sync ending ends a background sync's wait, new mail is pushed to the user's
// devices, and what moves their reminders has those asked for again.
func (s *Server) workerEvent(user, event string, detail json.RawMessage) {
	if movesReminders(event) {
		s.remindersChanged(user)
	}
	if s.pusher == nil {
		return
	}
	if event == "account.needsReconnect" {
		var refused struct {
			Account string `json:"account"`
		}
		if json.Unmarshal(detail, &refused) == nil && refused.Account != "" {
			// Not polled with a refused password again until a sign-in.
			s.watchers.refuse(user, refused.Account)
		}
		return
	}
	if account, ok := inboxSyncEnded(event, detail); ok {
		s.syncEnds.done(user+"\x00"+account, event != "mail.syncError")
	}
	if event != "mail.newMessages" || !s.pushes.has(user) || mutedArrival(detail) {
		return
	}
	go s.pushEvent(user, event, detail, nil)
}

// mutedArrival reports whether a mail.newMessages detail is of an account
// whose notifications the user muted (the worker resolves it onto the
// event): no device shows it, so it isn't pushed. A browser would have to
// show something for every push it gets, Chrome its own notice if Meron
// shows none.
func mutedArrival(detail json.RawMessage) bool {
	var arrival struct {
		Muted bool `json:"muted"`
	}
	return json.Unmarshal(detail, &arrival) == nil && arrival.Muted
}

// waits hands the end of something, and whether it went well, to whoever
// waits for it, by key.
type waits struct {
	mu sync.Mutex
	m  map[string]map[chan bool]bool
}

func (w *waits) wait(key string) chan bool {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.m == nil {
		w.m = map[string]map[chan bool]bool{}
	}
	if w.m[key] == nil {
		w.m[key] = map[chan bool]bool{}
	}
	ch := make(chan bool, 1)
	w.m[key][ch] = true
	return ch
}

func (w *waits) done(key string, ok bool) {
	w.mu.Lock()
	defer w.mu.Unlock()
	for ch := range w.m[key] {
		ch <- ok
	}
	delete(w.m, key)
}

func (w *waits) forget(key string, ch chan bool) {
	w.mu.Lock()
	defer w.mu.Unlock()
	delete(w.m[key], ch)
	if len(w.m[key]) == 0 {
		delete(w.m, key)
	}
}

// pushEvent pushes an event, a mail.newMessages or a reminder.due, to each of
// user's devices, or those to says. One streaming events heard it there too, or
// may have missed it: it tells the two apart by account and uid, or by key.
func (s *Server) pushEvent(user, event string, detail json.RawMessage, to func(pushRegistration) bool) {
	payload, err := pushPayload(user, event, detail)
	if err != nil {
		log.Printf("push of %s: %v", shortUser(user), err)
		return
	}
	var wg sync.WaitGroup
	for device, reg := range s.pushes.devices(user) {
		if to != nil && !to(reg) {
			continue
		}
		wg.Go(func() { s.pushTo(user, device, reg, payload) })
	}
	wg.Wait()
}

// pushTo sends payload to a device of user's, unless it signed out, or is past
// its life, since the last prune.
func (s *Server) pushTo(user, device string, reg pushRegistration, payload []byte) {
	if !s.pushSignedIn(device) || reg.pushExpired(time.Now()) {
		return
	}
	// Sent again while the service can't take it, as long as the device
	// still wants it there.
	wanted := func() bool { return s.pushStillWanted(user, device, &reg, time.Now()) }
	err := sendWithRetries(func() error {
		ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
		defer cancel()
		return s.pusher.send(ctx, reg, payload)
	}, pushRetryDelays, wanted, time.Sleep)
	if errors.Is(err, errPushGone) {
		log.Printf("push of %s: subscription gone; dropped", shortUser(user))
		_ = s.unregisterPush(user, device, reg.Endpoint)
		return
	}
	if err != nil {
		log.Printf("push of %s: %v", shortUser(user), err)
	}
}

// pushStillWanted reports whether device, signed in and in its life,
// still has its pushes sent to reg's endpoint, updating reg to the keys it
// has now, which a retry encrypts to.
func (s *Server) pushStillWanted(user, device string, reg *pushRegistration, now time.Time) bool {
	current, ok := s.pushes.devices(user)[device]
	if !ok || current.Endpoint != reg.Endpoint || !s.pushSignedIn(device) ||
		current.pushExpired(now) {
		return false
	}
	*reg = current
	return true
}

// pushRetryDelays are the waits before sending a push again that the push
// service couldn't take: about three minutes in all, so mail that arrives
// meanwhile isn't long overtaken by this push.
var pushRetryDelays = []time.Duration{5 * time.Second, 30 * time.Second, 2 * time.Minute}

// sendWithRetries sends, and sends again after each of delays (or the longer
// wait the service asked for) while it fails for now and is still wanted.
func sendWithRetries(send func() error, delays []time.Duration, wanted func() bool, sleep func(time.Duration)) error {
	err := send()
	for _, delay := range delays {
		var later *pushLaterError
		if !errors.As(err, &later) {
			return err
		}
		sleep(max(delay, later.after))
		if !wanted() {
			return nil
		}
		err = send()
	}
	return err
}

// pushMessage is what a device's push carries, decrypted: the event and its
// detail, as the event stream has them, cut to fit.
type pushMessage struct {
	V     int    `json:"v"`
	Event string `json:"event"`
	// User is whose mail it is, for a browser to show only the user signed
	// in there now: a push the service held from before another signed in
	// isn't.
	User   string         `json:"user,omitempty"`
	Detail map[string]any `json:"detail"`
}

// pushPayload is the push message of an event, its detail cut to fit a
// push: previews shortened, then the newest messages kept, then the
// newest's own fields only.
func pushPayload(user, event string, detail json.RawMessage) ([]byte, error) {
	var fields map[string]any
	if err := json.Unmarshal(detail, &fields); err != nil {
		return nil, err
	}
	message := pushMessage{V: 1, Event: event, User: user, Detail: fields}
	fits := func() ([]byte, bool) {
		raw, err := json.Marshal(message)
		return raw, err == nil && len(raw) <= maxPushPlaintext
	}
	if raw, ok := fits(); ok {
		return raw, nil
	}
	messages, _ := fields["messages"].([]any)
	for _, limit := range []int{400, 200, 100} {
		shortenPreviews(fields, messages, limit)
		if raw, ok := fits(); ok {
			return raw, nil
		}
	}
	for len(messages) > 1 {
		messages = messages[:len(messages)-1]
		fields["messages"] = messages
		if raw, ok := fits(); ok {
			return raw, nil
		}
	}
	// The newest's sender and subject, and how many came.
	kept := map[string]any{}
	for _, key := range []string{"account", "accountName", "folder", "folderName", "count", "muted", "quiet", "threadKey", "code"} {
		if value, ok := fields[key]; ok {
			kept[key] = value
		}
	}
	for _, key := range []string{"from", "subject"} {
		if value, ok := fields[key].(string); ok {
			kept[key] = truncateRunes(value, 200)
		}
	}
	// The newest's uid (a feed item's key), for the device to tell it from the same mail heard
	// on its event stream.
	if len(messages) > 0 {
		if newest, ok := messages[0].(map[string]any); ok {
			entry := map[string]any{}
			for _, key := range []string{"uid", "itemKey", "threadKey", "date"} {
				if value, ok := newest[key]; ok {
					entry[key] = value
				}
			}
			kept["messages"] = []any{entry}
		}
	}
	message.Detail = kept
	if raw, ok := fits(); ok {
		return raw, nil
	}
	// Bounded fields only: a thread key carries the subject.
	minimal := map[string]any{}
	for _, key := range []string{"account", "folder", "count", "muted", "quiet"} {
		if value, ok := kept[key]; ok {
			minimal[key] = value
		}
	}
	if entries, ok := kept["messages"].([]any); ok && len(entries) > 0 {
		if entry, ok := entries[0].(map[string]any); ok {
			minimal["messages"] = []any{map[string]any{"uid": entry["uid"]}}
		}
	}
	message.Detail = minimal
	raw, err := json.Marshal(message)
	if err != nil {
		return nil, err
	}
	if len(raw) > maxPushPlaintext {
		return nil, errors.New("push message too long")
	}
	return raw, nil
}

func shortenPreviews(fields map[string]any, messages []any, limit int) {
	if preview, ok := fields["preview"].(string); ok {
		fields["preview"] = truncateRunes(preview, limit)
	}
	for _, message := range messages {
		if m, ok := message.(map[string]any); ok {
			if preview, ok := m["preview"].(string); ok {
				m["preview"] = truncateRunes(preview, limit)
			}
		}
	}
}

func truncateRunes(value string, limit int) string {
	runes := []rune(value)
	if len(runes) <= limit {
		return value
	}
	return string(runes[:limit]) + "…"
}

// coalesce runs one job per key at a time: a key asked for again while its
// job runs runs once more after it, however many times it was asked.
type coalesce struct {
	mu    sync.Mutex
	state map[string]bool // running; true: run again after
}

func (c *coalesce) run(key string, job func()) {
	c.mu.Lock()
	if c.state == nil {
		c.state = map[string]bool{}
	}
	if _, running := c.state[key]; running {
		c.state[key] = true
		c.mu.Unlock()
		return
	}
	c.state[key] = false
	c.mu.Unlock()
	go func() {
		for {
			job()
			c.mu.Lock()
			if !c.state[key] {
				delete(c.state, key)
				c.mu.Unlock()
				return
			}
			c.state[key] = false
			c.mu.Unlock()
		}
	}()
}
