//go:build !darwin || server

package meron

import (
	"context"

	wailsRuntime "meron/internal/desktopruntime"
)

func isMacAppSandbox() bool { return false }

func pickSyncFolderNative(ctx context.Context, title, defaultDir string) (string, []byte, error) {
	path, err := openDirectoryDialog(ctx, wailsRuntime.OpenDialogOptions{
		Title:            title,
		DefaultDirectory: defaultDir,
	})
	return path, nil, err
}

func createSyncFolderBookmark(_ string) ([]byte, error) { return nil, nil }

func resolveSyncFolderBookmarkData(_ []byte) (string, []byte, func(), error) {
	return "", nil, nil, nil
}
