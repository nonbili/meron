//go:build windows

package meron

import (
	"strconv"
	"sync"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
)

const (
	personalizeKey   = `Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`
	internationalKey = `Control Panel\International`
)

var (
	appearanceMu   sync.Mutex
	appearanceStop windows.Handle
)

// setupAppearanceListener reads the "Choose your app mode" setting
// (AppsUseLightTheme) and the region's formats, and watches their
// registry keys for changes on background goroutines, until
// closeAppearanceListener signals the stop event.
func (a *App) setupAppearanceListener() {
	// The first readings are taken here, before startup moves on, so the boot
	// queries have them. What can't be read stays unknown.
	defer systemAppearanceSettled()
	stop, err := windows.CreateEvent(nil, 1, 0, nil)
	if err != nil {
		a.logf("appearance: create event: %v", err)
		return
	}
	appearanceMu.Lock()
	appearanceStop = stop
	appearanceMu.Unlock()

	a.followRegistryKey(personalizeKey, stop, func(key registry.Key) {
		if light, _, err := key.GetIntegerValue("AppsUseLightTheme"); err == nil {
			a.setSystemAppearance(light == 0)
		}
	})
	a.followRegistryKey(internationalKey, stop, func(key registry.Key) {
		if format, _, err := key.GetStringValue("sShortTime"); err == nil {
			a.setSystemClockFormat(format)
		}
		locale, _, _ := key.GetStringValue("LocaleName")
		firstDay := -1
		// Windows numbers Monday 0 … Sunday 6.
		if value, _, err := key.GetStringValue("iFirstDayOfWeek"); err == nil {
			if day, err := strconv.Atoi(value); err == nil && day >= 0 && day <= 6 {
				firstDay = (day + 1) % 7
			}
		}
		a.setSystemDates(locale, firstDay)
	})
}

// followRegistryKey reports a key of the user's now, and again each time a
// value in it changes until stop is signaled.
func (a *App) followRegistryKey(path string, stop windows.Handle, report func(registry.Key)) {
	key, err := registry.OpenKey(registry.CURRENT_USER, path, registry.QUERY_VALUE|registry.NOTIFY)
	if err != nil {
		a.logf("appearance: open %s: %v", path, err)
		return
	}
	report(key)
	changed, err := windows.CreateEvent(nil, 0, 0, nil)
	if err != nil {
		a.logf("appearance: create event: %v", err)
		key.Close()
		return
	}
	go func() {
		defer key.Close()
		defer windows.CloseHandle(changed)
		for {
			if err := windows.RegNotifyChangeKeyValue(windows.Handle(key), false, windows.REG_NOTIFY_CHANGE_LAST_SET, changed, true); err != nil {
				a.logf("appearance: watch %s: %v", path, err)
				return
			}
			event, err := windows.WaitForMultipleObjects([]windows.Handle{changed, stop}, false, windows.INFINITE)
			if err != nil || event != windows.WAIT_OBJECT_0 {
				return
			}
			report(key)
		}
	}()
}

func (a *App) closeAppearanceListener() {
	appearanceMu.Lock()
	stop := appearanceStop
	appearanceStop = 0
	appearanceMu.Unlock()
	if stop != 0 {
		// The watcher goroutines wake on this and return; the handle itself is
		// left to process exit, since they may still be waiting on it.
		windows.SetEvent(stop)
	}
}
