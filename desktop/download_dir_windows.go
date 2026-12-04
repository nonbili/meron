package meron

import "golang.org/x/sys/windows"

// platformDownloadsDir is the Downloads known folder, which the user may have
// moved away from %USERPROFILE%\Downloads through its Location settings.
func platformDownloadsDir(string) string {
	dir, err := windows.KnownFolderPath(windows.FOLDERID_Downloads, 0)
	if err != nil {
		return ""
	}
	return dir
}
