package meron

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestSystemServerModeTellsFrontendWhichBuildServesIt(t *testing.T) {
	a := &App{ctx: context.Background()}
	got, err := a.invoke(context.Background(), "system.serverMode", nil)
	if err != nil {
		t.Fatal(err)
	}
	if got != serverMode {
		t.Fatalf("got %v, want %v", got, serverMode)
	}
}

func TestWebVersionNeverUpdatesItself(t *testing.T) {
	if !serverMode {
		t.Skip("the desktop app's updates depend on how it was installed")
	}
	if channel := detectChannel(); !channel.Managed || channel.SelfUpdatable() {
		t.Fatalf("got %+v", channel)
	}
}

func TestWebVersionKeepsProfileOfItsOwn(t *testing.T) {
	if !serverMode {
		t.Skip("the desktop app uses the regular profile")
	}
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("XDG_CONFIG_HOME", "")
	t.Setenv("XDG_CACHE_HOME", "")
	t.Setenv("XDG_RUNTIME_DIR", "")
	// Even when started from a dev setup.
	t.Setenv("devserver", "127.0.0.1:34115")

	if got, want := appDirName(), "meron-web"; got != want {
		t.Fatalf("appDirName() = %q, want %q", got, want)
	}
	if got, want := appUniqueID(), "jp.nonbili.meron-web"; got != want {
		t.Fatalf("appUniqueID() = %q, want %q", got, want)
	}
	for _, dir := range []string{appConfigDir(), appCacheDir(), secureMediaDir(), updateCacheDir()} {
		if !pathHasDir(dir, "meron-web") {
			t.Fatalf("%q is outside the web version's profile", dir)
		}
	}
}

func TestWebVersionLeavesAppIconAlone(t *testing.T) {
	if !serverMode {
		t.Skip("the desktop app may recolour its icon")
	}
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("XDG_DATA_HOME", filepath.Join(home, "data"))

	a := &App{ctx: context.Background()}
	a.appIcon.path = filepath.Join(home, "appicon.json")
	if supported, _ := a.appIconGet()["supported"].(bool); supported {
		t.Fatal("the web version offers to recolour the app icon")
	}
	if _, err := a.appIconSet(map[string]any{"custom": true, "colour": "#d0342c"}); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(home, "data")); !os.IsNotExist(err) {
		t.Fatalf("the web version touched the desktop's launcher entry: %v", err)
	}
}

func pathHasDir(path, name string) bool {
	for dir := path; dir != filepath.Dir(dir); dir = filepath.Dir(dir) {
		if filepath.Base(dir) == name {
			return true
		}
	}
	return false
}

func TestWebServerOptionsTrustProxyOrigins(t *testing.T) {
	env := map[string]string{"MERON_WEB_ORIGINS": " https://mail.example.com , ,https://meron.example.org"}
	got := webServerOptions(func(key string) string { return env[key] }).WebSocketOriginPatterns
	if len(got) != 2 || got[0] != "https://mail.example.com" || got[1] != "https://meron.example.org" {
		t.Fatalf("origins = %q", got)
	}
	if got := webServerOptions(func(string) string { return "" }).WebSocketOriginPatterns; len(got) != 0 {
		t.Fatalf("origins without the setting = %q", got)
	}
}

func TestWebVersionKeepsSecretsInFileKeyring(t *testing.T) {
	if !serverMode {
		t.Skip("the desktop app uses the system keychain")
	}
	t.Setenv("MERON_KEYRING", "")
	if got := envValue(sidecarEnv(), "MERON_KEYRING"); got != "file" {
		t.Fatalf("MERON_KEYRING = %q, want file", got)
	}
	t.Setenv("MERON_KEYRING", "off")
	if got := envValue(sidecarEnv(), "MERON_KEYRING"); got != "off" {
		t.Fatalf("MERON_KEYRING = %q, want the one given, off", got)
	}
}

func TestDesktopAppLeavesKeyringChoiceAlone(t *testing.T) {
	if serverMode {
		t.Skip("the web version picks the file keyring")
	}
	t.Setenv("MERON_KEYRING", "")
	if got := envValue(sidecarEnv(), "MERON_KEYRING"); got != "" {
		t.Fatalf("MERON_KEYRING = %q, want unset", got)
	}
}

// envValue returns the last value env gives key, as a started process sees it.
func envValue(env []string, key string) string {
	value := ""
	for _, kv := range env {
		if k, v, ok := strings.Cut(kv, "="); ok && k == key {
			value = v
		}
	}
	return value
}

// desktopProfilesOnly skips a test of server profiles, which only the
// desktop app keeps: the web version is itself a server's.
func desktopProfilesOnly(t *testing.T) {
	t.Helper()
	if serverMode {
		t.Skip("profiles are the desktop app's")
	}
}
