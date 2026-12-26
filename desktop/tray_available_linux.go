package meron

import (
	"context"
	"time"

	"github.com/godbus/dbus/v5"
)

// trayAvailable says whether the desktop shows tray icons: GNOME, for one,
// doesn't without an extension. Asked when a window is about to be hidden, as
// extensions come and go. A var so tests can answer it.
var trayAvailable = func() bool {
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		return false
	}
	defer func() { _ = conn.Close() }()
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	var owned bool
	err = conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.NameHasOwner", 0, "org.kde.StatusNotifierWatcher").Store(&owned)
	if err != nil || !owned {
		return false
	}
	// The watcher only keeps the list; something has to show the icons.
	var shown dbus.Variant
	err = conn.Object("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher").CallWithContext(
		ctx, "org.freedesktop.DBus.Properties.Get", 0,
		"org.kde.StatusNotifierWatcher", "IsStatusNotifierHostRegistered",
	).Store(&shown)
	registered, isBool := shown.Value().(bool)
	// One that doesn't say is taken at its word.
	return err != nil || !isBool || registered
}
