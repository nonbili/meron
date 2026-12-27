//go:build (!linux && !darwin && !windows) || (linux && (bindings || server)) || (darwin && server)

package meron

// No native chrome to tint here.
func setNativeWindowDark(dark bool) {}

func setNativeTitlebarColors(bg, fg string) {}

func refreshNativeTitlebarCss() {}

// setNativePopupColors: only GTK themes the webview's popups by itself.
func setNativePopupColors(bg, fg string) {}
