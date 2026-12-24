package meron

import (
	"fmt"
	"reflect"
	"testing"
)

func arrival(chat, count int, sender, text, kind string) map[string]any {
	return map[string]any{
		"account_id": "a1", "chat_id": float64(chat), "message_id": float64(7), "count": float64(count),
		"title": "Book club", "sender": sender, "text": text, "kind": kind,
	}
}

func TestChatNotificationWording(t *testing.T) {
	labels := nativeLabels{newMessage: "New message", chatKinds: map[string]string{"photo": "Photo"}}
	for _, c := range []struct {
		detail      map[string]any
		title, body string
	}{
		{arrival(3, 1, "", "hello", ""), "Book club", "hello"},
		{arrival(3, 2, "Grace", "hello", ""), "Book club (2)", "Grace: hello"},
		{arrival(3, 1, "Grace", "", "photo"), "Book club", "Grace: Photo"},
		{arrival(3, 1, "", "", "poll"), "Book club", "New message"},
	} {
		n := chatNotification(c.detail, labels)
		if n.title != c.title || n.body != c.body {
			t.Errorf("got %q / %q, want %q / %q", n.title, n.body, c.title, c.body)
		}
		if n.threadID != "meron-chat#a1#3#7" || n.account != "a1" {
			t.Errorf("a click would go to %q of %q", n.threadID, n.account)
		}
	}
}

func TestChatNotificationsAreReplacedAndWithdrawn(t *testing.T) {
	var log []string
	shown := 0
	c := &chatNotifications{
		shown: map[chatRef]shownChat{},
		show:  func(notification) string { shown++; return fmt.Sprint(shown) },
		hide:  func(handle string) { log = append(log, handle) },
	}
	c.arrived(arrival(3, 1, "", "one", ""), nativeLabels{})
	c.arrived(arrival(3, 2, "", "two", ""), nativeLabels{})
	c.arrived(arrival(4, 1, "", "elsewhere", ""), nativeLabels{})
	// The one on screen is still unread, then it isn't.
	c.settled(map[string]any{"account_id": "a1", "chat_id": float64(3), "left": []any{float64(7)}})
	if len(log) != 1 {
		t.Fatalf("withdrew %v", log)
	}
	c.settled(map[string]any{"account_id": "a1", "chat_id": float64(3), "left": []any{float64(1)}})
	c.settled(map[string]any{"account_id": "a2", "chat_id": float64(0)})
	if want := []string{"1", "2"}; !reflect.DeepEqual(log, want) {
		t.Fatalf("withdrew %v, want %v", log, want)
	}
	c.settled(map[string]any{"account_id": "a1", "chat_id": float64(0)})
	if want := []string{"1", "2", "3"}; !reflect.DeepEqual(log, want) || shown != 3 {
		t.Fatalf("withdrew %v of %d, want %v", log, shown, want)
	}
}

// Quiet hours are for the desktop's own notifications, not the web version's.
func TestChatNotificationInQuietHours(t *testing.T) {
	shown := false
	c := &chatNotifications{
		shown: map[chatRef]shownChat{},
		show:  func(notification) string { shown = true; return "1" },
		hide:  func(string) {},
	}
	quiet := arrival(3, 1, "", "at night", "")
	quiet["quiet"] = true
	c.arrived(quiet, nativeLabels{})
	if shown != serverMode {
		t.Fatalf("shown = %v in the web version = %v", shown, serverMode)
	}
}
