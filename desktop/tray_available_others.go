//go:build !linux

package meron

// trayAvailable says whether the desktop shows tray icons. A var so tests can
// answer it.
var trayAvailable = func() bool { return true }
