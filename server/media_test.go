package main

import (
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestMediaPathStaysInTheUsersFolder(t *testing.T) {
	profile := "/data/users/u"
	for key, want := range map[string][2]string{
		"acc/3.png":             {profile, "worker/media/acc/3.png"},
		"e2ee/acc/3.png":        {profile, "worker/secure-media/acc/3.png"},
		"outgoing/x.pdf":        {profile, "outgoing/x.pdf"},
		"../../other/meron.db":  {profile, "worker/media/other/meron.db"},
		"e2ee/../../meron.db":   {profile, "worker/secure-media/meron.db"},
		"outgoing/../user.json": {profile, "outgoing/user.json"},
	} {
		root, rel, ok := mediaPath(profile, key)
		if !ok || root != want[0] || rel != want[1] {
			t.Errorf("%q: %q %q %v, want %q", key, root, rel, ok, want)
		}
	}
	for _, key := range []string{"", "acc/", "..", "e2ee/", "outgoing/..", "a\x00b"} {
		if root, rel, ok := mediaPath(profile, key); ok {
			t.Errorf("%q: %q %q, want refused", key, root, rel)
		}
	}
}

func TestDownloadName(t *testing.T) {
	for name, want := range map[string]string{
		"plan.pdf":             "plan.pdf",
		"../../etc/passwd":     "passwd",
		`C:\Users\x\a.txt`:     "a.txt",
		"a\r\nX-Evil: 1\".txt": "aX-Evil: 1.txt",
		"":                     "attachment",
		"..":                   "attachment",
		"foo/..":               "attachment",
	} {
		if got := downloadName(name); got != want {
			t.Errorf("%q: %q, want %q", name, got, want)
		}
	}
}

// A signed-in user gets their own files, hardened as desktop serves them,
// and a download under the name asked for; no one else's, and nothing
// signed out.
func TestMediaServesTheUsersFiles(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	profile := cacheDir(g.cfg.Cache, g.userID("user1@mail.localhost"))
	write := func(rel, body string) {
		t.Helper()
		path := filepath.Join(profile, rel)
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	write("worker/media/acc/1.png", "png bytes")
	write("worker/media/acc/2.html", "<script>alert(1)</script>")
	other := cacheDir(g.cfg.Cache, g.userID("user2@mail.localhost"))
	if err := os.MkdirAll(filepath.Join(other, workerFolder, "media"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(other, workerFolder, "media", "secret.png"), []byte("theirs"), 0o600); err != nil {
		t.Fatal(err)
	}

	get := func(client *http.Client, path string) (*http.Response, string) {
		t.Helper()
		response, err := client.Get(g.server.URL + path)
		if err != nil {
			t.Fatal(err)
		}
		body, _ := io.ReadAll(response.Body)
		_ = response.Body.Close()
		return response, string(body)
	}

	response, body := get(client, "/media/acc/1.png")
	if response.StatusCode != http.StatusOK || body != "png bytes" || response.Header.Get("Content-Type") != "image/png" ||
		!strings.HasPrefix(response.Header.Get("Content-Security-Policy"), "sandbox") {
		t.Fatalf("image: %d %q %v", response.StatusCode, body, response.Header)
	}
	if response, _ := get(client, "/media/acc/2.html"); response.Header.Get("Content-Type") != "application/octet-stream" {
		t.Fatalf("html served as %q", response.Header.Get("Content-Type"))
	}
	response, _ = get(client, "/media/acc/1.png?download=swatch.png")
	if got := response.Header.Get("Content-Disposition"); got != `attachment; filename=swatch.png` {
		t.Fatalf("download: %q", got)
	}
	for _, path := range []string{"/media/secret.png", "/media/../" + filepath.Base(other) + "/media/secret.png", "/media/acc/", "/media/acc/9.png"} {
		if response, body := get(client, path); response.StatusCode == http.StatusOK {
			t.Errorf("%s: %d %q", path, response.StatusCode, body)
		}
	}
	if response, _ := get(g.client(), "/media/acc/1.png"); response.StatusCode != http.StatusUnauthorized {
		t.Errorf("signed out: %d", response.StatusCode)
	}
	// A symlink in the user's folder leads nowhere outside it.
	if err := os.Symlink(filepath.Join(other, workerFolder, "media", "secret.png"), filepath.Join(profile, workerFolder, "media", "acc", "link.png")); err != nil {
		t.Fatal(err)
	}
	if response, body := get(client, "/media/acc/link.png"); response.StatusCode == http.StatusOK {
		t.Errorf("symlink out: %d %q", response.StatusCode, body)
	}
	// Another site's link carries the cookie but gets nothing.
	request, _ := http.NewRequest("GET", g.server.URL+"/media/acc/1.png?download=update.dmg", nil)
	request.Header.Set("Sec-Fetch-Site", "cross-site")
	response, err := client.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	_ = response.Body.Close()
	if response.StatusCode != http.StatusForbidden {
		t.Errorf("cross-site: %d", response.StatusCode)
	}
}
