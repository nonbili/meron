//go:build linux && !server

package meron

import (
	"context"
	"testing"
	"time"

	"github.com/godbus/dbus/v5"
)

type fakePortal map[string]dbus.Variant

func (p fakePortal) ReadOne(namespace, key string) (dbus.Variant, *dbus.Error) {
	value, ok := p[namespace+" "+key]
	if !ok {
		return dbus.Variant{}, dbus.NewError("org.freedesktop.portal.Error.NotFound", nil)
	}
	return value, nil
}

func startFakePortal(t *testing.T, desktop string) (*App, *dbus.Conn) {
	t.Helper()
	conn := startTestBus(t)
	portal := fakePortal{
		appearanceNamespace + " " + appearanceColorScheme: dbus.MakeVariant(uint32(1)),
		gnomeInterface + " " + gnomeClockFormat:           dbus.MakeVariant("24h"),
	}
	if err := conn.Export(portal, portalPath, portalSettings); err != nil {
		t.Fatal(err)
	}
	if _, err := conn.RequestName(portalDestination, dbus.NameFlagDoNotQueue); err != nil {
		t.Fatal(err)
	}
	t.Setenv("XDG_CURRENT_DESKTOP", desktop)
	reset := func() {
		systemClockMu.Lock()
		systemClock24 = nil
		systemClockMu.Unlock()
		systemAppearanceMu.Lock()
		systemAppearanceKnown, systemAppearanceDark = false, false
		systemAppearanceMu.Unlock()
	}
	reset()
	a := NewApp()
	a.setupAppearanceListener()
	t.Cleanup(func() { a.closeAppearanceListener(); reset() })
	waitUntil(t, "the color scheme", func() bool {
		systemAppearanceMu.Lock()
		defer systemAppearanceMu.Unlock()
		return systemAppearanceKnown && systemAppearanceDark
	})
	return a, conn
}

func waitUntil(t *testing.T, what string, done func() bool) {
	t.Helper()
	for deadline := time.Now().Add(5 * time.Second); !done(); time.Sleep(5 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
	}
}

func clockAnswer(t *testing.T, a *App) any {
	t.Helper()
	res, err := a.InvokeContext(context.Background(), "system.clock", nil)
	if err != nil {
		t.Fatal(err)
	}
	return res.(map[string]any)["hour24"]
}

func TestSystemClockFollowsGnome(t *testing.T) {
	a, conn := startFakePortal(t, "ubuntu:GNOME")
	waitUntil(t, "the 24-hour clock", func() bool { return clockAnswer(t, a) == true })
	if err := conn.Emit(portalPath, portalSettings+".SettingChanged", gnomeInterface, gnomeClockFormat, dbus.MakeVariant("12h")); err != nil {
		t.Fatal(err)
	}
	waitUntil(t, "the 12-hour clock", func() bool { return clockAnswer(t, a) == false })
	if err := conn.Emit(portalPath, portalSettings+".SettingChanged", appearanceNamespace, appearanceColorScheme, dbus.MakeVariant(uint32(2))); err != nil {
		t.Fatal(err)
	}
	waitUntil(t, "the light scheme", func() bool {
		systemAppearanceMu.Lock()
		defer systemAppearanceMu.Unlock()
		return !systemAppearanceDark
	})
}

// Another desktop's portal answers with GNOME's default, which nobody chose.
func TestSystemClockUnknownElsewhere(t *testing.T) {
	a, conn := startFakePortal(t, "sway")
	if err := conn.Emit(portalPath, portalSettings+".SettingChanged", gnomeInterface, gnomeClockFormat, dbus.MakeVariant("24h")); err != nil {
		t.Fatal(err)
	}
	time.Sleep(100 * time.Millisecond)
	if got := clockAnswer(t, a); got != nil {
		t.Fatalf("hour24 = %v", got)
	}
}
