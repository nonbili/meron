//go:build server

package meron

import "sync"

// The web version never starts the tray (see App.startup), and on macOS
// systray needs cgo, which the server build goes without. These stand in for
// tray_systray.go so the shared tray code still builds.

// trayMenuItem stands in for systray.MenuItem in setNativeLabels.
type trayMenuItem struct{}

func (*trayMenuItem) SetTitle(string)   {}
func (*trayMenuItem) SetTooltip(string) {}

func applyPlatformTrayIcon(bool, bool) error { return nil }

var (
	trayMenuMu      sync.Mutex
	trayShowItem    *trayMenuItem
	trayComposeItem *trayMenuItem
	trayHideItem    *trayMenuItem
	trayQuitItem    *trayMenuItem
)

func (a *App) startTrayPhysical() {}
