//go:build darwin && !server

package meron

/*
#cgo CFLAGS: -x objective-c
#cgo LDFLAGS: -framework AppKit -framework Foundation

#include <stdlib.h>

int meronPickSyncFolder(
    const char *title,
    const char *defaultDir,
    int sandboxed,
    char **outPath,
    void **outBookmark,
    int *outBookmarkLen,
    char **outError
);

int meronCreateSyncBookmark(
    const char *path,
    int sandboxed,
    void **outBookmark,
    int *outBookmarkLen,
    char **outError
);

int meronResolveSyncBookmark(
    const void *data,
    int dataLen,
    int sandboxed,
    char **outPath,
    void **outRefreshed,
    int *outRefreshedLen,
    void **outHandle,
    char **outError
);

void meronReleaseSyncBookmark(void *rawHandle);
*/
import "C"

import (
	"context"
	"errors"
	"os"
	"unsafe"

	"github.com/wailsapp/wails/v3/pkg/application"
)

func isMacAppSandbox() bool {
	return os.Getenv("APP_SANDBOX_CONTAINER_ID") != ""
}

func macSandboxFlag() C.int {
	if isMacAppSandbox() {
		return 1
	}
	return 0
}

func pickSyncFolderNative(_ context.Context, title, defaultDir string) (string, []byte, error) {
	if serverMode {
		return "", nil, errNoWebDirectoryChooser
	}
	cTitle := C.CString(title)
	defer C.free(unsafe.Pointer(cTitle))
	cDefaultDir := C.CString(defaultDir)
	defer C.free(unsafe.Pointer(cDefaultDir))

	var (
		cPath        *C.char
		cBookmark    unsafe.Pointer
		cBookmarkLen C.int
		cErr         *C.char
		rc           C.int
	)
	application.InvokeSync(func() {
		rc = C.meronPickSyncFolder(
			cTitle,
			cDefaultDir,
			macSandboxFlag(),
			&cPath,
			&cBookmark,
			&cBookmarkLen,
			&cErr,
		)
	})
	defer func() {
		if cPath != nil {
			C.free(unsafe.Pointer(cPath))
		}
		if cBookmark != nil {
			C.free(cBookmark)
		}
		if cErr != nil {
			C.free(unsafe.Pointer(cErr))
		}
	}()

	if rc < 0 {
		msg := "failed to choose sync folder"
		if cErr != nil {
			msg = C.GoString(cErr)
		}
		return "", nil, errors.New(msg)
	}
	if rc == 0 || cPath == nil {
		return "", nil, nil
	}
	path := C.GoString(cPath)
	var bookmark []byte
	if cBookmark != nil && cBookmarkLen > 0 {
		bookmark = C.GoBytes(cBookmark, cBookmarkLen)
	}
	return path, bookmark, nil
}

func createSyncFolderBookmark(path string) ([]byte, error) {
	cPath := C.CString(path)
	defer C.free(unsafe.Pointer(cPath))
	var (
		cBookmark    unsafe.Pointer
		cBookmarkLen C.int
		cErr         *C.char
	)
	rc := C.meronCreateSyncBookmark(cPath, macSandboxFlag(), &cBookmark, &cBookmarkLen, &cErr)
	defer func() {
		if cBookmark != nil {
			C.free(cBookmark)
		}
		if cErr != nil {
			C.free(unsafe.Pointer(cErr))
		}
	}()
	if rc < 0 {
		msg := "failed to create sync folder bookmark"
		if cErr != nil {
			msg = C.GoString(cErr)
		}
		return nil, errors.New(msg)
	}
	if cBookmark == nil || cBookmarkLen <= 0 {
		return nil, nil
	}
	return C.GoBytes(cBookmark, cBookmarkLen), nil
}

func resolveSyncFolderBookmarkData(data []byte) (string, []byte, func(), error) {
	if len(data) == 0 {
		return "", nil, nil, errors.New("empty bookmark data")
	}
	var (
		cPath         *C.char
		cRefreshed    unsafe.Pointer
		cRefreshedLen C.int
		cHandle       unsafe.Pointer
		cErr          *C.char
	)
	rc := C.meronResolveSyncBookmark(
		unsafe.Pointer(&data[0]),
		C.int(len(data)),
		macSandboxFlag(),
		&cPath,
		&cRefreshed,
		&cRefreshedLen,
		&cHandle,
		&cErr,
	)
	defer func() {
		if cPath != nil {
			C.free(unsafe.Pointer(cPath))
		}
		if cRefreshed != nil {
			C.free(cRefreshed)
		}
		if cErr != nil {
			C.free(unsafe.Pointer(cErr))
		}
	}()
	if rc < 0 {
		if cHandle != nil {
			C.meronReleaseSyncBookmark(cHandle)
		}
		msg := "failed to resolve sync folder bookmark"
		if cErr != nil {
			msg = C.GoString(cErr)
		}
		return "", nil, nil, errors.New(msg)
	}
	path := ""
	if cPath != nil {
		path = C.GoString(cPath)
	}
	var refreshed []byte
	if cRefreshed != nil && cRefreshedLen > 0 {
		refreshed = C.GoBytes(cRefreshed, cRefreshedLen)
	}
	handle := cHandle
	release := func() {
		if handle != nil {
			C.meronReleaseSyncBookmark(handle)
			handle = nil
		}
	}
	return path, refreshed, release, nil
}
