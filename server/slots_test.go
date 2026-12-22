package main

import (
	"context"
	"encoding/json"
	"errors"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

// hungPool runs workers that start and then answer nothing, nor exit when
// their stdin closes: as with a mail server that never answers.
func hungPool(t *testing.T, workers int) *Pool {
	t.Helper()
	return scriptPool(t, workers, "")
}

// scriptPool is hungPool with workers that also run says once started.
func scriptPool(t *testing.T, workers int, says string) *Pool {
	t.Helper()
	users, cfg := testUsers(t)
	cfg.Cache = t.TempDir()
	cfg.MaxWorkers = workers
	cfg.WorkerIdle = time.Hour
	cfg.NoWorkerSandbox = true
	cfg.Core = filepath.Join(t.TempDir(), "core")
	script := "#!/bin/sh\nread x\necho '{\"event\":\"ready\"}'\n" + says + "\nexec sleep 60\n"
	if err := os.WriteFile(cfg.Core, []byte(script), 0o700); err != nil {
		t.Fatal(err)
	}
	p := newPool(cfg, users.keys, newHub())
	p.turn, p.grace = 500*time.Millisecond, 200*time.Millisecond
	t.Cleanup(func() {
		p.mu.Lock()
		p.closed = true
		p.mu.Unlock()
		// Again until none is left: one that waited starts as another ends.
		waitFor(t, "the workers to end", func() bool {
			p.mu.Lock()
			live := slices.Collect(maps.Values(p.live))
			p.mu.Unlock()
			for _, w := range live {
				w.mu.Lock()
				if w.process != nil {
					_ = w.process.Kill()
				}
				w.mu.Unlock()
			}
			return len(live) == 0
		})
		p.all.Wait()
	})
	return p
}

func hungCall(p *Pool, user, method string) chan error {
	done := make(chan error, 1)
	go func() {
		s := &Session{User: strings.Repeat(user, 32), ended: make(chan struct{})}
		_, err := p.Call(context.Background(), s, method, json.RawMessage("{}"))
		done <- err
	}()
	return done
}

func hasWorker(p *Pool, user string) bool {
	p.mu.Lock()
	w := p.live[strings.Repeat(user, 32)]
	p.mu.Unlock()
	if w == nil {
		return false
	}
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.inflight > 0
}

// Requests that never end hold no slot past their turn while another user
// waits, even with a worker that won't exit.
func TestHungWorkersMakeRoom(t *testing.T) {
	p := hungPool(t, 1)
	first := hungCall(p, "a", "mail.search")
	waitFor(t, "the first worker", func() bool { return hasWorker(p, "a") })
	hungCall(p, "b", "mail.search")
	waitFor(t, "the second user's worker", func() bool { return hasWorker(p, "b") })
	if err := <-first; !errors.Is(err, errWorkerGone) {
		t.Fatalf("the hung request: %v", err)
	}
}

// With no one waiting, a long request goes on. One delivering a message goes
// on even then.
func TestDeliveringWorkersStay(t *testing.T) {
	p := hungPool(t, 2)
	// The delivery first: longest at work, it would be the one to go.
	sending := hungCall(p, "b", "mail.send")
	waitFor(t, "the delivery", func() bool { return hasWorker(p, "b") })
	reading := hungCall(p, "a", "mail.search")
	waitFor(t, "the reader", func() bool { return hasWorker(p, "a") })
	time.Sleep(3 * p.turn)
	if !hasWorker(p, "a") || !hasWorker(p, "b") {
		t.Fatal("a worker was closed with no one waiting")
	}
	hungCall(p, "c", "mail.search")
	waitFor(t, "the third user's worker", func() bool { return hasWorker(p, "c") })
	if err := <-reading; !errors.Is(err, errWorkerGone) {
		t.Fatalf("the hung request: %v", err)
	}
	select {
	case err := <-sending:
		t.Fatalf("the delivery was cut short: %v", err)
	default:
	}
	p.mu.Lock()
	w := p.live[strings.Repeat("b", 32)]
	p.mu.Unlock()
	if w == nil || w.isClosing() {
		t.Fatal("the delivering worker was closed")
	}
}

// A worker closed while a rule forwards a message isn't killed early.
func TestForwardingWorkersAreNotKilledEarly(t *testing.T) {
	forward := func(active string) string {
		return `echo '{"event":"worker.forwarding","detail":{"active":` + active + `}}'`
	}
	for says, killed := range map[string]bool{
		// Ending once the grace is over (a second into it, of 200 ms).
		forward("true") + "; sleep 1; " + forward("false"):                                                                              true,
		`echo '{"event":"worker.forwarding","detail":{"active":true}}'`:                                                                 false,
		`echo '{"event":"worker.forwarding","detail":{"active":true}}'; echo '{"event":"worker.forwarding","detail":{"active":false}}'`: true,
	} {
		p := scriptPool(t, 1, says)
		started := time.Now()
		first := hungCall(p, "a", "mail.search")
		waitFor(t, "the first worker", func() bool { return hasWorker(p, "a") })
		hungCall(p, "b", "mail.search")
		p.mu.Lock()
		w := p.live[strings.Repeat("a", 32)]
		p.mu.Unlock()
		waitFor(t, "the eviction", w.isClosing)
		select {
		case err := <-first:
			if !killed {
				t.Errorf("killed while forwarding: %v", err)
			}
			if strings.Contains(says, "sleep") && time.Since(started) < time.Second {
				t.Error("killed before its forward ended")
			}
		case <-time.After(10 * p.grace):
			if killed {
				t.Error("not killed once done forwarding")
			}
		}
	}
}

// A slot freed as others wait is counted for one of them at once: no worker is
// evicted beyond those waited for.
func TestSlotsAreGrantedInOrder(t *testing.T) {
	p := newPool(Config{MaxWorkers: 1}, nil, newHub())
	newWorker := func() *worker { return &worker{pool: p} }
	first := newWorker()
	if !p.takeSlot(first) {
		t.Fatal("no slot of a free pool")
	}
	got := make(chan int, 2)
	waiting := []*worker{newWorker(), newWorker()}
	for i, w := range waiting {
		go func() {
			if p.takeSlot(w) {
				got <- i
			}
		}()
		waitFor(t, "a worker to wait", func() bool {
			p.slotMu.Lock()
			defer p.slotMu.Unlock()
			return len(p.slotQueue) == i+1
		})
	}
	p.releaseSlot(first)
	p.slotMu.Lock()
	queued, taken := len(p.slotQueue), p.slotsTaken
	p.slotMu.Unlock()
	if queued != 1 || taken != 1 {
		t.Fatalf("after one slot was freed: %d waiting, %d taken", queued, taken)
	}
	if i := <-got; i != 0 {
		t.Fatalf("worker %d first", i)
	}
	// One closed as it waits leaves the queue and takes nothing.
	waiting[1].closing.Store(true)
	waitFor(t, "the closed one to leave", func() bool {
		p.slotMu.Lock()
		defer p.slotMu.Unlock()
		return len(p.slotQueue) == 0
	})
	p.releaseSlot(waiting[0])
	if p.slotsTaken != 0 || p.evicting != 0 {
		t.Fatalf("left over: %d taken, %d evicting", p.slotsTaken, p.evicting)
	}
}

// Half the slots at most go to users delivering; one user's deliveries share
// a turn, given back once the last ends.
func TestDeliveriesLeaveSlots(t *testing.T) {
	p := newPool(Config{MaxWorkers: 4}, nil, newHub())
	take := func(user string) (func(), error) {
		ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
		defer cancel()
		return p.takeDelivery(ctx, user)
	}
	a1, err1 := take("a")
	a2, err2 := take("a")
	b, err3 := take("b")
	if err := errors.Join(err1, err2, err3); err != nil {
		t.Fatal(err)
	}
	if _, err := take("c"); err == nil {
		t.Fatal("a third user delivers in half of four slots")
	}
	a1()
	a1()
	if _, err := take("c"); err == nil {
		t.Fatal("a turn given back with a delivery of it under way")
	}
	a2()
	c, err := take("c")
	if err != nil {
		t.Fatalf("after a's last ended: %v", err)
	}
	b()
	c()
	if len(p.deliveryQueue) != 0 || len(p.delivering) != 0 {
		t.Fatalf("left over: %d waiting, %v", len(p.deliveryQueue), p.delivering)
	}
}

// A delivery its client gave up on takes no turn, free or just granted.
func TestAbandonedDeliveriesTakeNoTurn(t *testing.T) {
	p := newPool(Config{MaxWorkers: 2}, nil, newHub())
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	for range 50 {
		if _, err := p.takeDelivery(ctx, "a"); !errors.Is(err, context.Canceled) {
			t.Fatalf("an abandoned delivery: %v", err)
		}
	}
	done, err := p.takeDelivery(context.Background(), "a")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := p.takeDelivery(ctx, "a"); !errors.Is(err, context.Canceled) {
		t.Fatalf("an abandoned delivery beside another: %v", err)
	}
	done()
	if len(p.deliveryQueue) != 0 || len(p.delivering) != 0 {
		t.Fatalf("left over: %d waiting, %v", len(p.deliveryQueue), p.delivering)
	}
}

// While an evicted worker finishes a forward, one gone idle makes room.
func TestForwardingWorkersHoldUpNoOneElse(t *testing.T) {
	p := scriptPool(t, 2, `echo '{"event":"worker.forwarding","detail":{"active":true}}'`)
	hungCall(p, "a", "mail.search")
	waitFor(t, "the first worker", func() bool { return hasWorker(p, "a") })
	// Busy with a delivery, so not one to evict, until it is given up on.
	ctx, cancel := context.WithCancel(context.Background())
	go func() {
		s := &Session{User: strings.Repeat("b", 32), ended: make(chan struct{})}
		_, _ = p.Call(ctx, s, "mail.send", json.RawMessage("{}"))
	}()
	waitFor(t, "the second worker", func() bool { return hasWorker(p, "b") })
	hungCall(p, "c", "mail.search")
	at := func(user string) *worker {
		p.mu.Lock()
		defer p.mu.Unlock()
		return p.live[strings.Repeat(user, 32)]
	}
	waitFor(t, "the first's eviction", at("a").isClosing)
	cancel()
	waitFor(t, "the second's eviction", at("b").isClosing)
}

// Deliveries of one user that wait get its turn together, and users theirs in
// the order they asked.
func TestWaitingDeliveriesShareATurn(t *testing.T) {
	p := newPool(Config{MaxWorkers: 2}, nil, newHub())
	first, err := p.takeDelivery(context.Background(), "a")
	if err != nil {
		t.Fatal(err)
	}
	type turn struct {
		user string
		done func()
	}
	turns := make(chan turn, 3)
	for i, user := range []string{"b", "c", "b"} {
		go func() {
			done, err := p.takeDelivery(context.Background(), user)
			if err != nil {
				t.Error(err)
			}
			turns <- turn{user, done}
		}()
		waitFor(t, "a delivery to wait", func() bool {
			p.deliverMu.Lock()
			defer p.deliverMu.Unlock()
			return len(p.deliveryQueue) == i+1
		})
	}
	first()
	b1, b2 := <-turns, <-turns
	if b1.user != "b" || b2.user != "b" {
		t.Fatalf("turns went to %s and %s", b1.user, b2.user)
	}
	b1.done()
	select {
	case got := <-turns:
		t.Fatalf("%s got a turn with one of b's under way", got.user)
	case <-time.After(50 * time.Millisecond):
	}
	b2.done()
	c := <-turns
	c.done()
}

// Brief pauses between requests start no new turn; a real one does.
func TestTurnSurvivesPauses(t *testing.T) {
	p := newPool(Config{MaxWorkers: 1, WorkerIdle: time.Hour}, nil, newHub())
	w := &worker{pool: p, pending: map[uint64]chan reply{}, exited: make(chan struct{}), stdin: discard{}}
	call := func() {
		ctx, cancel := context.WithCancel(context.Background())
		cancel()
		params := json.RawMessage("{}")
		_, _ = w.call(ctx, "mail.search", &params)
	}
	call()
	began := w.turnSince
	call()
	if !w.turnSince.Equal(began) {
		t.Fatal("a request right after another began a new turn")
	}
	w.idleSince = time.Now().Add(-turnGap)
	call()
	if w.turnSince.Equal(began) {
		t.Fatal("a request after a long pause began no new turn")
	}
	w.idle.Stop()
}

type discard struct{}

func (discard) Write(p []byte) (int, error) { return len(p), nil }
func (discard) Close() error                { return nil }
