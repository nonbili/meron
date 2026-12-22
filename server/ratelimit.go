package main

import (
	"sync"
	"time"
)

// limiterKeys bounds how many keys a limiter tracks, so a spray of made-up
// addresses can't grow it without end.
const limiterKeys = 100000

// limiter allows max attempts per key in each window: sign-ins per address
// and per client, so the gateway can't be used to guess passwords at the mail
// server's expense.
type limiter struct {
	mu     sync.Mutex
	max    int
	window time.Duration
	keys   int
	counts map[string]*window
	swept  time.Time
	now    func() time.Time
}

type window struct {
	start time.Time
	count int
}

func newLimiter(max int, per time.Duration) *limiter {
	return &limiter{max: max, window: per, keys: limiterKeys, counts: map[string]*window{}, now: time.Now}
}

// allow counts an attempt for key and reports whether it is within the
// limit. One refused isn't counted.
func (l *limiter) allow(key string) bool {
	_, ok := l.take(key)
	return ok
}

// take is allow, also returning undo, which gives the attempt back (one
// that turned out not to count) unless its window has ended since.
func (l *limiter) take(key string) (undo func(), ok bool) {
	undo, _, ok = l.takeCounted(key)
	return undo, ok
}

// takeCounted is take, also returning how many attempts key had made in its
// window before this one.
func (l *limiter) takeCounted(key string) (undo func(), before int, ok bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := l.now()
	w, ok := l.counts[key]
	if ok && now.Sub(w.start) >= l.window {
		delete(l.counts, key)
		ok = false
	}
	if !ok {
		if len(l.counts) >= l.keys {
			l.sweep(now)
		}
		// Still full of live windows: a spray of new keys must neither keep
		// everyone else out nor reset a key being tried, so the least tried of
		// a few makes room.
		if len(l.counts) >= l.keys {
			l.forgetLeastTried()
		}
		w = &window{start: now}
		l.counts[key] = w
	}
	if w.count >= l.max {
		return func() {}, w.count, false
	}
	before = w.count
	w.count++
	return func() {
		l.mu.Lock()
		defer l.mu.Unlock()
		if l.counts[key] == w && w.count > 0 {
			w.count--
		}
	}, before, true
}

// forgetSample is how many keys forgetLeastTried picks from.
const forgetSample = 32

// forgetLeastTried drops, of a few keys picked at random (as ranging over a
// map does), the one with the fewest attempts: one a spray made, tried once,
// long before one tried up to its limit. That one goes only if all of the few
// were tried as much, which takes about as many keys at their limit as the
// table holds.
func (l *limiter) forgetLeastTried() {
	least, seen := "", 0
	for key, w := range l.counts {
		if seen == 0 || w.count < l.counts[least].count {
			least = key
		}
		if seen++; seen == forgetSample {
			break
		}
	}
	delete(l.counts, least)
}

// sweep drops windows that have ended. A sweep walks every key, so while the
// limiter stays full it runs at most once per sixteenth of a window.
func (l *limiter) sweep(now time.Time) {
	if !l.swept.IsZero() && now.Sub(l.swept) < l.window/16 {
		return
	}
	l.swept = now
	for key, w := range l.counts {
		if now.Sub(w.start) >= l.window {
			delete(l.counts, key)
		}
	}
}
