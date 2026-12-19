//go:build !linux && !darwin

package meron

import "fyne.io/systray"

// Windows keeps the colour icon: the setting isn't offered there.
func applyPlatformTrayIcon(unread, monochrome bool) error {
	systray.SetIcon(trayIcon(unread))
	return nil
}
