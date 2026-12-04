package meron

import (
	"bytes"
	"log"
	"strings"
	"testing"
	"time"
)

// One return from sleep reports itself several times on macOS (wake, displays,
// unlock); only the first of the burst reconnects the accounts.
func TestOnSystemResumedCollapsesABurst(t *testing.T) {
	var out bytes.Buffer
	a := &App{logger: log.New(&out, "", 0)}
	a.onSystemResumed()
	a.onSystemResumed()
	a.onSystemResumed()
	if got := strings.Count(out.String(), "resume: system woke"); got != 1 {
		t.Fatalf("resumes kicked = %d, want 1; log:\n%s", got, out.String())
	}

	// A resume after the burst window has passed counts again.
	a.lastSystemResume.Store(a.lastSystemResume.Load() - int64(resumeBurstWindow) - 1)
	a.onSystemResumed()
	if got := strings.Count(out.String(), "resume: system woke"); got != 2 {
		t.Fatalf("resumes kicked = %d, want 2; log:\n%s", got, out.String())
	}
}

// If the clock moved backwards since the last resume, the next one still
// kicks instead of waiting for the clock to catch up.
func TestOnSystemResumedAfterClockMovedBack(t *testing.T) {
	var out bytes.Buffer
	a := &App{logger: log.New(&out, "", 0)}
	a.lastSystemResume.Store(time.Now().Add(time.Hour).UnixNano())
	a.onSystemResumed()
	if got := strings.Count(out.String(), "resume: system woke"); got != 1 {
		t.Fatalf("resumes kicked = %d, want 1; log:\n%s", got, out.String())
	}
}

// A new sleep starting ends the burst: the wake after it reconnects even when
// the previous resume was just now, since sockets can die in this sleep too.
func TestOnSystemResumedAfterANewSuspend(t *testing.T) {
	var out bytes.Buffer
	a := &App{logger: log.New(&out, "", 0)}
	a.onSystemResumed()
	a.onSystemSuspending()
	a.onSystemResumed()
	if got := strings.Count(out.String(), "resume: system woke"); got != 2 {
		t.Fatalf("resumes kicked = %d, want 2; log:\n%s", got, out.String())
	}
}
