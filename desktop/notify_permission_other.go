//go:build !darwin || server

package meron

// Only macOS gates notifications behind a permission Meron asks for; the
// other platforms show them without one.
func notificationPermission() string { return "unsupported" }

// The click that launches Meron reaches it through setupNotificationListener
// here.
func setupNotificationDelegateEarly() {}

func requestNotificationPermission() {}

func requestNotificationPermissionAndWait() string { return "unsupported" }

func openSystemNotificationSettings() {}
