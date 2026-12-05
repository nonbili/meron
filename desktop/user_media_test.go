package meron

import (
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
)

func writeTestFile(t *testing.T, path, body string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestMigrateUserMediaMovesAvatarsAndWallpapersOutOfTheCache(t *testing.T) {
	setupMediaTestEnv(t)

	writeTestFile(t, filepath.Join(mediaDir(), "avatars", "acct", "old.png"), "old avatar")
	writeTestFile(t, filepath.Join(mediaDir(), "wallpapers", "acct", "wall.png"), "wallpaper")
	writeTestFile(t, filepath.Join(mediaDir(), "avatars", "acct", "both.png"), "cache copy")
	writeTestFile(t, filepath.Join(userMediaDir(), "avatars", "acct", "both.png"), "kept copy")
	writeTestFile(t, filepath.Join(mediaDir(), "acct", "inbox", "1", "0.png"), "attachment")

	if err := migrateUserMedia(); err != nil {
		t.Fatal(err)
	}

	for rel, want := range map[string]string{
		"avatars/acct/old.png":     "old avatar",
		"wallpapers/acct/wall.png": "wallpaper",
		"avatars/acct/both.png":    "kept copy",
	} {
		got, err := os.ReadFile(filepath.Join(userMediaDir(), rel))
		if err != nil || string(got) != want {
			t.Fatalf("%s = %q, %v; want %q", rel, got, err, want)
		}
	}
	for _, kind := range userMediaKinds {
		if _, err := os.Stat(filepath.Join(mediaDir(), kind)); !os.IsNotExist(err) {
			t.Fatalf("cache %s still there: %v", kind, err)
		}
	}
	if _, err := os.Stat(filepath.Join(mediaDir(), "acct", "inbox", "1", "0.png")); err != nil {
		t.Fatalf("attachment moved or removed: %v", err)
	}
	// A destination that isn't a file doesn't count as moved: the source stays.
	writeTestFile(t, filepath.Join(mediaDir(), "avatars", "acct", "dir.png"), "keep me")
	if err := os.MkdirAll(filepath.Join(userMediaDir(), "avatars", "acct", "dir.png"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := migrateUserMedia(); err == nil {
		t.Fatal("migrateUserMedia over a directory: want error")
	}
	if got, err := os.ReadFile(filepath.Join(mediaDir(), "avatars", "acct", "dir.png")); err != nil || string(got) != "keep me" {
		t.Fatalf("source = %q, %v; want kept", got, err)
	}
	if err := os.Remove(filepath.Join(userMediaDir(), "avatars", "acct", "dir.png")); err != nil {
		t.Fatal(err)
	}
	// Nothing left to move: a second run is a no-op.
	if err := migrateUserMedia(); err != nil {
		t.Fatal(err)
	}
}

func TestStorageClearCacheKeepsAvatarsAndWallpapers(t *testing.T) {
	setupMediaTestEnv(t)

	app := &App{}
	res, err := app.writeAvatarFile(map[string]any{"id": "acct", "data": tinyPNGBase64})
	if err != nil {
		t.Fatal(err)
	}
	url, _ := res.(map[string]any)["url"].(string)
	writeTestFile(t, filepath.Join(mediaDir(), "acct", "inbox", "1", "0.png"), "attachment")
	// One an older version wrote that migrateUserMedia hasn't moved yet.
	legacy := filepath.Join(mediaDir(), "wallpapers", "acct", "old.png")
	writeTestFile(t, legacy, "legacy wallpaper")

	if _, err := app.storageClearCache(); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(mediaDir(), "acct")); !os.IsNotExist(err) {
		t.Fatalf("attachment cache not cleared: %v", err)
	}
	path, err := resolveMediaPath(url[len("/media/"):])
	if err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(path); err != nil {
		t.Fatalf("avatar removed by clear cache: %v", err)
	}
	if _, err := os.Stat(legacy); err != nil {
		t.Fatalf("unmigrated wallpaper removed by clear cache: %v", err)
	}
}

func TestMediaHandlerServesAvatarsAndWallpapersFromUserMediaDir(t *testing.T) {
	setupMediaTestEnv(t)

	writeTestFile(t, filepath.Join(userMediaDir(), "avatars", "acct", "a.png"), "\x89PNG\r\n\x1a\n")
	writeTestFile(t, filepath.Join(userMediaDir(), "wallpapers", "acct", "w.png"), "\x89PNG\r\n\x1a\n")
	// One not moved yet is still served from the cache; the moved copy wins.
	writeTestFile(t, filepath.Join(mediaDir(), "avatars", "acct", "legacy.png"), "\x89PNG\r\n\x1a\n")
	writeTestFile(t, filepath.Join(mediaDir(), "avatars", "acct", "a.png"), "stale")

	handler := mediaHandler()
	for path, status := range map[string]int{
		"/media/avatars/acct/a.png":      http.StatusOK,
		"/media/wallpapers/acct/w.png":   http.StatusOK,
		"/media/avatars/acct/legacy.png": http.StatusOK,
		"/media/avatars/acct/none.png":   http.StatusNotFound,
		"/media/avatars/../secret.png":   http.StatusNotFound,
	} {
		rec := httptest.NewRecorder()
		handler.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, path, nil))
		if rec.Code != status {
			t.Fatalf("GET %s = %d, want %d", path, rec.Code, status)
		}
		if path == "/media/avatars/acct/a.png" && rec.Body.String() == "stale" {
			t.Fatalf("GET %s served the cache copy over the moved one", path)
		}
	}
}
