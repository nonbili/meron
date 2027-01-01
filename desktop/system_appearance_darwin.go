//go:build darwin && !server

package meron

/*
#cgo CFLAGS: -x objective-c
#cgo LDFLAGS: -framework Foundation -framework AppKit

void setupAppearanceObserver();
void teardownAppearanceObserver();
*/
import "C"

//export goSystemAppearanceChanged
func goSystemAppearanceChanged(dark C.int) {
	if globalApp == nil {
		return
	}
	// Called on the main thread; the event emit must not block AppKit.
	go globalApp.setSystemAppearance(dark != 0)
}

//export goSystemClockChanged
func goSystemClockChanged(format *C.char) {
	if globalApp == nil {
		return
	}
	pattern := C.GoString(format)
	go globalApp.setSystemClockFormat(pattern)
}

//export goSystemDatesChanged
func goSystemDatesChanged(locale *C.char, firstDay C.int) {
	if globalApp == nil {
		return
	}
	globalApp.setSystemDates(C.GoString(locale), int(firstDay))
}

func (a *App) setupAppearanceListener() {
	C.setupAppearanceObserver()
}

func (a *App) closeAppearanceListener() {
	C.teardownAppearanceObserver()
}
