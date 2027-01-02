package meron

import (
	"strings"
	"testing"
	"testing/fstest"
)

func TestMailFrameScriptIsLetInByHash(t *testing.T) {
	built := fstest.MapFS{"frontend/dist/mail-frame.sha256": {Data: []byte("sha256-abc=")}}
	const policy = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'"
	if got := withMailFrameScript(policy, built); !strings.Contains(got, "; script-src 'self' 'sha256-abc='; ") {
		t.Errorf("built: %s", got)
	}
	if got := withMailFrameScript(policy, fstest.MapFS{}); got != policy {
		t.Errorf("not built: %s", got)
	}
	// A hash would turn 'unsafe-inline' off, which Vite needs.
	const dev = "default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'"
	if got := withMailFrameScript(dev, built); got != dev {
		t.Errorf("dev: %s", got)
	}
}
