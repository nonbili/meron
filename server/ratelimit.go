package main

import (
	"sync"
	"time"
)

// limiter allows max attempts per key in each window: sign-ins per address
// and per client, so the gateway can't be used to guess passwords at the mail
// server's expense.
type limiter struct {
	mu     sync.Mutex
	max    int
	window time.Duration
	counts map[string]*window
	now    func() time.Time
}

type window struct {
	start time.Time
	count int
}

func newLimiter(max int, per time.Duration) *limiter {
	return &limiter{max: max, window: per, counts: map[string]*window{}, now: time.Now}
}

func (l *limiter) allow(key string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := l.now()
	w, ok := l.counts[key]
	if !ok || now.Sub(w.start) >= l.window {
		if len(l.counts) > 100000 {
			l.counts = map[string]*window{}
		}
		w = &window{start: now}
		l.counts[key] = w
	}
	w.count++
	return w.count <= l.max
}
