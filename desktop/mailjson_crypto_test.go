package meron

import "testing"

// The lock on an encrypted thread card and a message's OpenPGP state survive
// the bridge's typed transport struct, on every path that decodes into it.
func TestBridgeKeepsEncryptionState(t *testing.T) {
	raw := map[string]any{"threads": []any{map[string]any{"id": "a#INBOX#t", "encrypted": "verified"}}}
	threads := threadsJSON(raw).(map[string]any)["threads"].([]ThreadCard)
	if threads[0].Encrypted == nil || *threads[0].Encrypted != TrustVerified {
		t.Fatalf("lock lost on the thread path: %v", threads[0].Encrypted)
	}

	crypto := map[string]any{"encrypted": true, "trust": "known"}
	read := map[string]any{"message": map[string]any{"subject": "s"}, "crypto": crypto}
	shaped := messageJSON("a", "a#INBOX#u", "INBOX", read).(map[string]any)["messages"].([]Message)
	if got := shaped[0].Crypto; got == nil || !got.Encrypted || got.Trust != TrustKnown {
		t.Fatalf("crypto lost on the single-message read: %v", shaped[0].Crypto)
	}
}
