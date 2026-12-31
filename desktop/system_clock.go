package meron

import (
	"sync"
	"time"

	wailsRuntime "meron/internal/desktopruntime"
)

// The desktop's own choice of a 12 or 24-hour clock, for the "System" time
// format. The webview goes by the locale and may not see it. GNOME's, macOS's
// and Windows' are read (see system_appearance_<os>.go); on other desktops it
// stays unknown.
var (
	systemClockMu sync.Mutex
	systemClock24 *bool
)

// systemClock answers "system.clock": {hour24: bool}, or {hour24: null} where
// it is unknown and the frontend goes by the locale. The web version's visitors
// have clocks of their own.
func (a *App) systemClock() (any, error) {
	if serverMode {
		return map[string]any{"hour24": nil}, nil
	}
	// Read along with the appearance.
	select {
	case <-systemAppearanceReady:
	case <-time.After(2 * time.Second):
	}
	systemClockMu.Lock()
	defer systemClockMu.Unlock()
	if systemClock24 == nil {
		return map[string]any{"hour24": nil}, nil
	}
	return map[string]any{"hour24": *systemClock24}, nil
}

// setSystemClock records the desktop's clock and, when it changed, tells the
// frontend so the times on screen follow.
func (a *App) setSystemClock(hour24 bool) {
	systemClockMu.Lock()
	changed := systemClock24 == nil || *systemClock24 != hour24
	systemClock24 = &hour24
	systemClockMu.Unlock()
	if changed && a.ctx != nil && !serverMode {
		wailsRuntime.EventsEmit(a.ctx, "system.clock", map[string]any{"hour24": hour24})
	}
}

// setSystemClockFormat records the clock of a time pattern as macOS and Windows
// write them ("HH:mm", "h:mm tt"). One without an hour is ignored.
func (a *App) setSystemClockFormat(format string) {
	if hour24, ok := clockFormatHour24(format); ok {
		a.setSystemClock(hour24)
	}
}

func clockFormatHour24(format string) (hour24, ok bool) {
	quoted := false
	for _, r := range format {
		switch {
		case r == '\'':
			quoted = !quoted
		case quoted:
		case r == 'H' || r == 'k':
			return true, true
		case r == 'h' || r == 'K':
			return false, true
		}
	}
	return false, false
}
