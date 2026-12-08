package meron

import (
	"context"
	"strconv"
	"sync"

	"github.com/wailsapp/wails/v3/pkg/application"

	wailsRuntime "meron/internal/desktopruntime"
)

// The web version runs on a server, where native notifications would pop up
// on the server's screen, if anywhere. Instead, a browser tab that may show
// notifications signs up for them, and each notification goes to one such tab
// that is still open. With none open, new mail goes unannounced (it stays
// unread in the list) and reminders wait until a tab signs up.

const (
	webNotifyEvent      = "web.notify"
	webNotifyCloseEvent = "web.notifyClose"
)

type webNotificationState struct {
	mu   sync.Mutex
	emit func(name string, data any)
	// connected tells whether a tab is still open.
	connected func(client string) bool
	// Tabs that signed up, oldest first.
	tabs []string
	next uint64
}

var webNotifications = &webNotificationState{
	emit:      func(name string, data any) { wailsRuntime.EventsEmit(context.Background(), name, data) },
	connected: func(client string) bool { return application.GetBrowserWindow(client) != nil },
}

// subscribe signs a tab up; a tab signing up again moves to the end.
func (s *webNotificationState) subscribe(client string) {
	if client == "" {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	s.dropLocked(client)
	s.tabs = append(s.tabs, client)
}

func (s *webNotificationState) dropLocked(client string) {
	for i, tab := range s.tabs {
		if tab == client {
			s.tabs = append(s.tabs[:i], s.tabs[i+1:]...)
			return
		}
	}
}

// tab is the most recently signed-up tab that is still open, or "" for none.
// Closed tabs are forgotten on the way.
func (s *webNotificationState) tab() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	for len(s.tabs) > 0 {
		last := s.tabs[len(s.tabs)-1]
		if s.connected(last) {
			return last
		}
		s.tabs = s.tabs[:len(s.tabs)-1]
	}
	return ""
}

// deliver shows a notification in one open tab and returns its handle, or ""
// when no tab can show it.
func (s *webNotificationState) deliver(n notification) string {
	client := s.tab()
	if client == "" {
		return ""
	}
	s.mu.Lock()
	s.next++
	handle := "web-" + strconv.FormatUint(s.next, 10)
	s.mu.Unlock()
	s.emit(webNotifyEvent, map[string]any{
		"client":   client,
		"tag":      handle,
		"title":    n.title,
		"body":     n.body,
		"account":  n.account,
		"threadId": n.threadID,
	})
	return handle
}

// withdraw closes a notification in whichever tab shows it.
func (s *webNotificationState) withdraw(handle string) {
	s.emit(webNotifyCloseEvent, map[string]any{"tag": handle})
}

// showNotification shows a notification where the user is: the desktop's own
// notifications, or a browser tab in the web version.
func (a *App) showNotification(n notification) string {
	if serverMode {
		return webNotifications.deliver(n)
	}
	return a.deliverNotification(n)
}

func (a *App) hideNotification(handle string) {
	if serverMode {
		webNotifications.withdraw(handle)
		return
	}
	a.withdrawNotification(handle)
}
