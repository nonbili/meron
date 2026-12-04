//go:build !darwin

package meron

// Only macOS has a Dock tile badge; Linux and Windows show unread mail
// through the tray icon.
func platformSetDockBadgeLabel(string) {}
