package meron

import (
	"os"
	"path/filepath"
	"testing"
)

func TestDownloadDialogDirPrefersLastSaveDir(t *testing.T) {
	home := t.TempDir()
	// Keep the remembered folder out of the real profile on every platform.
	t.Setenv("HOME", home)
	t.Setenv("USERPROFILE", home)
	t.Setenv("XDG_CONFIG_HOME", filepath.Join(home, ".config"))
	t.Setenv("APPDATA", filepath.Join(home, "AppData"))
	downloads := filepath.Join(home, "Downloads")
	if err := os.MkdirAll(downloads, 0o755); err != nil {
		t.Fatal(err)
	}
	prev := downloadsDir
	downloadsDir = func() string { return downloads }
	t.Cleanup(func() { downloadsDir = prev })
	resolve := func(p string) string {
		if r, err := filepath.EvalSymlinks(p); err == nil {
			return r
		}
		return p
	}

	a := &App{}
	if got := a.downloadDialogDir(); got != resolve(downloads) {
		t.Fatalf("first save dir = %q, want Downloads %q", got, resolve(downloads))
	}

	chosen := t.TempDir()
	a.rememberDownloadDir(chosen)
	if got := a.downloadDialogDir(); got != resolve(chosen) {
		t.Fatalf("after save dir = %q, want %q", got, resolve(chosen))
	}

	// A fresh App reads the folder back from disk.
	if got := (&App{}).downloadDialogDir(); got != resolve(chosen) {
		t.Fatalf("persisted save dir = %q, want %q", got, resolve(chosen))
	}

	// A remembered folder that's gone falls back to Downloads.
	if err := os.RemoveAll(chosen); err != nil {
		t.Fatal(err)
	}
	if got := (&App{}).downloadDialogDir(); got != resolve(downloads) {
		t.Fatalf("missing save dir = %q, want Downloads %q", got, resolve(downloads))
	}
}

func TestDownloadDialogDirKeepsTrailingWhitespace(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("USERPROFILE", home)
	t.Setenv("XDG_CONFIG_HOME", filepath.Join(home, ".config"))
	t.Setenv("APPDATA", filepath.Join(home, "AppData"))
	chosen := filepath.Join(t.TempDir(), "saved ")
	if err := os.Mkdir(chosen, 0o755); err != nil {
		t.Skipf("filesystem rejects trailing space: %v", err)
	}

	(&App{}).rememberDownloadDir(chosen)
	want := chosen
	if r, err := filepath.EvalSymlinks(chosen); err == nil {
		want = r
	}
	if got := (&App{}).downloadDialogDir(); got != want {
		t.Fatalf("persisted save dir = %q, want %q", got, want)
	}
}
