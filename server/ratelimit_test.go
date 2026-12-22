package main

import (
	"fmt"
	"testing"
	"time"
)

func testLimiter(max, keys int) (*limiter, *time.Time) {
	now := time.Unix(1_700_000_000, 0)
	l := newLimiter(max, 15*time.Minute)
	l.keys = keys
	l.now = func() time.Time { return now }
	return l, &now
}

func TestLimiterAllowsMaxPerWindow(t *testing.T) {
	l, now := testLimiter(2, 10)
	for i, want := range []bool{true, true, false} {
		if got := l.allow("a@example.com"); got != want {
			t.Fatalf("attempt %d: allow = %v, want %v", i+1, got, want)
		}
	}
	*now = now.Add(15 * time.Minute)
	if !l.allow("a@example.com") {
		t.Fatal("a new window should allow the key again")
	}
}

func TestLimiterKeepsCountsWhenSprayedWithNewKeys(t *testing.T) {
	l, _ := testLimiter(2, 3)
	l.allow("victim@example.com")
	l.allow("victim@example.com")
	for i := range 1000 {
		// Nor does a full table keep anyone else out.
		if !l.allow(fmt.Sprintf("spray%d@example.com", i)) {
			t.Fatal("a full limiter refused a new key")
		}
	}
	if l.allow("victim@example.com") {
		t.Fatal("a spray of new keys reset the victim's count")
	}
	if len(l.counts) > 3 {
		t.Fatalf("limiter grew to %d keys, bound is 3", len(l.counts))
	}
}

// A table larger than the sample a key is dropped from keeps one tried often
// all the same, and one full of such keys still takes a new one.
func TestLimiterForgetsTheLeastTried(t *testing.T) {
	const keys = 8 * forgetSample
	l, _ := testLimiter(3, keys)
	for range 3 {
		l.allow("victim@example.com")
	}
	for i := range 20 * keys {
		l.allow(fmt.Sprintf("spray%d@example.com", i))
	}
	if l.allow("victim@example.com") {
		t.Fatal("a spray of new keys reset the victim's count")
	}
	l, _ = testLimiter(1, keys)
	for i := range keys {
		l.allow(fmt.Sprintf("tried%d@example.com", i))
	}
	if !l.allow("new@example.com") || len(l.counts) != keys {
		t.Fatalf("full of keys at their limit: %d keys", len(l.counts))
	}
}

func TestLimiterSweepsAtMostOncePerSixteenthOfAWindow(t *testing.T) {
	l, now := testLimiter(5, 2)
	start := *now
	at := func(d time.Duration) { *now = start.Add(d) }
	l.allow("old@example.com")
	at(14*time.Minute + 50*time.Second)
	l.allow("mid@example.com")
	// Full, and nothing has ended yet: this sweep finds nothing.
	at(14*time.Minute + 55*time.Second)
	l.sweep(*now)
	if len(l.counts) != 2 {
		t.Fatalf("a sweep dropped a live window: %d left", len(l.counts))
	}
	// old's window has ended, but the last sweep was too recent to walk again.
	at(15*time.Minute + 10*time.Second)
	if l.sweep(*now); len(l.counts) != 2 {
		t.Fatal("swept again within a sixteenth of a window")
	}
	at(15*time.Minute + 55*time.Second)
	if l.sweep(*now); len(l.counts) != 1 {
		t.Fatal("a later sweep should have dropped the ended window")
	}
}

// A refused attempt isn't counted, and undo gives back only its own window's.
func TestLimiterTakeAndUndo(t *testing.T) {
	l, now := testLimiter(2, 10)
	undoA, _ := l.take("a@example.com")
	l.take("a@example.com")
	if _, ok := l.take("a@example.com"); ok {
		t.Fatal("third attempt allowed")
	}
	undoA()
	if _, ok := l.take("a@example.com"); !ok {
		t.Fatal("a refused attempt was counted, or undo gave nothing back")
	}
	late, _ := func() (func(), bool) { undoA(); return l.take("b@example.com") }()
	*now = now.Add(15 * time.Minute)
	l.take("b@example.com")
	late()
	l.take("b@example.com")
	if _, ok := l.take("b@example.com"); ok {
		t.Fatal("an undo from an ended window gave back a newer one's attempt")
	}
}
