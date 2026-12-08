package meron

import "testing"

func TestWebNotificationsGoToTheLatestOpenTab(t *testing.T) {
	open := map[string]bool{"a": true, "b": true}
	var sent []map[string]any
	s := &webNotificationState{
		emit:      func(_ string, data any) { sent = append(sent, data.(map[string]any)) },
		connected: func(client string) bool { return open[client] },
	}
	if handle := s.deliver(notification{title: "Hi"}); handle != "" {
		t.Fatalf("delivered with no tab signed up: %q", handle)
	}

	s.subscribe("a")
	s.subscribe("b")
	first := s.deliver(notification{title: "One", account: "acc", threadID: "t1"})
	if first == "" || sent[0]["client"] != "b" || sent[0]["tag"] != first || sent[0]["threadId"] != "t1" {
		t.Fatalf("first notification = %q, %#v", first, sent)
	}

	// A closed tab is passed over and forgotten.
	open["b"] = false
	second := s.deliver(notification{title: "Two"})
	if second == "" || second == first || sent[1]["client"] != "a" {
		t.Fatalf("second notification = %q, %#v", second, sent)
	}
	if len(s.tabs) != 1 {
		t.Fatalf("tabs = %v, want only a", s.tabs)
	}

	// Signing up again makes a tab the latest.
	open["b"] = true
	s.subscribe("b")
	s.subscribe("a")
	s.deliver(notification{title: "Three"})
	if sent[2]["client"] != "a" {
		t.Fatalf("third notification went to %v", sent[2]["client"])
	}

	open["a"], open["b"] = false, false
	if handle := s.deliver(notification{title: "Four"}); handle != "" {
		t.Fatalf("delivered with every tab closed: %q", handle)
	}
}
