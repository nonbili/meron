package meron

import (
	"sync"
	"time"

	wailsRuntime "meron/internal/desktopruntime"
)

// quitHold keeps the app from quitting while a window still has something to
// send: reactions wait in the window for their Undo to pass, and a quick reply
// is prepared there and its draft removed once it is out.
type quitHold struct {
	mu sync.Mutex
	// Windows with something to send, by session; the main window's is empty.
	held map[string]bool
	// Something failed to send since the quit began.
	failed   bool
	flushing bool
	// Closed once the last window has sent its own.
	released chan struct{}
}

// quitHoldTimeout is how long a quit waits for the mail server.
var quitHoldTimeout = 20 * time.Second

// quitEmit is a var so tests can answer for the windows.
var quitEmit = wailsRuntime.EventsEmit

// quitShowWindow is a var for the same reason.
var quitShowWindow = (*App).showMainWindow

func (a *App) setQuitHold(payload map[string]any) (any, error) {
	if serverMode {
		// Browser tabs come and go; the server does not wait for them.
		return map[string]any{"ok": true}, nil
	}
	window, _ := payload["window"].(string)
	held, _ := payload["held"].(bool)
	failed, _ := payload["failed"].(bool)
	h := &a.quitHold
	h.mu.Lock()
	defer h.mu.Unlock()
	if held {
		if h.held == nil {
			h.held = map[string]bool{}
		}
		h.held[window] = true
	} else {
		delete(h.held, window)
	}
	h.failed = h.failed || failed
	if h.flushing && len(h.held) == 0 && h.released != nil {
		close(h.released)
		h.released = nil
	}
	return map[string]any{"ok": true}, nil
}

// holdForUnsent puts off a quit while a window has mail to send: the windows
// send it now, and the quit follows. When one can't be sent the app stays
// open to say so, unless it has to go (a signal, an update).
func (a *App) holdForUnsent() bool {
	h := &a.quitHold
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.flushing {
		return true
	}
	if len(h.held) == 0 {
		return false
	}
	h.flushing, h.failed = true, false
	released := make(chan struct{})
	h.released = released
	go func() {
		quitEmit(a.runtimeContext(), "app.quitting", nil)
		sent := true
		select {
		case <-released:
		case <-time.After(quitHoldTimeout):
			sent = false
		}
		h.mu.Lock()
		sent = sent && !h.failed
		// Asked again, the app quits without waiting for these.
		h.held, h.released, h.flushing = nil, nil, false
		h.mu.Unlock()
		if sent || a.mustQuit.Load() {
			a.quit()
			return
		}
		a.quitting.Store(false)
		a.closing.Store(false)
		quitShowWindow(a)
	}()
	return true
}
