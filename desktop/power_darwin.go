//go:build darwin && !server

package meron

/*
#cgo CFLAGS: -x objective-c -Wno-deprecated-declarations
#cgo LDFLAGS: -framework Foundation -framework AppKit

void setupResumeObserver();
void teardownResumeObserver();
*/
import "C"

//export goSystemResumed
func goSystemResumed() {
	if globalApp == nil {
		return
	}
	globalApp.onSystemResumed()
}

//export goSystemSuspending
func goSystemSuspending() {
	if globalApp == nil {
		return
	}
	globalApp.onSystemSuspending()
}

func (a *App) setupResumeListener() {
	C.setupResumeObserver()
}

func (a *App) closeResumeListener() {
	C.teardownResumeObserver()
}
