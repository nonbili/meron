//go:build linux

package meron

import (
	"context"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/godbus/dbus/v5"
)

const (
	portalDestination     = "org.freedesktop.portal.Desktop"
	portalPath            = "/org/freedesktop/portal/desktop"
	portalSettings        = "org.freedesktop.portal.Settings"
	appearanceNamespace   = "org.freedesktop.appearance"
	appearanceColorScheme = "color-scheme"
	gnomeInterface        = "org.gnome.desktop.interface"
	gnomeClockFormat      = "clock-format"
)

var (
	appearanceBus *dbus.Conn
	appearanceMu  sync.Mutex
)

// setupAppearanceListener reads the desktop's color scheme from the XDG
// Settings portal and follows its SettingChanged signal. GNOME, KDE and the
// other portal backends all publish the preference there. Without a portal the
// preference stays unknown and the frontend falls back to prefers-color-scheme.
// GNOME's 12 or 24-hour clock is read and followed the same way.
//
// Runs in the background: the first portal call can wait on D-Bus activation,
// and startup must not. The initial value reaches the frontend as an event.
func (a *App) setupAppearanceListener() {
	// Set for the whole session, so there is nothing to follow.
	a.setSystemDates(posixTimeLocale(), -1)
	go func() {
		defer systemAppearanceSettled()
		conn, err := dbus.ConnectSessionBus()
		if err != nil {
			a.logf("appearance: connect session bus: %v", err)
			return
		}
		followed := [][2]string{{appearanceNamespace, appearanceColorScheme}}
		clock := desktopHasGnomeClock(os.Getenv("XDG_CURRENT_DESKTOP"))
		if clock {
			followed = append(followed, [2]string{gnomeInterface, gnomeClockFormat})
		}
		for _, setting := range followed {
			if err := conn.AddMatchSignal(
				dbus.WithMatchInterface(portalSettings),
				dbus.WithMatchMember("SettingChanged"),
				dbus.WithMatchArg(0, setting[0]),
				dbus.WithMatchArg(1, setting[1]),
			); err != nil {
				a.logf("appearance: add SettingChanged match: %v", err)
				_ = conn.Close()
				return
			}
		}

		appearanceMu.Lock()
		appearanceBus = conn
		appearanceMu.Unlock()

		c := make(chan *dbus.Signal, 4)
		conn.Signal(c)

		if value, err := readPortalSetting(conn, appearanceNamespace, appearanceColorScheme); err != nil {
			a.logf("appearance: read color-scheme: %v", err)
		} else {
			// 0 no preference, 1 prefer dark, 2 prefer light.
			scheme, _ := value.Value().(uint32)
			a.setSystemAppearance(scheme == 1)
		}
		if clock {
			if value, err := readPortalSetting(conn, gnomeInterface, gnomeClockFormat); err != nil {
				a.logf("appearance: read clock-format: %v", err)
			} else {
				a.setGnomeClock(value)
			}
		}
		systemAppearanceSettled()

		for s := range c {
			if s.Name != portalSettings+".SettingChanged" || len(s.Body) != 3 {
				continue
			}
			namespace, _ := s.Body[0].(string)
			key, _ := s.Body[1].(string)
			value, ok := s.Body[2].(dbus.Variant)
			if !ok {
				continue
			}
			switch [2]string{namespace, key} {
			case [2]string{appearanceNamespace, appearanceColorScheme}:
				if scheme, ok := value.Value().(uint32); ok {
					a.setSystemAppearance(scheme == 1)
				}
			case [2]string{gnomeInterface, gnomeClockFormat}:
				a.setGnomeClock(value)
			}
		}
	}()
}

// desktopHasGnomeClock says whether the desktop (XDG_CURRENT_DESKTOP) shows the
// clock GNOME's setting picks. Others have clocks of their own, while their
// portal may still answer with that setting's default, which nobody chose.
func desktopHasGnomeClock(desktop string) bool {
	for _, name := range strings.Split(desktop, ":") {
		if strings.EqualFold(name, "GNOME") {
			return true
		}
	}
	return false
}

func (a *App) setGnomeClock(value dbus.Variant) {
	switch format, _ := value.Value().(string); format {
	case "24h":
		a.setSystemClock(true)
	case "12h":
		a.setSystemClock(false)
	}
}

func readPortalSetting(conn *dbus.Conn, namespace, key string) (dbus.Variant, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	portal := conn.Object(portalDestination, portalPath)
	var value dbus.Variant
	err := portal.CallWithContext(ctx, portalSettings+".ReadOne", 0, namespace, key).Store(&value)
	if err != nil {
		// Portals older than version 2 only have the deprecated Read, which
		// wraps the value in a second variant.
		if err := portal.CallWithContext(ctx, portalSettings+".Read", 0, namespace, key).Store(&value); err != nil {
			return dbus.Variant{}, err
		}
		if inner, ok := value.Value().(dbus.Variant); ok {
			value = inner
		}
	}
	return value, nil
}

func (a *App) closeAppearanceListener() {
	appearanceMu.Lock()
	if appearanceBus != nil {
		_ = appearanceBus.Close()
		appearanceBus = nil
	}
	appearanceMu.Unlock()
}
