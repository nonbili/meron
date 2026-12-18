package main

import (
	"crypto/rand"
	"encoding/base64"
	"errors"
	"hash/fnv"
	"io/fs"
	"log"
	"path/filepath"
	"sync"
	"time"
)

// touchEvery is how often a session in use records so on disk: the idle
// timeout after a restart may run this much early.
const touchEvery = time.Minute

// Session is one signed-in browser. Its credentials start the user's
// workers: the password a web user signed in with, kept in memory and, sealed
// under the session's token, on disk (sessionStore).
type Session struct {
	User string
	// Email is the address the user signed in with.
	Email       string
	Accounts    []MailAccount
	Credentials Credentials
	lastSeen    time.Time
	// touched is when the use of the session was last recorded on disk.
	touched time.Time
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
	// idle signs a session out after this long without a request.
	idle time.Duration
	now  func() time.Time
	// store keeps sessions across restarts; nil keeps them in memory only.
	store *sessionStore
	// lookup finds the user a stored session's address signs in as, for
	// their current accounts, failing with errNoUser unless it is user.
	lookup func(email, user string) (*User, error)
}

func newSessions(idle time.Duration, store *sessionStore, lookup func(email, user string) (*User, error)) *Sessions {
	return &Sessions{byID: map[string]*Session{}, idle: idle, now: time.Now, store: store, lookup: lookup}
}

// create signs a user in with the password they gave, and returns the token
// for their cookie.
func (s *Sessions) create(user, email string, accounts []MailAccount, password string) string {
	token := make([]byte, 32)
	if _, err := rand.Read(token); err != nil {
		panic(err)
	}
	id := base64.RawURLEncoding.EncodeToString(token)
	now := s.now()
	session := &Session{User: user, Email: email, Accounts: accounts, Credentials: sessionPassword(password), lastSeen: now, touched: now, ended: make(chan struct{})}
	if s.store != nil {
		// Signed in all the same: only a restart would sign them out.
		if err := s.store.save(id, storedSession{User: user, Email: email, Password: password}); err != nil {
			log.Printf("sessions: save: %v", err)
		} else if err := s.store.touch(id, now); err != nil {
			log.Printf("sessions: touch: %v", err)
		}
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	s.byID[id] = session
	return id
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
	if now.Sub(session.lastSeen) > s.idle {
		ended := s.end(id, session)
		s.mu.Unlock()
		if ended {
			s.forget(id)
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
	stripe := s.stripe(id)
	stripe.Lock()
	defer stripe.Unlock()
	s.mu.Lock()
	_, ok := s.byID[id]
	s.mu.Unlock()
	if ok {
		return true
	}
	session, ok := s.restore(id)
	if !ok {
		return false
	}
	s.mu.Lock()
	s.byID[id] = session
	s.mu.Unlock()
	return true
}

// restore reads the session id from disk, if it was stored and still works.
func (s *Sessions) restore(id string) (*Session, bool) {
	stored, lastSeen, err := s.store.load(id)
	if err != nil {
		// Missing, or sealed under another token: no session either way.
		return nil, false
	}
	if s.now().Sub(lastSeen) > s.idle {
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
	return &Session{
		User:        user.ID,
		Email:       stored.Email,
		Accounts:    user.Accounts,
		Credentials: sessionPassword(stored.Password),
		lastSeen:    lastSeen,
		touched:     lastSeen,
		ended:       make(chan struct{}),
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
	return user
}

// end signs the session out of memory, under the lock, and reports whether
// it was still live; the caller forgets it on disk once unlocked.
func (s *Sessions) end(id string, session *Session) bool {
	if s.byID[id] != session {
		return false
	}
	delete(s.byID, id)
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
		if now.Sub(session.lastSeen) > s.idle {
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
		s.forget(id)
	}
	if s.store != nil {
		if err := s.store.sweep(now.Add(-s.idle), live); err != nil {
			log.Printf("sessions: sweep: %v", err)
		}
	}
}
