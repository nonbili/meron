//go:build darwin && !server

package meron

/*
#cgo CFLAGS: -x objective-c
#cgo LDFLAGS: -framework AppKit

void setAppAppearanceDark(int dark);
*/
import "C"

// setNativeWindowDark pins NSApp's appearance to the app's own theme.
//
// The title bar is hidden here (see run.go), but the appearance still drives
// the traffic lights, the native context menus, sheets and scroll bars, which
// would otherwise follow the system while the window paints the opposite theme.
func setNativeWindowDark(dark bool) {
	value := C.int(0)
	if dark {
		value = 1
	}
	C.setAppAppearanceDark(value)
}

// macOS hides the native title bar; the frontend's MacTitleBar strip already
// paints the side nav color.
func setNativeTitlebarColors(bg, fg string) {}

func refreshNativeTitlebarCss() {}

// setNativePopupColors: only GTK themes the webview's popups by itself.
func setNativePopupColors(bg, fg string) {}
