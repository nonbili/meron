package meron

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"testing/fstest"
)

var testPage = fstest.MapFS{"index.html": {Data: []byte("<!doctype html><html><head><title>Meron</title></head><body></body></html>")}}

func servePage(t *testing.T, target string) string {
	t.Helper()
	rec := httptest.NewRecorder()
	desktopAssetHandlerWithAssets(testPage).ServeHTTP(rec, httptest.NewRequest(http.MethodGet, target, nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("%s: %d", target, rec.Code)
	}
	if rec.Header().Get("Cache-Control") != "no-store" {
		t.Fatalf("%s may be kept: %v", target, rec.Header())
	}
	return rec.Body.String()
}

// Every window's page names the profile it opens on, the server's while
// one is open.
func TestThePageNamesItsProfile(t *testing.T) {
	desktopProfilesOnly(t)
	isolatedMedia(t)
	if page := servePage(t, "/"); !strings.Contains(page, `<head><meta name="meron-profile" content="local"><title>`) {
		t.Fatalf("page: %s", page)
	}
	f := newFakeMeronServer(t)
	_, s := openTestServerSession(t, f)
	for _, target := range []string{"/", "/index.html", "/?threadWindow=abc"} {
		if page := servePage(t, target); !strings.Contains(page, `content="`+s.profile.ID+`"`) {
			t.Fatalf("%s: %s", target, page)
		}
	}
	// As WebKitGTK asks for it on a reload.
	reload := httptest.NewRequest(http.MethodGet, "/", nil)
	reload.URL.Path = ""
	rec := httptest.NewRecorder()
	desktopAssetHandlerWithAssets(testPage).ServeHTTP(rec, reload)
	if !strings.Contains(rec.Body.String(), `content="`+s.profile.ID+`"`) {
		t.Fatalf("reloaded: %d %s", rec.Code, rec.Body.String())
	}
	s.signedOut()
	if page := servePage(t, "/"); !strings.Contains(page, `content="local"`) {
		t.Fatalf("after sign-out: %s", page)
	}
}

func storageRequest(t *testing.T, method, profile, body string, header bool) *httptest.ResponseRecorder {
	t.Helper()
	req := httptest.NewRequest(method, profileStoragePath+"?profile="+profile, strings.NewReader(body))
	if header {
		req.Header.Set("X-Meron-Request", "1")
	}
	rec := httptest.NewRecorder()
	desktopAssetHandlerWithAssets(testPage).ServeHTTP(rec, req)
	return rec
}

// A profile's storage is kept while another's is open, for the page only.
func TestAProfilesStorageIsKeptForIt(t *testing.T) {
	desktopProfilesOnly(t)
	isolatedMedia(t)
	if rec := storageRequest(t, http.MethodGet, "local", "", true); rec.Code != http.StatusOK || strings.TrimSpace(rec.Body.String()) != `{"items":{}}` {
		t.Fatalf("nothing kept: %d %s", rec.Code, rec.Body.String())
	}
	if rec := storageRequest(t, http.MethodPut, "local", `{"items":{"meron.tabs":"[\"inbox\"]"}}`, true); rec.Code != http.StatusNoContent {
		t.Fatalf("keep: %d %s", rec.Code, rec.Body.String())
	}
	if rec := storageRequest(t, http.MethodGet, "local", "", true); !strings.Contains(rec.Body.String(), `"meron.tabs":"[\"inbox\"]"`) {
		t.Fatalf("kept: %s", rec.Body.String())
	}
	path, _ := profileStorageFile("local")
	if info, err := os.Stat(path); err != nil || (os.PathSeparator == '/' && info.Mode().Perm() != 0o600) {
		t.Fatalf("file: %v %v", info, err)
	}
	// Not for a form, nor for a path out of the folder.
	if rec := storageRequest(t, http.MethodGet, "local", "", false); rec.Code != http.StatusForbidden {
		t.Fatalf("without the header: %d", rec.Code)
	}
	for _, bad := range []string{"", "..%2Fservers", "server-xyz", "SERVER-0123456789abcdef"} {
		if rec := storageRequest(t, http.MethodGet, bad, "", true); rec.Code != http.StatusBadRequest {
			t.Fatalf("%q: %d", bad, rec.Code)
		}
	}
	if rec := storageRequest(t, http.MethodPut, "local", `{"items":{"a":1}}`, true); rec.Code != http.StatusBadRequest {
		t.Fatalf("not strings: %d", rec.Code)
	}
	// Unreadable: kept aside, and the profile opens on none.
	if err := os.WriteFile(path, []byte("{not json"), 0o600); err != nil {
		t.Fatal(err)
	}
	if rec := storageRequest(t, http.MethodGet, "local", "", true); rec.Code != http.StatusOK || strings.TrimSpace(rec.Body.String()) != `{"items":{}}` {
		t.Fatalf("unreadable: %d %s", rec.Code, rec.Body.String())
	}
	if data, err := os.ReadFile(path + ".bad"); err != nil || string(data) != "{not json" {
		t.Fatalf("not kept aside: %q %v", data, err)
	}
	if rec := storageRequest(t, http.MethodPut, "local", `{"items":{"a":"b"}}`, true); rec.Code != http.StatusNoContent {
		t.Fatalf("keep: %d", rec.Code)
	}
	removeProfileStorage("local")
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("still kept: %v", err)
	}
}

func openPage(t *testing.T, query string) map[string]any {
	t.Helper()
	req := httptest.NewRequest(http.MethodGet, profilePagePath+"?"+query, nil)
	req.Header.Set("X-Meron-Request", "1")
	rec := httptest.NewRecorder()
	desktopAssetHandlerWithAssets(testPage).ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("open: %d", rec.Code)
	}
	var answer map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &answer); err != nil {
		t.Fatal(err)
	}
	return answer
}

// The page opening is told its profile, and once that a server signed
// this app out.
func TestThePageIsToldOfASignOutOnce(t *testing.T) {
	f := newFakeMeronServer(t)
	_, s := openTestServerSession(t, f)
	if m := openPage(t, "main=1&profile="+s.profile.ID); m["kind"] != "server" || m["id"] != s.profile.ID || m["name"] != "Studio mail" || m["notice"] != nil {
		t.Fatalf("on the server: %v", m)
	}
	s.signedOut()
	// A thread window opening lets nothing go: the main page may run still.
	if m := openPage(t, "profile="+s.profile.ID); m["kind"] != "local" || m["notice"] != nil || currentServerSession() != s {
		t.Fatalf("a thread window: %v", m)
	}
	// The main page, loaded as it ended, loads again: the notice waits.
	if m := openPage(t, "main=1&profile="+s.profile.ID); m["kind"] != "local" || m["notice"] != nil || currentServerSession() != nil {
		t.Fatalf("the stale page: %v", m)
	}
	m := openPage(t, "main=1&profile=local")
	notice, _ := m["notice"].(map[string]any)
	if m["kind"] != "local" || notice["kind"] != "signed_out" || notice["server"] != "Studio mail" {
		t.Fatalf("after sign-out: %v", m)
	}
	if again := openPage(t, "main=1&profile=local"); again["notice"] != nil {
		t.Fatalf("told again: %v", again)
	}
	req := httptest.NewRequest(http.MethodGet, profilePagePath, nil)
	rec := httptest.NewRecorder()
	desktopAssetHandlerWithAssets(testPage).ServeHTTP(rec, req)
	if rec.Code != http.StatusForbidden {
		t.Fatalf("without the header: %d", rec.Code)
	}
}
