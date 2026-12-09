package meron

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestJSONHelpersCoerceExpectedTypes(t *testing.T) {
	if got := jsonString("value"); got != "value" {
		t.Fatalf("jsonString string = %q", got)
	}
	if got := jsonString(12); got != "" {
		t.Fatalf("jsonString non-string = %q, want empty", got)
	}

	if got := jsonBool(true); got != true {
		t.Fatalf("jsonBool true = %v", got)
	}
	if got := jsonBool("true"); got != false {
		t.Fatalf("jsonBool non-bool = %v, want false", got)
	}

	tests := []struct {
		value any
		want  int64
	}{
		{float64(42.9), 42},
		{json.Number("43"), 43},
		{int64(44), 44},
		{"45", 0},
		{json.Number("not-a-number"), 0},
	}
	for _, tt := range tests {
		if got := jsonNumber(tt.value); got != tt.want {
			t.Fatalf("jsonNumber(%#v) = %d, want %d", tt.value, got, tt.want)
		}
	}
}

// The App Store build ships the sidecar at Meron.app/Contents/MacOS/meron-core
// and relies on this lookup to find it: the sandbox forbids exec'ing the copy
// the other builds extract to the cache dir.
func TestBundledSidecarPathIn(t *testing.T) {
	dir := t.TempDir()
	if got := bundledSidecarPathIn(dir); got != "" {
		t.Fatalf("empty dir = %q, want no sidecar", got)
	}

	// A directory of that name is not a sidecar.
	path := filepath.Join(dir, sidecarBinaryName)
	if err := os.Mkdir(path, 0o755); err != nil {
		t.Fatal(err)
	}
	if got := bundledSidecarPathIn(dir); got != "" {
		t.Fatalf("directory = %q, want no sidecar", got)
	}

	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, nil, 0o755); err != nil {
		t.Fatal(err)
	}
	if got := bundledSidecarPathIn(dir); got != path {
		t.Fatalf("bundledSidecarPathIn = %q, want %q", got, path)
	}
}

func TestSidecarErrorMessage(t *testing.T) {
	if got := sidecarErrorMessage(map[string]any{"message": "bad credentials"}); got != "bad credentials" {
		t.Fatalf("sidecarErrorMessage message = %q", got)
	}
	if got := sidecarErrorMessage(map[string]any{"code": "NO"}); got != `{"code":"NO"}` {
		t.Fatalf("sidecarErrorMessage map = %q", got)
	}
	if got := sidecarErrorMessage("plain"); got != "plain" {
		t.Fatalf("sidecarErrorMessage string = %q", got)
	}
	if got := sidecarErrorMessage(12); got != "12" {
		t.Fatalf("sidecarErrorMessage int = %q", got)
	}
}

func TestSidecarCallTimeouts(t *testing.T) {
	tests := map[string]time.Duration{
		"account.list":            5 * time.Second,
		"app.prefsGet":            5 * time.Second,
		"rss.thread":              5 * time.Second,
		"tasks.lists":             5 * time.Second,
		"tasks.items":             5 * time.Second,
		"account.connect":         45 * time.Second,
		"messages.delete":         30 * time.Second,
		"messages.setTags":        30 * time.Second,
		"folders.list":            30 * time.Second,
		"backup.export":           30 * time.Second,
		"unknown.sidecarCall":     30 * time.Second,
		"messages.emptyFolder":    time.Minute,
		"account.autodiscover":    time.Minute,
		"messages.move":           2 * time.Minute,
		"eml.read":                2 * time.Minute,
		"send":                    30 * time.Second,
		"sync.status":             5 * time.Second,
		"sync.get_choices":        5 * time.Second,
		"sync.enable":             2 * time.Minute,
		"sync.disable":            2 * time.Minute,
		"sync.join":               2 * time.Minute,
		"sync.now":                2 * time.Minute,
		"sync.remove_device":      2 * time.Minute,
		"sync.invite":             30 * time.Second,
		"sync.devices":            30 * time.Second,
		"sync.set_choices":        30 * time.Second,
		"sync.accounts_directory": 30 * time.Second,
	}
	for method, want := range tests {
		if got := sidecarCallTimeout(method); got != want {
			t.Fatalf("sidecarCallTimeout(%q) = %s, want %s", method, got, want)
		}
	}
}

func TestSidecarAwaitsAnswerOnlyForSends(t *testing.T) {
	for method, want := range map[string]bool{
		"send":           true,
		"invite.respond": true,
		"save_draft":     false,
		"messages.move":  false,
		"account.list":   false,
	} {
		if got := sidecarAwaitsAnswer(method); got != want {
			t.Fatalf("sidecarAwaitsAnswer(%q) = %v, want %v", method, got, want)
		}
	}
}

func TestFileExists(t *testing.T) {
	if fileExists("") {
		t.Fatal("fileExists(\"\") = true")
	}
	path := t.TempDir() + "/file.txt"
	if fileExists(path) {
		t.Fatal("fileExists before create = true")
	}
	if err := os.WriteFile(path, []byte("x"), 0644); err != nil {
		t.Fatal(err)
	}
	if !fileExists(path) {
		t.Fatal("fileExists after create = false")
	}
}

func TestOAuthConfigIgnoresEnvironmentOverrides(t *testing.T) {
	t.Setenv("MERON_GOOGLE_CLIENT_ID", "google-id")
	t.Setenv("MERON_GOOGLE_CLIENT_SECRET", "google-secret")
	t.Setenv("MERON_OUTLOOK_CLIENT_ID", "outlook-id")

	if got := googleClientID(); got == "" || got == "google-id" {
		t.Fatalf("googleClientID = %q, want baked id", got)
	}
	if got := googleClientSecret(); got == "" || got == "google-secret" {
		t.Fatalf("googleClientSecret = %q, want baked secret", got)
	}
	if !gmailOAuthConfigured() {
		t.Fatal("gmailOAuthConfigured = false with baked credentials")
	}
	if got := outlookClientID(); got == "" || got == "outlook-id" {
		t.Fatalf("outlookClientID = %q, want baked id", got)
	}
	if !outlookOAuthConfigured() {
		t.Fatal("outlookOAuthConfigured = false with baked client id")
	}
}

func TestOutlookOAuthConfiguredFalseWithoutClientID(t *testing.T) {
	t.Setenv("MERON_OUTLOOK_CLIENT_ID", "")

	old := outlookClientIDObf
	outlookClientIDObf = ""
	t.Cleanup(func() {
		outlookClientIDObf = old
	})

	if got := outlookClientID(); got != "" {
		t.Fatalf("outlookClientID = %q, want empty", got)
	}
	if outlookOAuthConfigured() {
		t.Fatal("outlookOAuthConfigured = true, want false")
	}
}

func TestOutlookOAuthConfiguredFromBakedClientID(t *testing.T) {
	t.Setenv("MERON_OUTLOOK_CLIENT_ID", "")

	old := outlookClientIDObf
	t.Cleanup(func() {
		outlookClientIDObf = old
	})

	if got := outlookClientID(); got == "" {
		t.Fatal("outlookClientID = empty with baked client id")
	}
	if !outlookOAuthConfigured() {
		t.Fatal("outlookOAuthConfigured = false with baked client id")
	}
}
