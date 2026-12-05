package meron

import (
	"bufio"
	"context"
	"os"
	"path/filepath"
	"strings"

	wailsRuntime "meron/internal/desktopruntime"
)

// saveDownloadDialog is the save dialog for files taken out of mail
// (attachments, .eml exports). It opens in the folder the user last saved such
// a file to, or the system Downloads folder the first time, instead of
// wherever the toolkit defaults to (usually the home folder). Callers report a
// completed save with rememberSavedFile, so a failed write doesn't replace the
// last good folder. The portal (Flatpak) is left alone: it remembers its own
// last folder, and the paths it returns are document-portal paths that are no
// use as a starting folder.
func (a *App) saveDownloadDialog(ctx context.Context, options wailsRuntime.SaveDialogOptions) (string, error) {
	if !useFileChooserPortal() && options.DefaultDirectory == "" {
		options.DefaultDirectory = a.downloadDialogDir()
	}
	return saveFileDialog(ctx, options)
}

// rememberSavedFile records the folder of a file saveDownloadDialog chose,
// once it has been written.
func (a *App) rememberSavedFile(dest string) {
	if dest != "" && !useFileChooserPortal() && !serverMode {
		a.rememberDownloadDir(filepath.Dir(dest))
	}
}

func lastSaveDirPath() string {
	return filepath.Join(appConfigDir(), "last-save-dir")
}

func (a *App) downloadDialogDir() string {
	a.filePickerMu.Lock()
	dir := a.lastSaveDir
	if dir == "" {
		if data, err := os.ReadFile(lastSaveDirPath()); err == nil {
			dir = string(data) // written without a delimiter; a name may end in whitespace
			a.lastSaveDir = dir
		}
	}
	a.filePickerMu.Unlock()

	if dir, ok := usablePickerDir(dir); ok {
		return dir
	}
	return filePickerDefaultDir(downloadsDir())
}

// downloadsDir is swapped out by tests, since the Windows known folder doesn't
// follow the environment.
var downloadsDir = userDownloadsDir

func (a *App) rememberDownloadDir(dir string) {
	a.filePickerMu.Lock()
	defer a.filePickerMu.Unlock()
	if dir == a.lastSaveDir {
		return
	}
	a.lastSaveDir = dir
	path := lastSaveDirPath()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err == nil {
		_ = os.WriteFile(path, []byte(dir), 0o600)
	}
}

// userDownloadsDir is the user's Downloads folder as the platform knows it,
// else ~/Downloads. It may not exist; callers fall back to the home folder.
func userDownloadsDir() string {
	home, err := os.UserHomeDir()
	if err != nil {
		return ""
	}
	if dir := platformDownloadsDir(home); dir != "" {
		return dir
	}
	return filepath.Join(home, "Downloads")
}

// unquoteShellDouble decodes a shell double-quoted string the way
// user-dirs.dirs writes one: a backslash escapes $, `, " and \, and is kept
// literally before anything else. "$HOME" stays unexpanded for the caller.
func unquoteShellDouble(s string) (string, bool) {
	if len(s) < 2 || s[0] != '"' || s[len(s)-1] != '"' {
		return "", false
	}
	s = s[1 : len(s)-1]
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		c := s[i]
		if c == '\\' && i+1 < len(s) && strings.IndexByte("$`\"\\", s[i+1]) >= 0 {
			i++
			c = s[i]
		} else if c == '"' {
			return "", false
		}
		b.WriteByte(c)
	}
	return b.String(), true
}

// xdgUserDir reads one entry of xdg-user-dirs' user-dirs.dirs, whose values
// are absolute or "$HOME/"-relative paths in double quotes.
func xdgUserDir(home, key string) string {
	// XDG requires absolute paths; relative overrides are ignored.
	if v := os.Getenv(key); filepath.IsAbs(v) {
		return v
	}
	configHome := os.Getenv("XDG_CONFIG_HOME")
	if !filepath.IsAbs(configHome) {
		configHome = filepath.Join(home, ".config")
	}
	f, err := os.Open(filepath.Join(configHome, "user-dirs.dirs"))
	if err != nil {
		return ""
	}
	defer f.Close()
	scanner := bufio.NewScanner(f)
	for scanner.Scan() {
		name, value, ok := strings.Cut(strings.TrimSpace(scanner.Text()), "=")
		if !ok || strings.TrimSpace(name) != key {
			continue
		}
		// Only a literal $HOME at the start expands; an escaped \$HOME doesn't.
		value = strings.TrimSpace(value)
		prefix := ""
		if rest, ok := strings.CutPrefix(value, `"$HOME`); ok {
			prefix, value = home, `"`+rest
		}
		value, ok = unquoteShellDouble(value)
		if !ok {
			return ""
		}
		value = prefix + value
		if !filepath.IsAbs(value) || filepath.Clean(value) == filepath.Clean(home) {
			// xdg-user-dirs sets a disabled folder to $HOME itself.
			return ""
		}
		return value
	}
	return ""
}
