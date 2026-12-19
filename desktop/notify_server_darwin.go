//go:build server

package meron

// The web version shows notifications in a browser tab (see notify_web.go), so
// on macOS it has no Notification Center to hand them to.

func (a *App) setupNotificationListener() {}

func (a *App) closeNotificationListener() {}

func (a *App) deliverNotification(notification) string { return "" }

func (a *App) withdrawNotification(string) {}
