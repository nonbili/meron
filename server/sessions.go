package main

import (
	"crypto/rand"
	"encoding/base64"
	"errors"
	"hash/fnv"
	"io/fs"
	"log"
	mrand "math/rand/v2"
	"path/filepath"
	"sync"
	"time"
)

// touchEvery is how often a session in use records so on disk: the idle
// timeout after a restart may run this much early.
const touchEvery = time.Minute

const (
	// maxSessionLife ends a session this long after sign-in however much it
	// is used: a cookie copied, or a device lost, isn't a way in for good.
	maxSessionLife = 30 * 24 * time.Hour
	// maxUserSessions bounds one user's live sessions: signing in once more
	// signs the least recently used out.
	maxUserSessions = 50
)

// Session is one signed-in browser, or one device an app signed in on.
// Its credentials start the user's workers: the password the user signed in
// with, kept in memory and, sealed under the session's token, on disk
// (sessionStore).
type Session struct {
	// id is the session's token: the cookie's value, or a device's bearer
	// token.
	id   string
	User string
	// Email is the address, or the user name, the user signed in with.
	Email string
	// Device names the device an app signed in on; empty for a browser.
	Device string
	// Accounts are the user's mail accounts when the session started. Their
	// record has the current ones (Pool.accounts, Watchers.accounts), which
	// they change from any session.
	Accounts    []MailAccount
	Credentials Credentials
	lastSeen    time.Time
	// created is when the user signed in, for maxSessionLife.
	created time.Time
	// touched is when the use of the session was last recorded on disk.
	touched time.Time
	// checked is when the password was last tried on the mail server, and
	// checking whether that is under way (Server.recheck).
	checkMu  sync.Mutex
	checked  time.Time
	checking bool
	// ended closes once the session is signed out or expires.
	ended chan struct{}
}

// Ended is closed once the session is signed out or expires.
func (s *Session) Ended() <-chan struct{} { return s.ended }

type Sessions struct {
	mu sync.Mutex
	// restoring orders bringing a session back from disk with signing it
	// out, so a sign-out can't land between a restore's read and its taking
	// the session live. Striped by token: a restore holds up only the few
	// tokens that share its stripe, and requests on live sessions never wait.
	restoring [64]sync.Mutex
	byID      map[string]*Session
	// ending holds the tokens of sessions ended in memory whose files are
	// still being removed: a restore of one, under way at the same time,
	// must not bring it back.
	ending map[string]bool
	// idle signs a session out after this long without a request, and
	// maxLife this long after sign-in (maxSessionLife when 0).
	idle    time.Duration
	maxLife time.Duration
	now     func() time.Time
	// store keeps sessions across restarts; nil keeps them in memory only.
	store *sessionStore
	// lookup finds the user a stored session's address signs in as, for
	// their current accounts, failing with errNoUser unless it is user.
	lookup func(email, user string) (*User, error)
	// credentials makes a session's credentials from the password its user
	// signed in with; sessionPassword's when nil.
	credentials func(user, password string) Credentials
	// kept are the sessions, by file name (fileID), that going unused
	// doesn't sign out, only their life's end: browsers registered for push
	// (Server.pushedBrowser). Its own lock, taken under mu.
	keptMu sync.Mutex
	kept   map[string]bool
}

// keep exempts the session named id (fileID) from the idle timeout, or
// gives it back.
func (s *Sessions) keep(id string, on bool) {
	s.keptMu.Lock()
	defer s.keptMu.Unlock()
	if !on {
		delete(s.kept, id)
		return
	}
	if s.kept == nil {
		s.kept = map[string]bool{}
	}
	s.kept[id] = true
}

// isKept reports whether the session named id (fileID) is exempt from the
// idle timeout.
func (s *Sessions) isKept(id string) bool {
	s.keptMu.Lock()
	defer s.keptMu.Unlock()
	return s.kept[id]
}

// idleOut reports whether the session token, last used at lastSeen, has
// gone unused too long.
func (s *Sessions) idleOut(token string, lastSeen, now time.Time) bool {
	return now.Sub(lastSeen) > s.idle && !s.isKept(s.fileID(token))
}

func newSessions(idle time.Duration, store *sessionStore, lookup func(email, user string) (*User, error)) *Sessions {
	return &Sessions{byID: map[string]*Session{}, ending: map[string]bool{}, idle: idle, now: time.Now, store: store, lookup: lookup}
}

// credentialsFor is the credentials of a session of user's, signed in with
// password.
func (s *Sessions) credentialsFor(user, password string) Credentials {
	if s.credentials == nil {
		return sessionPassword(password)
	}
	return s.credentials(user, password)
}

// life is how long a session lasts after sign-in, however much it is used.
func (s *Sessions) life() time.Duration {
	if s.maxLife != 0 {
		return s.maxLife
	}
	return maxSessionLife
}

// create signs a user in with the password they gave, on device if an app
// signs in, and returns the token for their cookie or device.
// createFor signs user in, as email (their sign-in name) on device (empty
// for a browser) with password, and returns the session's token.
func (s *Sessions) createFor(user *User, email, device, password string) string {
	generation := 0
	if user.Login != nil {
		generation = user.Login.Generation
	}
	return s.start(user.ID, email, device, user.Accounts, password, generation)
}

// create is createFor for a user known by id, signed in with the password
// of their first generation.
func (s *Sessions) create(user, email, device string, accounts []MailAccount, password string) string {
	return s.start(user, email, device, accounts, password, 0)
}

func (s *Sessions) start(user, email, device string, accounts []MailAccount, password string, generation int) string {
	token := make([]byte, 32)
	if _, err := rand.Read(token); err != nil {
		panic(err)
	}
	id := base64.RawURLEncoding.EncodeToString(token)
	now := s.now()
	session := &Session{id: id, User: user, Email: email, Device: device, Accounts: accounts, Credentials: s.credentialsFor(user, password), lastSeen: now, created: now, touched: now, checked: now, ended: make(chan struct{})}
	if s.store != nil {
		// Signed in all the same: only a restart would sign them out.
		if err := s.store.save(id, storedSession{User: user, Email: email, Device: device, Password: password, Created: now.Unix(), Generation: generation}); err != nil {
			log.Printf("sessions: save: %v", err)
		} else if err := s.store.touch(id, now); err != nil {
			log.Printf("sessions: touch: %v", err)
		}
	}
	s.mu.Lock()
	s.byID[id] = session
	evicted := s.overLimit(user, id)
	s.mu.Unlock()
	for _, old := range evicted {
		s.forgetEnded(old)
	}
	return id
}

// overLimit signs the user's least recently used sessions out while they
// have more than maxUserSessions, never keep (the one being signed in or
// brought back), and returns their ids to forget on disk. Called with the
// lock held.
func (s *Sessions) overLimit(user, keep string) []string {
	var mine []*Session
	for id, session := range s.byID {
		if session.User == user && id != keep {
			mine = append(mine, session)
		}
	}
	var evicted []string
	for len(mine) >= maxUserSessions {
		oldest := 0
		for i, session := range mine {
			if session.lastSeen.Before(mine[oldest].lastSeen) {
				oldest = i
			}
		}
		s.end(mine[oldest].id, mine[oldest])
		evicted = append(evicted, mine[oldest].id)
		mine = append(mine[:oldest], mine[oldest+1:]...)
	}
	return evicted
}

// expired reports whether session has gone unused too long, or lived too
// long.
func (s *Sessions) expired(session *Session, now time.Time) bool {
	return s.idleOut(session.id, session.lastSeen, now) || now.Sub(session.created) > s.life()
}

// endSession signs session out, if it is still live: its password was
// refused by the mail server.
func (s *Sessions) endSession(session *Session) {
	s.mu.Lock()
	ended := s.end(session.id, session)
	s.mu.Unlock()
	if ended {
		s.forgetEnded(session.id)
	}
}

// forgetEnded removes the file of a session end took out of memory, under
// its token's restoring lock: a restore under way finishes first, sees the
// session ending and doesn't bring it back.
func (s *Sessions) forgetEnded(id string) {
	stripe := s.stripe(id)
	stripe.Lock()
	defer stripe.Unlock()
	s.forget(id)
	s.settle(id)
}

// settle drops id from ending once its file is gone.
func (s *Sessions) settle(id string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.ending, id)
}

// get returns the live session for id, keeping it alive. One stored before
// a restart is brought back. Disk work happens outside the lock, so a slow
// disk or a spray of made-up tokens holds up no one else's requests.
func (s *Sessions) get(id string) (*Session, bool) {
	for {
		s.mu.Lock()
		session, ok := s.byID[id]
		if ok {
			return s.use(id, session)
		}
		s.mu.Unlock()
		// Live once restored, unless signed out since: look again.
		if !s.restoreLive(id) {
			return nil, false
		}
	}
}

// use keeps the live session alive, or ends it if idle too long. Called with
// the lock held; returns with it released.
func (s *Sessions) use(id string, session *Session) (*Session, bool) {
	now := s.now()
	if s.expired(session, now) {
		ended := s.end(id, session)
		s.mu.Unlock()
		if ended {
			s.forgetEnded(id)
		}
		return nil, false
	}
	session.lastSeen = now
	touch := s.store != nil && now.Sub(session.touched) >= touchEvery
	if touch {
		session.touched = now
	}
	s.mu.Unlock()
	if touch {
		// Gone if signed out meanwhile: nothing left to record.
		if err := s.store.touch(id, now); err != nil && !errors.Is(err, fs.ErrNotExist) {
			log.Printf("sessions: touch: %v", err)
		}
	}
	return session, true
}

// stripe is the restoring lock for the token id.
func (s *Sessions) stripe(id string) *sync.Mutex {
	hash := fnv.New32a()
	_, _ = hash.Write([]byte(id))
	return &s.restoring[hash.Sum32()%uint32(len(s.restoring))]
}

// restoreLive brings the session id back from disk and makes it live, unless
// another request already has, and reports whether it is live.
func (s *Sessions) restoreLive(id string) bool {
	if s.store == nil || s.lookup == nil || !validToken(id) {
		return false
	}
	live, evicted := s.restoreUnder(id)
	// Each evicted session's file goes under its own stripe, taken with no
	// other held: two restores evicting each other's never wait in a circle.
	for _, old := range evicted {
		s.forgetEnded(old)
	}
	return live
}

// restoreUnder is restoreLive's work under id's restoring stripe: it reports
// whether the session is live, and the user's sessions it signed out to stay
// within maxUserSessions, whose files are yet to be removed.
func (s *Sessions) restoreUnder(id string) (live bool, evicted []string) {
	stripe := s.stripe(id)
	stripe.Lock()
	defer stripe.Unlock()
	s.mu.Lock()
	_, ok := s.byID[id]
	s.mu.Unlock()
	if ok {
		return true, nil
	}
	session, ok := s.restore(id)
	if !ok {
		return false, nil
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.ending[id] {
		// Ended while it was read: its file is on its way out.
		return false, nil
	}
	s.byID[id] = session
	return true, s.overLimit(session.User, id)
}

// restore reads the session id from disk, if it was stored and still works.
func (s *Sessions) restore(id string) (*Session, bool) {
	stored, lastSeen, err := s.store.load(id)
	if err != nil {
		// Missing, or sealed under another token: no session either way.
		return nil, false
	}
	created := time.Unix(stored.Created, 0)
	if stored.Created == 0 {
		// Stored before sessions had an age: it starts counting now, and
		// keeps that count across restarts, its last use as it was.
		created = s.now()
		stored.Created = created.Unix()
		if err := s.store.save(id, *stored); err == nil {
			_ = s.store.touch(id, lastSeen)
		}
	}
	if s.idleOut(id, lastSeen, s.now()) || s.now().Sub(created) > s.life() {
		s.forget(id)
		return nil, false
	}
	user, err := s.lookup(stored.Email, stored.User)
	if errors.Is(err, errNoUser) {
		// The sign-in was removed, or leads to another user now: only
		// signing in again brings it back.
		s.forget(id)
		return nil, false
	}
	if err != nil {
		log.Printf("sessions: restore: %v", err)
		return nil, false
	}
	if user.Login != nil && stored.Generation != user.Login.Generation {
		// Signed in with a password since changed (meron-server passwd).
		s.forget(id)
		return nil, false
	}
	return &Session{
		id:          id,
		User:        user.ID,
		Email:       stored.Email,
		Device:      stored.Device,
		Accounts:    user.Accounts,
		Credentials: s.credentialsFor(user.ID, stored.Password),
		lastSeen:    lastSeen,
		created:     created,
		touched:     lastSeen,
		// Not checked since the restart: due at some time over the next
		// day, so a restart doesn't sign everyone in to the mail server at
		// once.
		checked: s.now().Add(-time.Duration(mrand.Int64N(int64(recheckEvery)))),
		ended:   make(chan struct{}),
	}, true
}

// remove signs the session id out, in memory and on disk, and returns the
// user it was, if any, so their worker can be stopped.
func (s *Sessions) remove(id string) (user string) {
	stripe := s.stripe(id)
	stripe.Lock()
	defer stripe.Unlock()
	s.mu.Lock()
	if session, ok := s.byID[id]; ok {
		user = session.User
		s.end(id, session)
	}
	s.mu.Unlock()
	if !validToken(id) {
		return user
	}
	if user == "" && s.store != nil {
		// Not brought back since a restart, but another of the user's
		// sessions may have started a worker.
		if stored, _, err := s.store.load(id); err == nil {
			user = stored.User
		}
	}
	s.forget(id)
	s.settle(id)
	return user
}

// end signs the session out of memory, under the lock, and reports whether
// it was still live; the caller forgets it on disk once unlocked.
func (s *Sessions) end(id string, session *Session) bool {
	if s.byID[id] != session {
		return false
	}
	delete(s.byID, id)
	s.ending[id] = true
	close(session.ended)
	return true
}

// forget removes the stored session id.
func (s *Sessions) forget(id string) {
	if s.store == nil {
		return
	}
	if err := s.store.delete(id); err != nil {
		log.Printf("sessions: delete: %v", err)
	}
}

// sweep drops sessions idle too long, in memory and on disk.
func (s *Sessions) sweep() {
	s.mu.Lock()
	now := s.now()
	var ended []string
	live := map[string]bool{}
	for id, session := range s.byID {
		if s.expired(session, now) {
			s.end(id, session)
			ended = append(ended, id)
			continue
		}
		if s.store != nil {
			live[filepath.Base(s.store.path(id))] = true
		}
	}
	s.mu.Unlock()
	for _, id := range ended {
		s.forgetEnded(id)
	}
	s.keptMu.Lock()
	for id := range s.kept {
		live[id] = true
	}
	s.keptMu.Unlock()
	if s.store != nil {
		if err := s.store.sweep(now.Add(-s.idle), live); err != nil {
			log.Printf("sessions: sweep: %v", err)
		}
	}
}

// active reports whether user has a session in memory.
func (s *Sessions) active(user string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, session := range s.byID {
		if session.User == user {
			return true
		}
	}
	return false
}
