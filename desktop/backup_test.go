package meron

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"runtime"
	"testing"
	"time"
)

func TestBackupFilenameIsDated(t *testing.T) {
	got := backupFilename(time.Date(2026, 8, 10, 15, 4, 5, 0, time.UTC))
	if want := "meron-backup-2026-08-10.json"; got != want {
		t.Fatalf("backupFilename() = %q, want %q", got, want)
	}
}

func TestBackupImportResult(t *testing.T) {
	app := &App{}
	for _, tc := range []struct{ raw, want string }{
		{`{"needs_passphrase":true}`, `{"needsPassphrase":true,"path":"backup.json"}`},
		{`{"accounts":2,"contacts":1,"openpgp_missing_secret":["acc"],"forwarding_off":1}`, `{"accounts":2,"contacts":1,"feeds":0,"forwardingOff":1,"openpgpMissingSecret":["acc"],"secrets":0,"settings":0,"skipped":0}`},
		{`{"accounts":0}`, `{"accounts":0,"contacts":0,"feeds":0,"forwardingOff":0,"openpgpMissingSecret":[],"secrets":0,"settings":0,"skipped":0}`},
	} {
		var raw any
		if err := json.Unmarshal([]byte(tc.raw), &raw); err != nil {
			t.Fatal(err)
		}
		result, err := app.backupImportResult(raw, "backup.json")
		if err != nil {
			t.Fatal(err)
		}
		got, err := json.Marshal(result)
		if err != nil || string(got) != tc.want {
			t.Errorf("%s: got %s (%v), want %s", tc.raw, got, err, tc.want)
		}
	}
	if _, err := app.backupImportResult(map[string]any{}, "backup.json"); err == nil {
		t.Fatal("empty reply treated as a successful restore")
	}
}

func TestDesktopStorageUsageIncludesArchive(t *testing.T) {
	usage := desktopStorageUsage{StorageUsage: StorageUsage{CacheBytes: 1, DbBytes: 2}, ArchiveBytes: 3}
	got, err := json.Marshal(usage)
	if err != nil || string(got) != `{"cacheBytes":1,"dbBytes":2,"archiveBytes":3}` {
		t.Fatalf("unexpected storage usage: %s (%v)", got, err)
	}
}

// Exporting secrets without a passphrase must fail before the sidecar is asked
// for anything, so a plaintext file carrying passwords cannot be produced even
// if the core's own guard regressed.
func TestExportBackupRequiresPassphraseForSecrets(t *testing.T) {
	app := &App{}
	_, err := app.exportBackup(context.Background(), map[string]any{"include_secrets": true})
	if err == nil {
		t.Fatal("exportBackup() with secrets and no passphrase succeeded, want error")
	}
	if got := err.Error(); got != "a passphrase is required to include account passwords" {
		t.Fatalf("exportBackup() error = %q", got)
	}
}

// os.WriteFile's mode applies only on create, so overwriting a world-readable
// file would leave the backup readable by other users.
func TestWritePrivateFileTightensAnExistingFilesMode(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("Unix file modes are not meaningful on Windows")
	}
	path := filepath.Join(t.TempDir(), "meron-backup.json")
	if err := os.WriteFile(path, []byte("stale"), 0o644); err != nil {
		t.Fatal(err)
	}

	if err := writePrivateFile(path, []byte("fresh")); err != nil {
		t.Fatalf("writePrivateFile() = %v", err)
	}

	info, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if got := info.Mode().Perm(); got != 0o600 {
		t.Errorf("mode = %#o, want 0600", got)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if string(data) != "fresh" {
		t.Errorf("contents = %q, want %q", data, "fresh")
	}
}

func TestWritePrivateFileCreatesWithOwnerOnlyMode(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("Unix file modes are not meaningful on Windows")
	}
	path := filepath.Join(t.TempDir(), "new-backup.json")

	if err := writePrivateFile(path, []byte("data")); err != nil {
		t.Fatalf("writePrivateFile() = %v", err)
	}

	info, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if got := info.Mode().Perm(); got != 0o600 {
		t.Errorf("mode = %#o, want 0600", got)
	}
}
