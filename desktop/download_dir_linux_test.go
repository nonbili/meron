package meron

import (
	"os"
	"path/filepath"
	"testing"
)

// xdg-user-dirs only exists on Linux, and its "$HOME/..." values keep their
// forward slashes, so these run there alone.

func writeUserDirs(t *testing.T, configHome, body string) {
	t.Helper()
	if err := os.MkdirAll(configHome, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(configHome, "user-dirs.dirs"), []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestXDGUserDirReadsHomeRelativeEntry(t *testing.T) {
	home := t.TempDir()
	configHome := filepath.Join(home, ".config")
	t.Setenv("XDG_CONFIG_HOME", configHome)
	t.Setenv("XDG_DOWNLOAD_DIR", "")
	writeUserDirs(t, configHome, "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\"\n")

	want := filepath.Join(home, "Téléchargements")
	if got := xdgUserDir(home, "XDG_DOWNLOAD_DIR"); got != want {
		t.Fatalf("xdgUserDir = %q, want %q", got, want)
	}
}

func TestXDGUserDirDecodesShellEscapes(t *testing.T) {
	home := t.TempDir()
	configHome := filepath.Join(home, ".config")
	t.Setenv("XDG_CONFIG_HOME", configHome)
	t.Setenv("XDG_DOWNLOAD_DIR", "")
	writeUserDirs(t, configHome, `XDG_DOWNLOAD_DIR="$HOME/Downloads \$budget \"q\" \\x"`+"\n")

	want := filepath.Join(home, `Downloads $budget "q" \x`)
	if got := xdgUserDir(home, "XDG_DOWNLOAD_DIR"); got != want {
		t.Fatalf("xdgUserDir = %q, want %q", got, want)
	}

	writeUserDirs(t, configHome, `XDG_DOWNLOAD_DIR="\$HOME/Downloads"`+"\n")
	if got := xdgUserDir(home, "XDG_DOWNLOAD_DIR"); got != "" {
		t.Fatalf("escaped $HOME got %q, want empty (relative path)", got)
	}
}

func TestXDGUserDirIgnoresDisabledOrMissingEntry(t *testing.T) {
	home := t.TempDir()
	configHome := filepath.Join(home, ".config")
	t.Setenv("XDG_CONFIG_HOME", configHome)
	t.Setenv("XDG_DOWNLOAD_DIR", "")

	if got := xdgUserDir(home, "XDG_DOWNLOAD_DIR"); got != "" {
		t.Fatalf("without user-dirs.dirs got %q, want empty", got)
	}
	writeUserDirs(t, configHome, "XDG_DOWNLOAD_DIR=\"$HOME/\"\n")
	if got := xdgUserDir(home, "XDG_DOWNLOAD_DIR"); got != "" {
		t.Fatalf("disabled entry got %q, want empty", got)
	}
}

func TestXDGUserDirIgnoresRelativeOverrides(t *testing.T) {
	home := t.TempDir()
	writeUserDirs(t, filepath.Join(home, ".config"), "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n")
	t.Setenv("XDG_CONFIG_HOME", "relative-config")
	t.Setenv("XDG_DOWNLOAD_DIR", "Downloads")

	want := filepath.Join(home, "Downloads")
	if got := xdgUserDir(home, "XDG_DOWNLOAD_DIR"); got != want {
		t.Fatalf("xdgUserDir = %q, want %q", got, want)
	}
}
