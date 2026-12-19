//go:build (!linux && !darwin) || (darwin && server)

package meron

// Windows keeps the colour icon: the setting isn't offered there.
func applyPlatformTrayIcon(unread, monochrome bool) error {
	traySetIcon(trayIcon(unread))
	return nil
}
