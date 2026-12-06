package meron

import (
	"encoding/base64"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const tinyPNGBase64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII="

func setupMediaTestEnv(t *testing.T) {
	t.Helper()
	// Every root os.UserCacheDir / os.UserConfigDir reads, on every platform,
	// so no test touches a real Meron profile.
	base := t.TempDir()
	t.Setenv("HOME", filepath.Join(base, "home"))
	t.Setenv("XDG_CACHE_HOME", filepath.Join(base, "cache"))
	t.Setenv("XDG_CONFIG_HOME", filepath.Join(base, "config"))
	t.Setenv("LocalAppData", filepath.Join(base, "cache"))
	t.Setenv("AppData", filepath.Join(base, "config"))
	t.Setenv("devserver", "")
	t.Setenv("frontenddevserverurl", "")
}

func TestResolveMediaPathConfinesKeysToMediaDir(t *testing.T) {
	setupMediaTestEnv(t)

	got, err := resolveMediaPath("acct/photo.png")
	if err != nil {
		t.Fatalf("resolveMediaPath returned error: %v", err)
	}
	if want := filepath.Join(mediaDir(), "acct", "photo.png"); got != want {
		t.Fatalf("resolveMediaPath = %q, want %q", got, want)
	}
	got, err = resolveMediaPath("avatars/acct/photo.png")
	if err != nil {
		t.Fatalf("resolveMediaPath returned error: %v", err)
	}
	if want := filepath.Join(userMediaDir(), "avatars", "acct", "photo.png"); got != want {
		t.Fatalf("resolveMediaPath = %q, want %q", got, want)
	}

	for _, key := range []string{"", "../secret.png", "/../secret.png", "avatars/../../../secret.png"} {
		if path, err := resolveMediaPath(key); err == nil {
			t.Fatalf("resolveMediaPath(%q) = %q, nil error; want traversal rejection", key, path)
		}
	}
}

func TestImageMimeForPathMapsKnownImageExtensions(t *testing.T) {
	tests := map[string]string{
		"photo.png":   "image/png",
		"photo.JPG":   "image/jpeg",
		"photo.jpeg":  "image/jpeg",
		"photo.gif":   "image/gif",
		"photo.webp":  "image/webp",
		"photo.bmp":   "image/bmp",
		"photo.other": "image/png",
	}

	for path, want := range tests {
		if got := imageMimeForPath(path); got != want {
			t.Fatalf("imageMimeForPath(%q) = %q, want %q", path, got, want)
		}
	}
}

func TestHasClipboardTypeMatchesCaseAndWhitespace(t *testing.T) {
	types := []string{" text/plain ", "IMAGE/PNG", "image/jpeg"}
	if !hasClipboardType(types, "image/png") {
		t.Fatal("hasClipboardType did not match case-insensitive image/png")
	}
	if hasClipboardType(types, "image/gif") {
		t.Fatal("hasClipboardType matched missing image/gif")
	}
}

func TestCopyImageRejectsInvalidKeyBeforeClipboardAccess(t *testing.T) {
	setupMediaTestEnv(t)

	app := &App{}
	for _, key := range []string{"", "../secret.png"} {
		if _, err := app.copyImage(map[string]any{"key": key}); err == nil || !strings.Contains(err.Error(), "attachment key") {
			t.Fatalf("copyImage(%q) err = %v, want attachment key error", key, err)
		}
	}
}

func TestWriteAvatarFileWritesValidatedImageWithSanitizedAccount(t *testing.T) {
	setupMediaTestEnv(t)

	app := &App{}
	res, err := app.writeAvatarFile(map[string]any{
		"account_id": "acct/../one@example.com",
		"data":       tinyPNGBase64,
	})
	if err != nil {
		t.Fatalf("writeAvatarFile error: %v", err)
	}
	obj, ok := res.(map[string]any)
	if !ok {
		t.Fatalf("writeAvatarFile result = %#v", res)
	}
	url, _ := obj["url"].(string)
	if !strings.HasPrefix(url, "/media/avatars/acct----one-example-com/") || !strings.HasSuffix(url, ".png") {
		t.Fatalf("writeAvatarFile url = %q", url)
	}
	path := filepath.Join(userMediaDir(), strings.TrimPrefix(url, "/media/"))
	if _, err := os.Stat(path); err != nil {
		t.Fatalf("avatar file missing: %v", err)
	}
}

func TestWriteAvatarFileRejectsInvalidInputs(t *testing.T) {
	setupMediaTestEnv(t)

	app := &App{}
	if _, err := app.writeAvatarFile(map[string]any{"data": tinyPNGBase64}); err == nil || !strings.Contains(err.Error(), "account id required") {
		t.Fatalf("missing account err = %v", err)
	}
	if _, err := app.writeAvatarFile(map[string]any{"id": "acct"}); err == nil || !strings.Contains(err.Error(), "missing data") {
		t.Fatalf("missing data err = %v", err)
	}
	if _, err := app.writeAvatarFile(map[string]any{"id": "acct", "data": "not-base64"}); err == nil || !strings.Contains(err.Error(), "decode base64") {
		t.Fatalf("invalid base64 err = %v", err)
	}
	if _, err := app.writeAvatarFile(map[string]any{
		"id":   "acct",
		"data": base64.StdEncoding.EncodeToString([]byte("not an image")),
	}); err == nil || !strings.Contains(err.Error(), "avatar must be") {
		t.Fatalf("non-image err = %v", err)
	}
}
