package meron

import (
	"context"
	"testing"

	"github.com/wailsapp/wails/v3/pkg/application"
)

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

	s.subscribe("a", true)
	s.subscribe("b", true)
	first := s.deliver(notification{title: "One", account: "acc", threadID: "t1"})
	if first == "" || sent[0]["client"] != "b" || sent[0]["tag"] != first || sent[0]["threadId"] != "t1" {
		t.Fatalf("first notification = %q, %#v", first, sent)
	}

	// A disconnected tab is passed over, but kept for when it reconnects.
	open["b"] = false
	second := s.deliver(notification{title: "Two"})
	if second == "" || second == first || sent[1]["client"] != "a" {
		t.Fatalf("second notification = %q, %#v", second, sent)
	}
	open["b"] = true
	s.deliver(notification{title: "Three"})
	if sent[2]["client"] != "b" {
		t.Fatalf("reconnected tab passed over: third went to %v", sent[2]["client"])
	}

	// Renewing a sign-up keeps the order; signing up as latest moves a tab.
	s.subscribe("a", false)
	s.deliver(notification{title: "Four"})
	if sent[3]["client"] != "b" {
		t.Fatalf("renewal reordered tabs: fourth went to %v", sent[3]["client"])
	}
	s.subscribe("a", true)
	s.deliver(notification{title: "Five"})
	if sent[4]["client"] != "a" {
		t.Fatalf("fifth notification went to %v", sent[4]["client"])
	}

	// A tab that may no longer show notifications is forgotten.
	s.unsubscribe("a")
	s.deliver(notification{title: "Six"})
	if sent[5]["client"] != "b" {
		t.Fatalf("sixth notification went to %v", sent[5]["client"])
	}

	open["a"], open["b"] = false, false
	if handle := s.deliver(notification{title: "Seven"}); handle != "" {
		t.Fatalf("delivered with every tab closed: %q", handle)
	}
}

func TestWebNotificationTabsAreBounded(t *testing.T) {
	s := &webNotificationState{connected: func(string) bool { return true }}
	for i := range maxWebNotificationTabs + 5 {
		s.subscribe(string(rune('A'+i)), true)
	}
	if len(s.tabs) != maxWebNotificationTabs || s.tabs[0] != string(rune('A'+5)) {
		t.Fatalf("tabs = %v", s.tabs)
	}
}

// A tab signs up as it loads, before its event connection opens and its calls
// name it: its own id stands in until they do.
func TestWebNotificationClientFallsBackToTheTabsOwnID(t *testing.T) {
	payload := map[string]any{"client": "loading"}
	if got := webNotificationClient(context.Background(), payload); got != "loading" {
		t.Fatalf("before the connection opens: got %q, want the tab's own id", got)
	}
	connected := context.WithValue(context.Background(), application.WindowKey, browserTab("tab-1"))
	if got := webNotificationClient(connected, payload); got != "tab-1" {
		t.Fatalf("once connected: got %q, want the connection's id", got)
	}
	if got := webNotificationClient(context.Background(), map[string]any{}); got != "" {
		t.Fatalf("with neither: got %q", got)
	}
}
