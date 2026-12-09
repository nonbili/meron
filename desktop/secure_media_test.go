package meron

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestDecryptedAttachmentKeysResolveInsideTheSecureDir(t *testing.T) {
	t.Setenv("XDG_RUNTIME_DIR", t.TempDir())
	path, err := mediaFilePath("e2ee/acc/INBOX/7/0.txt")
	if err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(path, secureMediaDir()+string(filepath.Separator)) {
		t.Fatalf("decrypted attachment resolved outside the secure dir: %s", path)
	}
	if _, err := mediaFilePath("e2ee/../../etc/passwd"); err == nil {
		if p, _ := mediaFilePath("e2ee/../../etc/passwd"); !strings.HasPrefix(p, secureMediaDir()) {
			t.Fatalf("traversal escaped the secure dir: %s", p)
		}
	}
	plain, err := mediaFilePath("acc/INBOX/7/0.txt")
	if err != nil || !strings.HasPrefix(plain, mediaDir()) {
		t.Fatalf("plain attachment moved: %s %v", plain, err)
	}
}

func TestSidecarGetsTheSecureMediaDir(t *testing.T) {
	t.Setenv("XDG_RUNTIME_DIR", t.TempDir())
	want := "MERON_SECURE_MEDIA_DIR=" + secureMediaDir()
	for _, kv := range sidecarEnv() {
		if kv == want {
			return
		}
	}
	t.Fatalf("sidecar env lacks %s", want)
}

// Without XDG_RUNTIME_DIR (no logind session on Linux; macOS; Windows)
// decrypted attachments go to a fixed directory in the per-user cache: private
// (no other local user can write there, unlike the shared temp dir) and the same
// in every run, so the next start can clear what a crash left (the core
// does, meron-core parse::reset_secure_media).
func TestSecureMediaDirFallbackIsStableAndPrivate(t *testing.T) {
	t.Setenv("XDG_RUNTIME_DIR", "")
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	tmp := t.TempDir()
	t.Setenv("TMPDIR", tmp)
	dir := secureMediaDir()
	if dir != filepath.Join(appCacheDir(), "secure-media") {
		t.Fatalf("secure media dir %s is not in the per-user cache", dir)
	}
	if strings.HasPrefix(dir, tmp+string(filepath.Separator)) {
		t.Fatalf("secure media dir %s is in the shared temp dir", dir)
	}
	if again := secureMediaDir(); again != dir {
		t.Fatalf("secure media dir moved between calls: %s, then %s", dir, again)
	}
}

// Decrypted files live only while Meron runs. The wipe empties the
// secure dir and touches nothing beside it.
func TestWipeSecureMediaRemovesDecryptedFilesOnly(t *testing.T) {
	runtimeDir := t.TempDir()
	t.Setenv("XDG_RUNTIME_DIR", runtimeDir)
	secret := filepath.Join(secureMediaDir(), "acc", "INBOX", "7", "0.pdf")
	if err := os.MkdirAll(filepath.Dir(secret), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(secret, []byte("plaintext"), 0o600); err != nil {
		t.Fatal(err)
	}
	beside := filepath.Join(filepath.Dir(secureMediaDir()), "other")
	if err := os.WriteFile(beside, []byte("keep"), 0o600); err != nil {
		t.Fatal(err)
	}
	wipeSecureMedia()
	if _, err := os.Stat(secureMediaDir()); !os.IsNotExist(err) {
		t.Fatalf("secure media dir survived the wipe: %v", err)
	}
	if _, err := os.Stat(beside); err != nil {
		t.Fatalf("the wipe removed a file beside the secure dir: %v", err)
	}
	wipeSecureMedia() // nothing there: no panic, no error
}

// The copy handed to another app for a decrypted attachment stays in
// the secure dir (wiped), not in the persistent cache like a plain one.
func TestDecryptedAttachmentsAreOpenedFromTheSecureDir(t *testing.T) {
	t.Setenv("XDG_RUNTIME_DIR", t.TempDir())
	if root := attachmentOpenRoot("e2ee/acc/INBOX/7/0.pdf"); !strings.HasPrefix(root, secureMediaDir()+string(filepath.Separator)) {
		t.Fatalf("decrypted attachment opened from %s", root)
	}
	if root := attachmentOpenRoot("acc/INBOX/7/0.pdf"); root != filepath.Join(appCacheDir(), attachmentOpenDirName) {
		t.Fatalf("plain attachment opened from %s", root)
	}
}

// Quitting wipes the secure dir, once this app's core has had the store.
func TestShutdownWipesSecureMedia(t *testing.T) {
	t.Setenv("XDG_RUNTIME_DIR", t.TempDir())
	if err := os.MkdirAll(secureMediaDir(), 0o700); err != nil {
		t.Fatal(err)
	}
	(&App{sidecar: &Sidecar{holdsStore: true}}).Shutdown(context.Background())
	if _, err := os.Stat(secureMediaDir()); !os.IsNotExist(err) {
		t.Fatalf("secure media dir survived shutdown: %v", err)
	}
}

// An app that quits while still waiting for another one to close leaves that
// app's decrypted attachments alone.
func TestShutdownWhileWaitingKeepsTheOtherAppsSecureMedia(t *testing.T) {
	t.Setenv("XDG_RUNTIME_DIR", t.TempDir())
	shown := filepath.Join(secureMediaDir(), "acc", "INBOX", "7", "0.txt")
	if err := os.MkdirAll(filepath.Dir(shown), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(shown, []byte("plaintext"), 0o600); err != nil {
		t.Fatal(err)
	}
	(&App{sidecar: &Sidecar{inUse: map[string]any{"app": "Meron for GNOME"}}}).Shutdown(context.Background())
	if _, err := os.Stat(shown); err != nil {
		t.Fatalf("quitting while waiting deleted the other app's file: %v", err)
	}
}
