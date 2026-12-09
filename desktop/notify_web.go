package meron

import (
	"context"
	"slices"
	"strconv"
	"sync"
	"time"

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

// webNotificationRun tells this server run's notification tags from the last
// run's, which a tab open across a restart may still show.
var webNotificationRun = strconv.FormatInt(time.Now().UnixNano(), 36)

var webNotifications = &webNotificationState{
	emit:      func(name string, data any) { wailsRuntime.EventsEmit(context.Background(), name, data) },
	connected: func(client string) bool { return application.GetBrowserWindow(client) != nil },
}

// maxWebNotificationTabs bounds the tabs remembered: a tab that closed is
// only passed over, as it may be one reconnecting, so the list is cut instead.
const maxWebNotificationTabs = 32

// subscribe signs a tab up. With latest, the tab becomes the one notified (a
// tab the user turned to); without, a tab already signed up keeps its place,
// for a tab that only renews its sign-up.
func (s *webNotificationState) subscribe(client string, latest bool) {
	if client == "" {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if !latest && slices.Contains(s.tabs, client) {
		return
	}
	s.dropLocked(client)
	s.tabs = append(s.tabs, client)
	if over := len(s.tabs) - maxWebNotificationTabs; over > 0 {
		s.tabs = s.tabs[over:]
	}
}

// webNotificationClient is the tab signing up or off. A call names its tab
// only once the tab's event connection is open, and a tab signs up as it
// loads, often before that: so the tab also sends its own id.
func webNotificationClient(ctx context.Context, payload map[string]any) string {
	if client := webClientOf(ctx); client != "" {
		return client
	}
	client, _ := payload["client"].(string)
	return client
}

// unsubscribe forgets a tab, such as one whose browser no longer lets it show
// notifications.
func (s *webNotificationState) unsubscribe(client string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.dropLocked(client)
}

func (s *webNotificationState) dropLocked(client string) {
	s.tabs = slices.DeleteFunc(s.tabs, func(tab string) bool { return tab == client })
}

// tab is the most recently signed-up tab that is connected, or "" for none.
// A tab that is not is kept: its event connection may be coming back (after
// sleep, a network change or a server restart), under the same client id.
func (s *webNotificationState) tab() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	for i := len(s.tabs) - 1; i >= 0; i-- {
		if s.connected(s.tabs[i]) {
			return s.tabs[i]
		}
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
	handle := "web-" + webNotificationRun + "-" + strconv.FormatUint(s.next, 10)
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
