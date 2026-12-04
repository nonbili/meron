//go:build !windows

package meron

// Only Windows keeps an icon per window; elsewhere the app or its desktop
// entry carries it.
func refreshWindowIcons() {}
