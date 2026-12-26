package meron

import (
	"fmt"
	"os"
	"path/filepath"
	"testing"
)

// TestMain gives the tests a home of their own. macOS and Windows ignore the
// XDG variables single tests set, so without this they write into, and clean
// up, the real profile of whoever runs them.
func TestMain(m *testing.M) {
	os.Exit(runInTempHome(m))
}

func runInTempHome(m *testing.M) int {
	// The integration tests' docker finds its server through this.
	if home, err := os.UserHomeDir(); err == nil && os.Getenv("DOCKER_CONFIG") == "" {
		_ = os.Setenv("DOCKER_CONFIG", filepath.Join(home, ".docker"))
	}
	dir, err := os.MkdirTemp("", "meron-test-home-")
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	defer func() { _ = os.RemoveAll(dir) }()
	setTestHome(dir, func(name, value string) { _ = os.Setenv(name, value) })
	return m.Run()
}

// useTempHome gives one test a home that no other test has written to.
func useTempHome(t *testing.T) {
	t.Helper()
	setTestHome(t.TempDir(), t.Setenv)
}

func setTestHome(dir string, setenv func(name, value string)) {
	setenv("HOME", dir)
	setenv("USERPROFILE", dir)
	setenv("AppData", filepath.Join(dir, "AppData", "Roaming"))
	setenv("LocalAppData", filepath.Join(dir, "AppData", "Local"))
	setenv("XDG_CONFIG_HOME", filepath.Join(dir, ".config"))
	setenv("XDG_CACHE_HOME", filepath.Join(dir, ".cache"))
}
