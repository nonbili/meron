package meron

import (
	"fmt"
	"sync"
)

// chatThreadPrefix starts the thread id of a chat's notification, so that a
// click opens the chat. No mail account is called that.
const chatThreadPrefix = "meron-chat#"

type chatRef struct {
	account string
	chat    int64
}

// chatNotifications are the ones on screen, as far as we know: one a chat.
// Showing and hiding take turns, so that a chat read while its notification is
// on the way still loses it.
type chatNotifications struct {
	mu      sync.Mutex
	handles map[chatRef]string
	show    func(notification) string
	hide    func(string)
}

func chatOf(detail map[string]any) chatRef {
	account, _ := detail["account_id"].(string)
	chat, _ := detail["chat_id"].(float64)
	return chatRef{account: account, chat: int64(chat)}
}

// chatNotification words a `chat.arrived` event.
func chatNotification(detail map[string]any, labels nativeLabels) notification {
	str := func(key string) string {
		value, _ := detail[key].(string)
		return value
	}
	ref := chatOf(detail)
	body := firstNonEmpty(str("text"), labels.chatKinds[str("kind")], labels.newMessage)
	if sender := str("sender"); sender != "" {
		body = fmt.Sprintf("%s: %s", sender, body)
	}
	title := firstNonEmpty(str("title"), labels.newMessage)
	if count, _ := detail["count"].(float64); count > 1 {
		title = fmt.Sprintf("%s (%d)", title, int(count))
	}
	message, _ := detail["message_id"].(float64)
	return notification{
		title:    title,
		body:     body,
		account:  ref.account,
		threadID: fmt.Sprintf("%s%s#%d#%d", chatThreadPrefix, ref.account, ref.chat, int64(message)),
	}
}

// arrived shows a chat's notification in place of its last one.
func (c *chatNotifications) arrived(detail map[string]any, labels nativeLabels) {
	if quiet, _ := detail["quiet"].(bool); quiet && !serverMode {
		return
	}
	ref := chatOf(detail)
	c.mu.Lock()
	defer c.mu.Unlock()
	if old := c.handles[ref]; old != "" {
		c.hide(old)
		delete(c.handles, ref)
	}
	if handle := c.show(chatNotification(detail, labels)); handle != "" {
		c.handles[ref] = handle
	}
}

// settled withdraws a chat's notification, or those of an account that is gone.
func (c *chatNotifications) settled(detail map[string]any) {
	gone := chatOf(detail)
	c.mu.Lock()
	defer c.mu.Unlock()
	for ref, handle := range c.handles {
		if ref == gone || gone.chat == 0 && ref.account == gone.account {
			c.hide(handle)
			delete(c.handles, ref)
		}
	}
}

// watchChatNotifications handles chat events in order, off the sidecar's read
// loop, which showing a notification could hold up.
func (a *App) watchChatNotifications() chan<- func(*chatNotifications) {
	work := make(chan func(*chatNotifications), 256)
	go func() {
		chats := &chatNotifications{
			handles: map[chatRef]string{},
			show:    a.showNotification,
			hide:    a.hideNotification,
		}
		for step := range work {
			step(chats)
		}
	}()
	return work
}

func (a *App) handleChatEvent(name string, detail any) {
	m, ok := detail.(map[string]any)
	if !ok {
		return
	}
	a.chatNotificationsOnce.Do(func() { a.chatNotifications = a.watchChatNotifications() })
	step := func(c *chatNotifications) { c.settled(m) }
	if name == "chat.arrived" {
		step = func(c *chatNotifications) { c.arrived(m, a.currentNativeLabels()) }
	}
	select {
	case a.chatNotifications <- step:
	default:
		a.logf("%s: too many notifications at once", name)
	}
}
