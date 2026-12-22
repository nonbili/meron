//go:build !server

package meron

import (
	"context"
	"testing"
	"time"
)

// quitHoldApp is an app whose quits are reported on quit, whose window coming
// back is reported on show, and whose windows answer `app.quitting` with settle.
func quitHoldApp(t *testing.T, settle func(app *App)) (app *App, quit, show chan struct{}) {
	t.Helper()
	stubWindowState(t, &fakeWindow{width: 1200, height: 800, normal: true})
	app = &App{ctx: context.Background(), windowStatePath: t.TempDir() + "/window.json"}
	app.ctxSet.Store(true)
	quits, shown := make(chan struct{}, 4), make(chan struct{}, 4)
	oldQuit, oldEmit, oldShow, oldTimeout := appQuit, quitEmit, quitShowWindow, quitHoldTimeout
	t.Cleanup(func() { appQuit, quitEmit, quitShowWindow, quitHoldTimeout = oldQuit, oldEmit, oldShow, oldTimeout })
	quitShowWindow = func(*App) { shown <- struct{}{} }
	quitHoldTimeout = 50 * time.Millisecond
	appQuit = func(context.Context) {
		if app.shouldQuit() {
			quits <- struct{}{}
		}
	}
	quitEmit = func(_ context.Context, name string, _ ...any) {
		if name == "app.quitting" {
			settle(app)
		}
	}
	return app, quits, shown
}

func hold(app *App, window string, held, failed bool) {
	_, _ = app.setQuitHold(map[string]any{"window": window, "held": held, "failed": failed})
}

func happened(ch chan struct{}) bool {
	select {
	case <-ch:
		return true
	case <-time.After(300 * time.Millisecond):
		return false
	}
}

func TestQuitWaitsForReactionsOfEveryWindow(t *testing.T) {
	app, done, _ := quitHoldApp(t, func(app *App) {
		hold(app, "", false, false)
		hold(app, "thread-1", false, false)
	})
	hold(app, "", true, false)
	hold(app, "thread-1", true, false)
	if app.shouldQuit() {
		t.Fatal("quit with reactions unsent")
	}
	if !happened(done) {
		t.Fatal("did not quit once they were sent")
	}
}

func TestQuitStaysOpenWhenAReactionFails(t *testing.T) {
	app, done, shown := quitHoldApp(t, func(app *App) { hold(app, "", false, true) })
	hold(app, "", true, false)
	app.quit()
	// The window comes back to say why.
	if !happened(shown) {
		t.Fatal("the window was not shown")
	}
	if happened(done) {
		t.Fatal("quit though a reaction failed")
	}
	if app.quitting.Load() || app.closing.Load() {
		t.Fatal("still quitting")
	}
	app.quit()
	if !happened(done) {
		t.Fatal("asked again, it should quit")
	}
}

func TestQuitThatMustHappenGivesUpOnReactions(t *testing.T) {
	app, done, _ := quitHoldApp(t, func(*App) {})
	hold(app, "", true, false)
	app.mustQuit.Store(true)
	app.quit()
	if !happened(done) {
		t.Fatal("never quit")
	}
}
