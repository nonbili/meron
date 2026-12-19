//go:build !darwin || !server

package meron

import (
	"runtime"
	"sync"

	"fyne.io/systray"
)

// The status item itself. The web version on macOS leaves systray out (see
// tray_systray_server_darwin.go): there it needs cgo, and a server has no menu
// bar to put an icon in.

// Routed through package vars so tests can see which icon was set.
var (
	traySetIcon  = systray.SetIcon
	trayOnTapped = systray.SetOnTapped
)

var (
	trayMenuMu      sync.Mutex
	trayShowItem    *systray.MenuItem
	trayComposeItem *systray.MenuItem
	trayHideItem    *systray.MenuItem
	trayQuitItem    *systray.MenuItem
)

func (a *App) startTrayPhysical() {
	if a.trayStop != nil {
		return
	}

	// Establish click semantics before the Linux ItemIsMenu snapshot.
	trayOnTapped(a.showMainWindow)
	if runtime.GOOS == "linux" {
		// The tray item is published while trayReady already runs, from what
		// was set before: a title or icon name set in between is lost. So set
		// them up front; trayReady sets them again for the other platforms.
		a.applyTrayIcon()
		a.waitForTrayIcon()
		systray.SetTitle(appTitle())
		systray.SetTooltip(appTitle())
	}
	start, stop := trayLoop(a.trayReady, func() {
		a.logf("tray stopped")
	})
	a.trayStop = stop
	start()
}

func (a *App) trayReady() {
	// Linux already has the pre-publication icon; other native backends need
	// their first write after creating the status item/window.
	a.requestTrayIcon(runtime.GOOS != "linux")
	if runtime.GOOS != "darwin" {
		// On macOS the title renders as text beside the menu bar icon.
		systray.SetTitle(appTitle())
	}
	systray.SetTooltip(appTitle())

	// Held across the reads and the AddMenuItem calls: the frontend pushes its
	// localized labels while this goroutine is starting, and a setNativeLabels
	// landing in between would find the items still nil and skip them, leaving
	// the English defaults installed here for the rest of the session.
	trayMenuMu.Lock()
	labels := a.currentNativeLabels()
	compose := systray.AddMenuItem(labels.trayCompose, labels.trayCompose)
	systray.AddSeparator()
	show := systray.AddMenuItem(labels.trayShow, labels.trayShow)
	hide := systray.AddMenuItem(labels.trayHide, labels.trayHideTooltip)
	systray.AddSeparator()
	quit := systray.AddMenuItem(labels.trayQuit, labels.trayQuit)
	trayShowItem, trayHideItem, trayQuitItem = show, hide, quit
	trayComposeItem = compose
	trayMenuMu.Unlock()

	go a.handleTrayClicks(compose.ClickedCh, a.openComposeWindow)
	go a.handleTrayClicks(show.ClickedCh, a.showMainWindow)
	go a.handleTrayClicks(hide.ClickedCh, a.hideMainWindow)
	go a.handleTrayClicks(quit.ClickedCh, a.quitFromTray)
}
