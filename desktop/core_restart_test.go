package meron

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"
)

func TestCoreIsRestartedAfterItDies(t *testing.T) {
	oldEmit, oldStart, oldDelays := coreRestartEmit, coreRestartStart, coreRestartDelays
	t.Cleanup(func() { coreRestartEmit, coreRestartStart, coreRestartDelays = oldEmit, oldStart, oldDelays })
	events := make(chan string, 8)
	coreRestartEmit = func(_ context.Context, name string, _ ...any) { events <- name }
	coreRestartDelays = []time.Duration{time.Millisecond}
	app := &App{ctx: context.Background()}
	starts := make(chan int, 8)
	tries := 0
	coreRestartStart = func(*App) error {
		tries++
		starts <- tries
		if tries == 1 {
			return errors.New("no such file")
		}
		return nil
	}

	app.coreRestart.exited(app)()
	if got := <-events; got != "core.down" || !app.coreRestart.down.Load() {
		t.Fatalf("event %q, down %v", got, app.coreRestart.down.Load())
	}
	// A start that fails is tried again.
	for want := 1; want <= 2; want++ {
		select {
		case got := <-starts:
			if got != want {
				t.Fatalf("start %d, want %d", got, want)
			}
		case <-time.After(2 * time.Second):
			t.Fatalf("start %d never came", want)
		}
	}
	app.coreRestart.recovered(app)
	if got := <-events; got != "core.recovered" || app.coreRestart.down.Load() {
		t.Fatalf("event %q, down %v", got, app.coreRestart.down.Load())
	}
	// Quitting: the core goes, and stays gone.
	app.coreRestart.stop()
	app.coreRestart.exited(app)()
	select {
	case <-starts:
		t.Fatal("restarted while quitting")
	case <-time.After(30 * time.Millisecond):
	}
}

// One answer past any buffer size must not end the loop: every later call
// would then time out.
func TestReadLoopTakesAnswersOfAnySize(t *testing.T) {
	s := &Sidecar{started: true, pending: map[uint64]chan sidecarResponse{}}
	big, after := make(chan sidecarResponse, 1), make(chan sidecarResponse, 1)
	s.pending[1], s.pending[2] = big, after
	size := 17 * 1024 * 1024
	s.readLoop(t.Context(), strings.NewReader(`{"id":1,"result":"`+strings.Repeat("a", size)+`"}`+"\n"+`{"id":2,"result":"ok"}`+"\n"), 0)
	if got, _ := (<-big).Result.(string); len(got) != size {
		t.Fatalf("big answer has %d bytes", len(got))
	}
	if got := (<-after).Result; got != "ok" {
		t.Fatalf("next answer: %v", got)
	}
}

func TestCoreThatCannotOpenTheMailEndsTheWait(t *testing.T) {
	oldEmit := coreRestartEmit
	t.Cleanup(func() { coreRestartEmit = oldEmit })
	events := make(chan string, 4)
	coreRestartEmit = func(_ context.Context, name string, _ ...any) { events <- name }
	app := &App{ctx: context.Background()}
	app.coreRestart.down.Store(true)
	app.handleSidecarEvent("core.fatal", map[string]any{"message": "store lock: held"})
	if got := <-events; got != "core.recovered" || app.coreRestart.down.Load() {
		t.Fatalf("event %q, down %v", got, app.coreRestart.down.Load())
	}
}
