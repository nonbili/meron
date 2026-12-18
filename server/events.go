package main

import "sync"

// Hub hands each user's worker events to that user's open event streams.
type Hub struct {
	mu   sync.Mutex
	subs map[string]map[chan []byte]struct{}
	// closed ends every stream, once the gateway shuts down.
	closed chan struct{}
	once   sync.Once
}

func newHub() *Hub {
	return &Hub{subs: map[string]map[chan []byte]struct{}{}, closed: make(chan struct{})}
}

func (h *Hub) closeAll() { h.once.Do(func() { close(h.closed) }) }

// maxUserStreams bounds one user's open event streams: pages, tabs and
// devices together.
const maxUserStreams = 16

// subscribe opens a stream of the user's events, or reports there are too
// many open already.
func (h *Hub) subscribe(user string) (chan []byte, bool) {
	ch := make(chan []byte, 64)
	h.mu.Lock()
	defer h.mu.Unlock()
	if len(h.subs[user]) >= maxUserStreams {
		return nil, false
	}
	if h.subs[user] == nil {
		h.subs[user] = map[chan []byte]struct{}{}
	}
	h.subs[user][ch] = struct{}{}
	return ch, true
}

func (h *Hub) unsubscribe(user string, ch chan []byte) {
	h.mu.Lock()
	defer h.mu.Unlock()
	delete(h.subs[user], ch)
	if len(h.subs[user]) == 0 {
		delete(h.subs, user)
	}
}

// publish sends line to the user's streams. A stream too slow to keep up
// misses it rather than hold up the worker; the page refetches what it shows
// when it reconnects.
func (h *Hub) publish(user string, line []byte) {
	h.mu.Lock()
	defer h.mu.Unlock()
	for ch := range h.subs[user] {
		select {
		case ch <- append([]byte(nil), line...):
		default:
		}
	}
}
