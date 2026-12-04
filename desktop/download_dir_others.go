//go:build !windows

package meron

import "runtime"

// platformDownloadsDir is XDG_DOWNLOAD_DIR on Linux, which may be localized
// (like ~/Téléchargements); other systems use the conventional ~/Downloads.
func platformDownloadsDir(home string) string {
	if runtime.GOOS == "linux" {
		return xdgUserDir(home, "XDG_DOWNLOAD_DIR")
	}
	return ""
}
