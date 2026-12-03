//go:build !darwin

package main

// Only macOS gates notifications behind a permission Meron asks for; the
// other platforms show them without one.
func notificationPermission() string { return "unsupported" }

func openSystemNotificationSettings() {}
