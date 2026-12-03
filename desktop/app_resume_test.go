package main

import (
	"bytes"
	"log"
	"strings"
	"testing"
)

// One return from sleep reports itself several times on macOS (wake, displays,
// unlock); only the first of the burst reconnects the accounts.
func TestOnSystemResumedCollapsesABurst(t *testing.T) {
	lastSystemResume.Store(0)
	t.Cleanup(func() { lastSystemResume.Store(0) })

	var out bytes.Buffer
	a := &App{logger: log.New(&out, "", 0)}
	a.onSystemResumed()
	a.onSystemResumed()
	a.onSystemResumed()
	if got := strings.Count(out.String(), "resume: system woke"); got != 1 {
		t.Fatalf("resumes kicked = %d, want 1; log:\n%s", got, out.String())
	}

	// A resume after the burst window has passed counts again.
	lastSystemResume.Store(lastSystemResume.Load() - int64(resumeBurstWindow) - 1)
	a.onSystemResumed()
	if got := strings.Count(out.String(), "resume: system woke"); got != 2 {
		t.Fatalf("resumes kicked = %d, want 2; log:\n%s", got, out.String())
	}
}
