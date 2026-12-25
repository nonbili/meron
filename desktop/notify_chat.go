package meron

import (
	"fmt"
	"slices"
	"sync"
)

// chatThreadPrefix starts the thread id of a chat's notification, so that a
// click opens the chat. No mail account is called that.
const chatThreadPrefix = "meron-chat#"

type chatRef struct {
	// signIn is whose chats they are: localProfileID, or a server profile's
	// sign-in (openSignIn).
	signIn  string
	account string
	chat    int64
}

// shownChat is a notification on screen, and the message it shows.
type shownChat struct {
	handle  string
	message float64
}

// chatNotifications are the ones on screen, as far as we know: one a chat.
// Showing and hiding take turns, so that a chat read while its notification is
// on the way still loses it.
type chatNotifications struct {
	mu    sync.Mutex
	shown map[chatRef]shownChat
	show  func(notification) string
	hide  func(string)
}

func chatOf(signIn string, detail map[string]any) chatRef {
	account, _ := detail["account_id"].(string)
	chat, _ := detail["chat_id"].(float64)
	return chatRef{signIn: signIn, account: account, chat: int64(chat)}
}

// chatNotification words a `chat.arrived` event.
func chatNotification(signIn string, detail map[string]any, labels nativeLabels) notification {
	str := func(key string) string {
		value, _ := detail[key].(string)
		return value
	}
	ref := chatOf(signIn, detail)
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
		threadID: profileNotificationThread(signIn, fmt.Sprintf("%s%s#%d#%d", chatThreadPrefix, ref.account, ref.chat, int64(message))),
	}
}

// arrived shows a chat's notification in place of its last one.
func (c *chatNotifications) arrived(signIn string, detail map[string]any, labels nativeLabels) {
	if quiet, _ := detail["quiet"].(bool); quiet && !serverMode {
		return
	}
	ref := chatOf(signIn, detail)
	c.mu.Lock()
	defer c.mu.Unlock()
	if old, ok := c.shown[ref]; ok {
		c.hide(old.handle)
		delete(c.shown, ref)
	}
	if handle := c.show(chatNotification(signIn, detail, labels)); handle != "" {
		message, _ := detail["message_id"].(float64)
		c.shown[ref] = shownChat{handle: handle, message: message}
	}
}

// settled withdraws a chat's notification unless its message is among those
// left, or those of an account that is gone.
func (c *chatNotifications) settled(signIn string, detail map[string]any) {
	gone := chatOf(signIn, detail)
	left, _ := detail["left"].([]any)
	c.mu.Lock()
	defer c.mu.Unlock()
	for ref, shown := range c.shown {
		if ref == gone && !slices.Contains(left, any(shown.message)) ||
			gone.chat == 0 && ref.signIn == gone.signIn && ref.account == gone.account {
			c.hide(shown.handle)
			delete(c.shown, ref)
		}
	}
}

// of are the ones on screen from signIn.
func (c *chatNotifications) of(signIn string) map[chatRef]shownChat {
	c.mu.Lock()
	defer c.mu.Unlock()
	found := map[chatRef]shownChat{}
	for ref, shown := range c.shown {
		if ref.signIn == signIn {
			found[ref] = shown
		}
	}
	return found
}

// withdraw withdraws those of before that are still on screen, but for the ones
// kept.
func (c *chatNotifications) withdraw(before map[chatRef]shownChat, kept map[chatRef]bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	for ref, shown := range before {
		if c.shown[ref] == shown && !kept[ref] {
			c.hide(shown.handle)
			delete(c.shown, ref)
		}
	}
}

// watchChatNotifications handles chat events in order, off the sidecar's read
// loop, which showing a notification could hold up.
func (a *App) watchChatNotifications() chan<- func(*chatNotifications) {
	work := make(chan func(*chatNotifications), 256)
	go func() {
		chats := &chatNotifications{
			shown: map[chatRef]shownChat{},
			show:  a.showNotification,
			hide:  a.hideNotification,
		}
		for step := range work {
			step(chats)
		}
	}()
	return work
}

// handleChatEvent notifies of a chat event of signIn's, or withdraws what it
// settles.
func (a *App) handleChatEvent(signIn, name string, detail any) {
	m, ok := detail.(map[string]any)
	if !ok {
		return
	}
	if name == "chat.arrived" {
		a.queueChatStep(name, func(c *chatNotifications) { c.arrived(signIn, m, a.currentNativeLabels()) })
	} else {
		a.queueChatStep(name, func(c *chatNotifications) { c.settled(signIn, m) })
	}
}

func (a *App) queueChatStep(name string, step func(*chatNotifications)) {
	a.chatNotificationsOnce.Do(func() { a.chatNotifications = a.watchChatNotifications() })
	select {
	case a.chatNotifications <- step:
	default:
		a.logf("%s: too many notifications at once", name)
	}
}

// maxReadBack bounds the messages looked through for one that is on screen.
const maxReadBack = 200

// withdrawSettledChats withdraws the notifications that `chat.settled` events
// would have, had they reached this app.
func (s *serverSession) withdrawSettledChats() {
	signIn := s.profile.TokenKey
	s.app.queueChatStep("chat.list", func(c *chatNotifications) {
		before := c.of(signIn)
		if len(before) == 0 {
			return
		}
		// Not waited for here: other notifications go on.
		go func() {
			kept, err := s.chatsStillNews(before)
			if err != nil {
				return
			}
			s.app.queueChatStep("chat.list", func(c *chatNotifications) { c.withdraw(before, kept) })
		}()
	})
}

// chatsStillNews are those of shown that the user would still want to hear of,
// as the core has it (ChatStore::is_news): the message is unread, its chat is
// neither muted nor archived, and its account neither muted nor paused.
func (s *serverSession) chatsStillNews(shown map[chatRef]shownChat) (map[chatRef]bool, error) {
	accounts, err := s.chatRows("chat.accounts", "accounts", map[string]any{})
	if err != nil {
		return nil, err
	}
	silent := map[string]bool{}
	for _, account := range accounts {
		id, _ := account["id"].(string)
		muted, _ := account["muted"].(bool)
		paused, _ := account["paused"].(bool)
		silent[id] = muted || paused
	}
	// Leaves out the archived ones.
	chats, err := s.chatRows("chat.list", "chats", map[string]any{})
	if err != nil {
		return nil, err
	}
	news := map[chatRef]bool{}
	for _, chat := range chats {
		ref := chatOf(s.profile.TokenKey, map[string]any{"account_id": chat["account_id"], "chat_id": chat["id"]})
		on, ok := shown[ref]
		unread, _ := chat["unread"].(float64)
		if quiet, _ := chat["muted"].(bool); !ok || quiet || silent[ref.account] || unread <= 0 {
			continue
		}
		if only, _ := chat["mentions_only"].(bool); only {
			// The service may count only mentions, so the count doesn't tell
			// how far back the unread messages go.
			mentions, _ := chat["unread_mentions"].(float64)
			news[ref] = mentions > 0
			continue
		}
		messages, err := s.chatRows("chat.messages", "messages", map[string]any{
			"account_id": ref.account, "chat_id": ref.chat, "limit": min(int(unread)+20, maxReadBack),
		})
		// One that can't be looked up stays, without holding up the others.
		news[ref] = err != nil || isUnread(messages, on.message, int(unread))
	}
	return news, nil
}

// isUnread is whether message is among the unread ones of a chat's messages,
// newest first. One that can't be told is taken to be.
func isUnread(messages []map[string]any, message float64, unread int) bool {
	for _, row := range messages {
		if row["id"] == any(message) {
			return true
		}
		// Somebody joining is no message.
		if outgoing, _ := row["outgoing"].(bool); outgoing || row["notice"] != nil {
			continue
		}
		if unread--; unread <= 0 {
			return false
		}
	}
	return true
}

// chatRows are the rows the server answers method with, under key.
func (s *serverSession) chatRows(method, key string, params map[string]any) ([]map[string]any, error) {
	answer, err := s.call(s.ctx, method, params)
	if err != nil {
		return nil, err
	}
	fields, _ := answer.(map[string]any)
	list, ok := fields[key].([]any)
	if !ok {
		return nil, fmt.Errorf("%s: unreadable answer", method)
	}
	rows := make([]map[string]any, 0, len(list))
	for _, row := range list {
		if row, ok := row.(map[string]any); ok {
			rows = append(rows, row)
		}
	}
	return rows, nil
}
