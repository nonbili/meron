package main

import (
	"crypto/rand"
	"encoding/base64"
	"sync"
	"time"
)

// Session is one signed-in browser. The password is kept here, in memory
// only, to start the user's workers; a restart of the gateway signs everyone
// out.
type Session struct {
	User     string
	Email    string
	Password string
	lastSeen time.Time
	// ended closes once the session is signed out or expires.
	ended chan struct{}
}

// Ended is closed once the session is signed out or expires.
func (s *Session) Ended() <-chan struct{} { return s.ended }

type Sessions struct {
	mu   sync.Mutex
	byID map[string]*Session
	// idle signs a session out after this long without a request.
	idle time.Duration
	now  func() time.Time
}

func newSessions(idle time.Duration) *Sessions {
	return &Sessions{byID: map[string]*Session{}, idle: idle, now: time.Now}
}

func (s *Sessions) create(user, email, password string) string {
	token := make([]byte, 32)
	if _, err := rand.Read(token); err != nil {
		panic(err)
	}
	id := base64.RawURLEncoding.EncodeToString(token)
	s.mu.Lock()
	defer s.mu.Unlock()
	s.byID[id] = &Session{User: user, Email: email, Password: password, lastSeen: s.now(), ended: make(chan struct{})}
	return id
}

// get returns the live session for id, keeping it alive.
func (s *Sessions) get(id string) (*Session, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	session, ok := s.byID[id]
	if !ok {
		return nil, false
	}
	if s.now().Sub(session.lastSeen) > s.idle {
		s.end(id, session)
		return nil, false
	}
	session.lastSeen = s.now()
	return session, true
}

func (s *Sessions) remove(id string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if session, ok := s.byID[id]; ok {
		s.end(id, session)
	}
}

func (s *Sessions) end(id string, session *Session) {
	delete(s.byID, id)
	close(session.ended)
}

// sweep drops sessions idle too long.
func (s *Sessions) sweep() {
	s.mu.Lock()
	defer s.mu.Unlock()
	for id, session := range s.byID {
		if s.now().Sub(session.lastSeen) > s.idle {
			s.end(id, session)
		}
	}
}
