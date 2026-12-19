//go:build (!linux && !darwin && !windows) || (linux && (bindings || server)) || (darwin && server)

package meron

// No native chrome to tint here.
func setNativeWindowDark(dark bool) {}

func setNativeTitlebarColors(bg, fg string) {}

func refreshNativeTitlebarCss() {}
