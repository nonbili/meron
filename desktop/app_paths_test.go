package meron

import (
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestAppDirsUseProductionProfileByDefault(t *testing.T) {
	skipInWebVersion(t)
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("XDG_CONFIG_HOME", "")
	t.Setenv("XDG_CACHE_HOME", "")
	t.Setenv("devserver", "")
	t.Setenv("frontenddevserverurl", "")

	var wantConfig, wantCache string
	if runtime.GOOS == "darwin" {
		wantConfig = filepath.Join(home, "Library", "Application Support", "meron")
		wantCache = filepath.Join(home, "Library", "Caches", "meron")
	} else {
		wantConfig = filepath.Join(home, ".config", "meron")
		wantCache = filepath.Join(home, ".cache", "meron")
	}

	if got, want := appDirName(), "meron"; got != want {
		t.Fatalf("appDirName() = %q, want %q", got, want)
	}
	if got, want := appTitle(), "Meron"; got != want {
		t.Fatalf("appTitle() = %q, want %q", got, want)
	}
	if got, want := appUniqueID(), "jp.nonbili.meron"; got != want {
		t.Fatalf("appUniqueID() = %q, want %q", got, want)
	}
	if got, want := appConfigDir(), wantConfig; got != want {
		t.Fatalf("appConfigDir() = %q, want %q", got, want)
	}
	if got, want := appCacheDir(), wantCache; got != want {
		t.Fatalf("appCacheDir() = %q, want %q", got, want)
	}
}

func TestAppDirsUseDevProfileForWailsDev(t *testing.T) {
	skipInWebVersion(t)
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("XDG_CONFIG_HOME", "")
	t.Setenv("XDG_CACHE_HOME", "")
	t.Setenv("devserver", "127.0.0.1:34115")
	t.Setenv("frontenddevserverurl", "")

	var wantConfig, wantCache string
	if runtime.GOOS == "darwin" {
		wantConfig = filepath.Join(home, "Library", "Application Support", "meron-dev")
		wantCache = filepath.Join(home, "Library", "Caches", "meron-dev")
	} else {
		wantConfig = filepath.Join(home, ".config", "meron-dev")
		wantCache = filepath.Join(home, ".cache", "meron-dev")
	}

	if got, want := appDirName(), "meron-dev"; got != want {
		t.Fatalf("appDirName() = %q, want %q", got, want)
	}
	if got, want := appTitle(), "Meron-dev"; got != want {
		t.Fatalf("appTitle() = %q, want %q", got, want)
	}
	if got, want := appUniqueID(), "jp.nonbili.meron-dev"; got != want {
		t.Fatalf("appUniqueID() = %q, want %q", got, want)
	}
	if got, want := appConfigDir(), wantConfig; got != want {
		t.Fatalf("appConfigDir() = %q, want %q", got, want)
	}
	if got, want := appCacheDir(), wantCache; got != want {
		t.Fatalf("appCacheDir() = %q, want %q", got, want)
	}
}

func TestAppDirsRespectXDGBaseDirs(t *testing.T) {
	skipInWebVersion(t)
	if runtime.GOOS == "darwin" {
		t.Skip("XDG base directories are not respected on macOS (os.UserConfigDir uses ~/Library/Application Support)")
	}

	configHome := t.TempDir()
	cacheHome := t.TempDir()
	t.Setenv("XDG_CONFIG_HOME", configHome)
	t.Setenv("XDG_CACHE_HOME", cacheHome)
	t.Setenv("devserver", "")
	t.Setenv("frontenddevserverurl", "http://127.0.0.1:5178")

	configHomeReal, err := filepath.EvalSymlinks(configHome)
	if err != nil {
		configHomeReal = configHome
	}
	cacheHomeReal, err := filepath.EvalSymlinks(cacheHome)
	if err != nil {
		cacheHomeReal = cacheHome
	}

	gotConfig := appConfigDir()
	gotConfigReal, err := filepath.EvalSymlinks(gotConfig)
	if err != nil {
		gotConfigReal = gotConfig
	}

	gotCache := appCacheDir()
	gotCacheReal, err := filepath.EvalSymlinks(gotCache)
	if err != nil {
		gotCacheReal = gotCache
	}

	if got, want := gotConfigReal, filepath.Join(configHomeReal, "meron-dev"); got != want {
		t.Fatalf("appConfigDir() = %q, want %q", got, want)
	}
	if got, want := gotCacheReal, filepath.Join(cacheHomeReal, "meron-dev"); got != want {
		t.Fatalf("appCacheDir() = %q, want %q", got, want)
	}
}

func TestSidecarEnvUsesProfileDirs(t *testing.T) {
	skipInWebVersion(t)
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("XDG_CONFIG_HOME", "")
	t.Setenv("XDG_CACHE_HOME", "")
	t.Setenv("devserver", "127.0.0.1:34115")
	t.Setenv("frontenddevserverurl", "")

	var wantConfig, wantCache string
	if runtime.GOOS == "darwin" {
		wantConfig = filepath.Join(home, "Library", "Application Support", "meron-dev")
		wantCache = filepath.Join(home, "Library", "Caches", "meron-dev")
	} else {
		wantConfig = filepath.Join(home, ".config", "meron-dev")
		wantCache = filepath.Join(home, ".cache", "meron-dev")
	}

	env := sidecarEnv()
	assertEnvContains(t, env, "MERON_CORE_DB="+filepath.Join(wantConfig, "meron.db"))
	assertEnvContains(t, env, "MERON_MEDIA_DIR="+filepath.Join(wantCache, "attachments"))
}

func assertEnvContains(t *testing.T, env []string, want string) {
	t.Helper()
	var matches []string
	for _, entry := range env {
		if entry == want {
			return
		}
		if strings.HasPrefix(entry, strings.SplitN(want, "=", 2)[0]+"=") {
			matches = append(matches, entry)
		}
	}
	t.Fatalf("env missing %q; matching keys: %v", want, matches)
}

// skipInWebVersion skips tests of the desktop app's profiles, which the web
// version never uses.
func skipInWebVersion(t *testing.T) {
	t.Helper()
	if serverMode {
		t.Skip("the web version has a profile of its own")
	}
}

// The directory above may be anybody's.
func TestDotEnvAboveSetsOnlyTheTelegramID(t *testing.T) {
	for _, key := range []string{"MERON_TELEGRAM_API_ID", "MERON_CORE_SERVER", "MERON_TEST_OWN"} {
		t.Setenv(key, "")
	}
	above := t.TempDir()
	dir := filepath.Join(above, "desktop")
	if err := os.Mkdir(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	for path, text := range map[string]string{
		filepath.Join(above, ".env.local"): "MERON_CORE_SERVER=/elsewhere\nexport MERON_TELEGRAM_API_ID='123'\n",
		filepath.Join(dir, ".env.local"):   "MERON_TEST_OWN=yes\n",
	} {
		if err := os.WriteFile(path, []byte(text), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	t.Chdir(dir)
	loadDotEnvLocal()
	for key, want := range map[string]string{
		"MERON_TELEGRAM_API_ID": "123", "MERON_CORE_SERVER": "", "MERON_TEST_OWN": "yes",
	} {
		if got := os.Getenv(key); got != want {
			t.Errorf("%s = %q, want %q", key, got, want)
		}
	}
}
