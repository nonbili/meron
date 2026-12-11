//go:build integration

package meron

import (
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestIntegrationScheduledMail(t *testing.T) {
	server := startMailServer(t)
	sidecar, _ := startSidecar(t)
	connectAccount(t, sidecar, server, "alice", "alice@mail.test")
	connectAccount(t, sidecar, server, "bob", "bob@mail.test")

	file := filepath.Join(t.TempDir(), "scheduled.txt")
	if err := os.WriteFile(file, []byte("scheduled attachment"), 0o600); err != nil {
		t.Fatal(err)
	}
	staged, err := stageComposerFile(file, "scheduled.txt", true)
	if err != nil {
		t.Fatal(err)
	}
	key := staged["key"].(string)
	app := &App{sidecar: sidecar}
	callMap(t, sidecar, "save_draft", map[string]any{
		"account": "alice", "draft_id": "original@example.com", "to": "bob@mail.test",
		"subject": "Original scheduled draft", "body": "Original draft body",
	})
	for _, id := range []string{"send-later", "cancel-later"} {
		payload := map[string]any{
			"id": id, "send_at": time.Now().Add(time.Hour).Unix(),
			"account_id": "alice", "to": "bob@mail.test", "subject": id,
			"body":        "Scheduled body",
			"attachments": []map[string]any{{"filename": "scheduled.txt", "mime": "text/plain", "key": key}},
		}
		if id == "send-later" {
			payload["draft_id"] = "original@example.com"
		}
		if _, err := app.Invoke("scheduled.create", payload); err != nil {
			t.Fatal(err)
		}
		payload["body"] = "Unsaved changes"
		if _, err := app.Invoke("scheduled.create", payload); err == nil {
			t.Fatal("duplicate scheduling appeared to succeed")
		}
	}
	path, err := mediaFilePath(key)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	// Start up with SMTP unreachable so the first overdue attempt can run
	// before this test profile's in-memory passwords are restored.
	offline := *server
	offline.smtpPort = freePort(t)
	connectAccount(t, sidecar, &offline, "alice", "alice@mail.test")
	sendAt := time.Now().Add(5 * time.Second).Truncate(time.Second)
	callMap(t, sidecar, "scheduled.reschedule", map[string]any{
		"id": "send-later", "send_at": sendAt.Unix(),
	})
	sidecar.Close()
	select {
	case <-sidecar.exited:
	case <-time.After(time.Until(sendAt)):
		t.Fatal("Meron did not stop before the scheduled send time")
	}
	if !time.Now().Before(sendAt) {
		t.Fatal("Meron did not stop before the scheduled send time")
	}
	time.Sleep(time.Until(sendAt.Add(time.Second)))
	if err := sidecar.Start(nil); err != nil {
		t.Fatal(err)
	}

	deadline := time.Now().Add(10 * time.Second)
	for {
		items := callMap(t, sidecar, "scheduled.list", nil)["items"].([]any)
		// The overdue message sorts before the one scheduled for an hour later.
		if len(items) == 2 {
			item := items[0].(map[string]any)
			if item["id"] == "send-later" && item["send_at"] == float64(sendAt.Unix()) &&
				item["status"] == "queued" && item["retry_at"].(float64) > 0 {
				break
			}
		}
		if time.Now().After(deadline) {
			t.Fatalf("Meron did not attempt the overdue message after reopening: %v", items)
		}
		time.Sleep(200 * time.Millisecond)
	}
	cancel := map[string]any{"id": "cancel-later"}
	if _, err := sidecar.Call("scheduled.cancel", cancel); err == nil {
		t.Fatal("restored draft without IMAP credentials")
	}
	items := callMap(t, sidecar, "scheduled.list", nil)["items"].([]any)
	if len(items) != 2 || str(items[1].(map[string]any), "status") != "cancelled" {
		t.Fatalf("failed restore did not leave a cancelled message: %v", items)
	}
	connectAccount(t, sidecar, server, "alice", "alice@mail.test")
	connectAccount(t, sidecar, server, "bob", "bob@mail.test")
	callMap(t, sidecar, "scheduled.cancel", cancel)
	pollFolder(t, sidecar, "alice", "Drafts", func(m map[string]any) bool { return str(m, "subject") == "cancel-later" })
	header := pollInbox(t, sidecar, "bob", func(m map[string]any) bool { return str(m, "subject") == "send-later" })
	thread := callMap(t, sidecar, "messages.thread", map[string]any{
		"account": "bob", "folder": "INBOX", "thread_key": str(header, "thread_key"),
	})
	rows := attachmentRows(t, firstThreadMessage(t, thread))
	if len(rows) != 1 || str(rows[0], "filename") != "scheduled.txt" {
		t.Fatalf("received attachments = %v", rows)
	}
	got, err := os.ReadFile(filepath.Join(mediaDir(), str(rows[0], "key")))
	if err != nil || string(got) != "scheduled attachment" {
		t.Fatalf("received attachment = %q, %v", got, err)
	}
	assertNoMessageInFolder(t, sidecar, "alice", "Drafts", func(m map[string]any) bool {
		return str(m, "subject") == "Original scheduled draft"
	})
}
