package meron

import (
	"strings"
	"testing"
	"time"
)

func startingSidecar() *Sidecar {
	coreUp := make(chan struct{})
	release := func() { close(coreUp) }
	return &Sidecar{started: true, pending: map[uint64]chan sidecarResponse{}, coreUp: coreUp, releaseCore: release}
}

func TestAwaitCoreOutlastsTimeoutWhileMigrating(t *testing.T) {
	s := startingSidecar()
	s.migrating = true
	done := make(chan error, 1)
	go func() { done <- s.awaitCore("account.list", 10*time.Millisecond) }()
	select {
	case err := <-done:
		t.Fatalf("awaitCore returned during a migration: %v", err)
	case <-time.After(60 * time.Millisecond):
	}
	s.finishStarting(nil, 0)
	if err := <-done; err != nil {
		t.Fatalf("awaitCore after migration: %v", err)
	}
	if s.Migrating() {
		t.Fatal("still migrating after finishStarting")
	}
}

func TestAwaitCoreOutlastsTimeoutWhileAwaitingKeychain(t *testing.T) {
	s := startingSidecar()
	s.awaitingKeychain = true
	done := make(chan error, 1)
	go func() { done <- s.awaitCore("account.list", 10*time.Millisecond) }()
	select {
	case err := <-done:
		t.Fatalf("awaitCore returned while the keychain was being waited on: %v", err)
	case <-time.After(60 * time.Millisecond):
	}
	s.finishStarting(nil, 0)
	if err := <-done; err != nil {
		t.Fatalf("awaitCore after the keychain answered: %v", err)
	}
	if s.awaitingKeychainUnlock() {
		t.Fatal("still awaiting the keychain after finishStarting")
	}
}

func TestAwaitCoreTimesOutOnOtherStalls(t *testing.T) {
	s := startingSidecar()
	err := s.awaitCore("account.list", 10*time.Millisecond)
	if err == nil || !strings.HasPrefix(err.Error(), "sidecar account.list timeout after ") {
		t.Fatalf("got %v; the frontend's retry matches on this message", err)
	}
}

func TestAwaitCoreSkipsSidecarNeverStarted(t *testing.T) {
	s := &Sidecar{}
	if err := s.awaitCore("account.list", time.Hour); err != nil {
		t.Fatal(err)
	}
}

func TestAwaitCoreHoldsCallsWhileANewerStoreAwaitsTheUser(t *testing.T) {
	s := startingSidecar()
	s.newerSchema = map[string]any{"found": 40.0, "supported": 34.0}
	done := make(chan error, 1)
	go func() { done <- s.awaitCore("account.list", 10*time.Millisecond) }()
	select {
	case err := <-done:
		t.Fatalf("awaitCore returned while the user was choosing: %v", err)
	case <-time.After(60 * time.Millisecond):
	}
	// The choice itself goes straight through.
	if err := s.awaitCore("store.openNewer", 10*time.Millisecond); err != nil {
		t.Fatalf("store.openNewer was held: %v", err)
	}
	s.finishStarting(nil, 0)
	if err := <-done; err != nil {
		t.Fatalf("awaitCore after the store opened: %v", err)
	}
	if s.NewerSchema() != nil {
		t.Fatal("still waiting on the user after finishStarting")
	}
}

func TestAwaitCoreHoldsCallsWhileAnotherAppHasTheStore(t *testing.T) {
	s := startingSidecar()
	s.inUse = map[string]any{"app": "Meron for GNOME"}
	done := make(chan error, 1)
	go func() { done <- s.awaitCore("account.list", 10*time.Millisecond) }()
	select {
	case err := <-done:
		t.Fatalf("awaitCore returned while the other app had the store: %v", err)
	case <-time.After(60 * time.Millisecond):
	}
	s.finishStarting(nil, 0)
	if err := <-done; err != nil {
		t.Fatalf("awaitCore after the store came free: %v", err)
	}
	if s.InUse() != nil {
		t.Fatal("still waiting on the other app after finishStarting")
	}
}

func TestCloseReleasesCallsHeldForAWaitingCore(t *testing.T) {
	s := startingSidecar()
	s.inUse = map[string]any{"app": "Meron for GNOME"}
	done := make(chan error, 1)
	go func() { done <- s.awaitCore("account.list", 10*time.Millisecond) }()
	select {
	case err := <-done:
		t.Fatalf("awaitCore returned while the other app had the store: %v", err)
	case <-time.After(60 * time.Millisecond):
	}
	s.Close()
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("a call was still held after Close")
	}
}

// The secure media dir is this app's to wipe only while its core has the
// store, not while it waits for another Meron app.
func TestHoldsStoreOnlyOnceTheCoreIsReady(t *testing.T) {
	s := startingSidecar()
	s.readLoop(nil, strings.NewReader(`{"event":"core.inUse","detail":{"app":"Meron for GNOME"}}`+"\n"), 0)
	if s.HoldsStore() {
		t.Fatal("holds the store while waiting for another app")
	}
	s.readLoop(nil, strings.NewReader(`{"event":"ready","detail":{}}`+"\n"), 0)
	if !s.HoldsStore() {
		t.Fatal("doesn't hold the store once ready")
	}
}
