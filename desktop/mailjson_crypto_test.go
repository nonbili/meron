package meron

import "testing"

// The lock on an encrypted thread card survives the bridge's typed transport
// struct.
func TestBridgeKeepsEncryptionState(t *testing.T) {
	raw := map[string]any{"threads": []any{map[string]any{"id": "a#INBOX#t", "encrypted": "verified"}}}
	threads := threadsJSON(raw).Threads
	if threads[0].Encrypted == nil || *threads[0].Encrypted != TrustVerified {
		t.Fatalf("lock lost on the thread path: %v", threads[0].Encrypted)
	}

}
