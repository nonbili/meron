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
		n := chatNotification(localProfileID, c.detail, labels)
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
	c.arrived(localProfileID, arrival(3, 1, "", "one", ""), nativeLabels{})
	c.arrived(localProfileID, arrival(3, 2, "", "two", ""), nativeLabels{})
	c.arrived(localProfileID, arrival(4, 1, "", "elsewhere", ""), nativeLabels{})
	// The one on screen is still unread, then it isn't.
	c.settled(localProfileID, map[string]any{"account_id": "a1", "chat_id": float64(3), "left": []any{float64(7)}})
	if len(log) != 1 {
		t.Fatalf("withdrew %v", log)
	}
	c.settled(localProfileID, map[string]any{"account_id": "a1", "chat_id": float64(3), "left": []any{float64(1)}})
	c.settled(localProfileID, map[string]any{"account_id": "a2", "chat_id": float64(0)})
	if want := []string{"1", "2"}; !reflect.DeepEqual(log, want) {
		t.Fatalf("withdrew %v, want %v", log, want)
	}
	c.settled(localProfileID, map[string]any{"account_id": "a1", "chat_id": float64(0)})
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
	c.arrived(localProfileID, quiet, nativeLabels{})
	if shown != serverMode {
		t.Fatalf("shown = %v in the web version = %v", shown, serverMode)
	}
}

// A server profile's chats are apart from this computer's, whose account may
// even be the same one.
func TestServerChatNotifications(t *testing.T) {
	const signIn = "server-0123456789abcdef-01234567"
	var hidden []string
	var threads []string
	c := &chatNotifications{
		shown: map[chatRef]shownChat{},
		show: func(n notification) string {
			threads = append(threads, n.threadID)
			return fmt.Sprint(len(threads))
		},
		hide: func(handle string) { hidden = append(hidden, handle) },
	}
	c.arrived(localProfileID, arrival(3, 1, "", "here", ""), nativeLabels{})
	c.arrived(signIn, arrival(3, 1, "", "there", ""), nativeLabels{})
	c.arrived(signIn, arrival(4, 1, "", "there too", ""), nativeLabels{})
	if from, thread := notificationProfile(threads[1]); from != signIn || thread != "meron-chat#a1#3#7" {
		t.Fatalf("a click would go to %q of %q", thread, from)
	}
	before := c.of(signIn)
	if len(before) != 2 {
		t.Fatalf("on screen: %v", before)
	}
	// Another message meanwhile, which the list that is read doesn't know of.
	newer := arrival(4, 2, "", "and more", "")
	newer["message_id"] = float64(8)
	c.arrived(signIn, newer, nativeLabels{})
	hidden = nil
	c.withdraw(before, map[chatRef]bool{})
	if want := []string{"2"}; !reflect.DeepEqual(hidden, want) {
		t.Fatalf("withdrew %v, want %v", hidden, want)
	}
	c.settled(signIn, map[string]any{"account_id": "a1", "chat_id": float64(0)})
	if want := []string{"2", "4"}; !reflect.DeepEqual(hidden, want) {
		t.Fatalf("withdrew %v, want %v", hidden, want)
	}
}

func TestServerChatsStillNews(t *testing.T) {
	f := newFakeMeronServer(t)
	_, s := openTestServerSession(t, f)
	shown := map[chatRef]shownChat{}
	ref := func(account string, chat int64) chatRef {
		return chatRef{signIn: s.profile.TokenKey, account: account, chat: chat}
	}
	for chat := int64(1); chat <= 6; chat++ {
		shown[ref("a1", chat)] = shownChat{message: 7}
	}
	shown[ref("a2", 1)] = shownChat{message: 7}
	shown[ref("a3", 1)] = shownChat{message: 7}
	if _, err := s.chatsStillNews(shown); err == nil {
		t.Fatal("an answer without chats was taken for none unread")
	}
	chat := func(account string, id, unread int, more map[string]any) any {
		row := map[string]any{"account_id": account, "id": id, "unread": unread}
		for key, value := range more {
			row[key] = value
		}
		return row
	}
	f.mu.Lock()
	f.chat = map[string]any{
		"chat.accounts": map[string]any{"accounts": []any{
			map[string]any{"id": "a1", "muted": false}, map[string]any{"id": "a2", "muted": true},
			map[string]any{"id": "a3", "paused": true},
		}},
		// The sixth is archived, so not among them.
		"chat.list": map[string]any{"chats": []any{
			chat("a1", 1, 2, nil),
			chat("a1", 2, 0, nil),
			chat("a1", 3, 2, map[string]any{"muted": true}),
			chat("a1", 4, 2, map[string]any{"mentions_only": true, "unread_mentions": 0}),
			chat("a1", 5, 1, map[string]any{"mentions_only": true, "unread_mentions": 1}),
			chat("a2", 1, 2, nil),
			chat("a3", 1, 2, nil),
		}},
		"chat.messages": map[string]any{"messages": []any{
			map[string]any{"id": 9, "outgoing": false}, map[string]any{"id": 7, "outgoing": false},
		}},
	}
	f.mu.Unlock()
	news, err := s.chatsStillNews(shown)
	if err != nil {
		t.Fatal(err)
	}
	for ref := range shown {
		if want := ref.account == "a1" && (ref.chat == 1 || ref.chat == 5); news[ref] != want {
			t.Errorf("chat %d of %s: %v", ref.chat, ref.account, news[ref])
		}
	}
	// Its messages can't be read: it stays, and the others still go.
	f.mu.Lock()
	delete(f.chat, "chat.messages")
	f.mu.Unlock()
	news, err = s.chatsStillNews(shown)
	if err != nil || !news[ref("a1", 1)] || news[ref("a1", 2)] {
		t.Errorf("%v, %v", news, err)
	}
}

func TestIsUnread(t *testing.T) {
	messages := []map[string]any{
		{"id": float64(9), "outgoing": false},
		{"id": float64(8), "outgoing": true},
		{"id": float64(6), "outgoing": false, "notice": map[string]any{"kind": "joined"}},
		{"id": float64(7), "outgoing": false},
	}
	// Read elsewhere, with a newer one unread.
	if isUnread(messages, 7, 1) {
		t.Error("the one before the only unread one is taken for unread")
	}
	if !isUnread(messages, 7, 2) || !isUnread(messages, 9, 1) {
		t.Error("an unread one is taken for read")
	}
	if !isUnread(messages, 3, 5) {
		t.Error("one further back than was looked is taken for read")
	}
}
