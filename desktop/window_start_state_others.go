//go:build !linux || bindings || server

package meron

import (
	"context"

	options "meron/internal/desktopruntime"
	wailsRuntime "meron/internal/desktopruntime"
)

const startWindowHidden = true

func prepareBackgroundWindow() {}

func revealStartupWindow(ctx context.Context) {
	wailsRuntime.WindowShow(ctx)
}

// WindowShow completes the reveal immediately on these platforms. Keeping
// force separate prevents the fallback from reopening a window hidden later.
func forceRevealStartupWindow(ctx context.Context) {}

// startWindowState maximises the window as it opens when the last session
// ended maximised. Windows and macOS keep a sane restore geometry when a window
// starts maximised, so nothing else is needed there.
func startWindowState(maximised bool) options.WindowStartState {
	if maximised {
		return options.Maximised
	}
	return options.Normal
}

func maximiseOnDomReady(ctx context.Context, maximised bool) {}

func maximiseOnNextShow(ctx context.Context, maximised bool) {}
