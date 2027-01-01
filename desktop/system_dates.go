package meron

import (
	"os"
	"strings"
	"sync"

	wailsRuntime "meron/internal/desktopruntime"
)

// The desktop's region and first day of the week, for the "System" date format
// and week. The webview goes by the language, which may be of another region.
// Linux has them in the environment; macOS and Windows are read along with the
// appearance (see system_appearance_<os>.go).
type systemDatesInfo struct {
	// A BCP 47 tag ("en-GB"), or "" where it is unknown.
	locale string
	// 0 Sunday … 6 Saturday, or -1 to go by the locale.
	firstDay int
}

var (
	systemDatesMu     sync.Mutex
	systemDatesEmitMu sync.Mutex
	systemDatesKnown  = systemDatesInfo{firstDay: -1}
)

func (info systemDatesInfo) payload() map[string]any {
	payload := map[string]any{"locale": nil, "first_day": nil}
	if info.locale != "" {
		payload["locale"] = info.locale
	}
	if info.firstDay >= 0 && info.firstDay <= 6 {
		payload["first_day"] = info.firstDay
	}
	return payload
}

// systemDates answers "system.dates": {locale, first_day}, each null where it
// is unknown. The web version's visitors have regions of their own.
func (a *App) systemDates() (any, error) {
	if serverMode {
		return systemDatesInfo{firstDay: -1}.payload(), nil
	}
	waitForSystemAppearance()
	systemDatesMu.Lock()
	defer systemDatesMu.Unlock()
	return systemDatesKnown.payload(), nil
}

// setSystemDates records the desktop's region, as the system names it, and
// first day of the week, and tells the frontend when they changed. They are
// recorded by the time it returns, so a reading made before the appearance's is
// in the boot query's answer; the event must not block the caller.
func (a *App) setSystemDates(locale string, firstDay int) {
	info := systemDatesInfo{locale: localeTag(locale), firstDay: firstDay}
	systemDatesMu.Lock()
	changed := systemDatesKnown != info
	systemDatesKnown = info
	systemDatesMu.Unlock()
	if changed && a.ctx != nil && !serverMode {
		go a.emitSystemDates()
	}
}

// emitSystemDates tells the frontend the dates as they are by its turn, so the
// last event always has the latest.
func (a *App) emitSystemDates() {
	systemDatesEmitMu.Lock()
	defer systemDatesEmitMu.Unlock()
	systemDatesMu.Lock()
	info := systemDatesKnown
	systemDatesMu.Unlock()
	wailsRuntime.EventsEmit(a.ctx, "system.dates", info.payload())
}

// localeTag is the BCP 47 tag of a locale as POSIX ("en_GB.UTF-8"), macOS
// ("en_US@rg=dezzzz") or Windows ("en-GB") name it, or "" for none.
func localeTag(name string) string {
	name, modifiers, _ := strings.Cut(name, "@")
	name, _, _ = strings.Cut(name, ".")
	if name == "" || name == "C" || name == "POSIX" {
		return ""
	}
	gregorian := false
	parts := strings.Split(strings.ReplaceAll(name, "_", "-"), "-")
	for _, modifier := range strings.Split(modifiers, ";") {
		gregorian = gregorian || modifier == "calendar=gregorian"
		// A region picked apart from the language's own.
		if region, ok := strings.CutPrefix(modifier, "rg="); ok && len(region) == 6 {
			if len(parts) > 1 && len(parts[len(parts)-1]) <= 3 {
				parts = parts[:len(parts)-1]
			}
			parts = append(parts, strings.ToUpper(region[:2]))
		}
	}
	tag := strings.Join(parts, "-")
	if gregorian {
		// Chosen over the region's own calendar.
		tag += "-u-ca-gregory"
	}
	return tag
}

// posixTimeLocale is the locale dates are written in by the environment.
func posixTimeLocale() string {
	for _, name := range []string{"LC_ALL", "LC_TIME", "LANG"} {
		if value := os.Getenv(name); value != "" {
			return value
		}
	}
	return ""
}
