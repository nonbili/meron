package meron

import (
	"sync"
	"sync/atomic"
	"time"

	wailsRuntime "meron/internal/desktopruntime"
)

// coreRestart starts the core again when it dies by itself. Without it every
// view answers as if there were no mail until the app is started again.
type coreRestart struct {
	// down from the exit until the core is ready again; the window says so
	// instead of showing an empty inbox.
	down atomic.Bool

	mu      sync.Mutex
	tries   int
	started time.Time
	timer   *time.Timer
	stopped bool
}

// coreRestartDelays are the waits before each try in a row; the last repeats.
var coreRestartDelays = []time.Duration{
	time.Second, 2 * time.Second, 5 * time.Second, 15 * time.Second, 30 * time.Second, time.Minute,
}

// coreStableAfter is how long a core has to run for its next exit to count as
// the first.
const coreStableAfter = 2 * time.Minute

// Package vars so tests can restart without a core or a window.
var (
	coreRestartEmit  = wailsRuntime.EventsEmit
	coreRestartStart = func(a *App) error { return a.sidecar.Start(a.ctx) }
)

func (r *coreRestart) exited(a *App) func() {
	return func() {
		a.logf("core exited unexpectedly")
		if !r.down.Swap(true) && a.ctx != nil {
			coreRestartEmit(a.ctx, "core.down")
		}
		r.schedule(a)
	}
}

func (r *coreRestart) schedule(a *App) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.stopped {
		return
	}
	if !r.started.IsZero() && time.Since(r.started) >= coreStableAfter {
		r.tries = 0
	}
	delay := coreRestartDelays[min(r.tries, len(coreRestartDelays)-1)]
	r.tries++
	a.logf("core restart in %s (try %d)", delay, r.tries)
	r.timer = time.AfterFunc(delay, func() { r.start(a) })
}

func (r *coreRestart) start(a *App) {
	r.mu.Lock()
	if r.stopped {
		r.mu.Unlock()
		return
	}
	r.started = time.Now()
	// Held through the start, so that stop can't return in between and leave
	// the new core running after the app.
	err := coreRestartStart(a)
	r.mu.Unlock()
	if err != nil {
		a.logf("core failed to restart: %v", err)
		r.schedule(a)
	}
}

// recovered is told each time a core is ready.
func (r *coreRestart) recovered(a *App) {
	if !r.down.Swap(false) || a.ctx == nil {
		return
	}
	a.logf("core restarted")
	coreRestartEmit(a.ctx, "core.recovered")
}

// gaveUp is told when the core runs but can't open the mail: it answers every
// call with why, so the window has to ask rather than wait for it to come back.
func (r *coreRestart) gaveUp(a *App) {
	if !r.down.Swap(false) || a.ctx == nil {
		return
	}
	a.logf("core restarted, but can't open the mail")
	coreRestartEmit(a.ctx, "core.recovered")
}

func (r *coreRestart) stop() {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.stopped = true
	if r.timer != nil {
		r.timer.Stop()
	}
}
