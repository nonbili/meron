package meron

import (
	"encoding/json"
	"errors"
	"strings"

	"meron/internal/desktopruntime"
)

type mcpOpenArgs struct {
	ThreadID  string `json:"thread_id" jsonschema:"Exact thread ID returned by search_messages or read_thread"`
	MessageID string `json:"message_id,omitempty" jsonschema:"A message in the thread to scroll to and expand: its id or its message_id from read_thread. Omit to open the conversation as usual."`
	Window    string `json:"window,omitempty" jsonschema:"main (default) shows it in Meron's main window; new opens a separate reader window"`
}

// How many conversation pages open_message reads looking for message_id:
// enough for any real thread, while a bad cursor cannot loop forever.
const mcpOpenMaxPages = 40

type mcpThreadPage struct {
	Messages []struct {
		ID        string `json:"id"`
		MessageID string `json:"message_id"`
		Subject   string `json:"subject"`
		Date      int64  `json:"date"`
	} `json:"messages"`
	NextCursor string `json:"next_cursor"`
}

func mcpSameMessageID(a, b string) bool {
	trim := func(s string) string { return strings.Trim(strings.TrimSpace(s), "<>") }
	return a != "" && b != "" && trim(a) == trim(b)
}

// openMessage checks that the conversation (and the message, when one is
// named) is still there, then shows it. Reading pages here marks nothing read;
// the UI marks what the user then views, as it does for any click.
func (s *mcpService) openMessage(a mcpOpenArgs) (any, error) {
	if mcpThreadAccount(a.ThreadID) == "" {
		return nil, errors.New("Invalid thread ID")
	}
	window := a.Window
	if window == "" {
		window = "main"
	}
	if window != "main" && window != "new" {
		return nil, errors.New("window must be main or new")
	}
	if s.app.sidecar == nil || !s.app.sidecar.Started() {
		return nil, s.app.engineUnavailable()
	}
	target, subject := "", ""
	cursor := ""
	seen := map[string]bool{}
	for page := range mcpOpenMaxPages {
		params := map[string]any{"thread_id": a.ThreadID, "limit": mcpSearchLimit}
		if cursor != "" {
			params["before_cursor"] = cursor
		}
		res, err := s.app.coreCommand("mail.threadRead", params)
		if err != nil {
			return nil, err
		}
		data, err := json.Marshal(res)
		if err != nil {
			return nil, err
		}
		var result mcpThreadPage
		if err := json.Unmarshal(data, &result); err != nil {
			return nil, err
		}
		if page == 0 {
			if len(result.Messages) == 0 {
				return nil, errors.New("Thread not found; it may have been moved or deleted since it was found")
			}
			newest := result.Messages[0]
			for _, m := range result.Messages {
				if m.Date > newest.Date {
					newest = m
				}
			}
			subject = newest.Subject
		}
		for _, m := range result.Messages {
			if a.MessageID != "" && (m.ID == a.MessageID || mcpSameMessageID(m.MessageID, a.MessageID)) {
				target = m.ID
			}
		}
		if a.MessageID == "" || target != "" {
			break
		}
		seen[cursor] = true
		cursor = result.NextCursor
		if cursor == "" || seen[cursor] {
			break
		}
	}
	if a.MessageID != "" && target == "" {
		return nil, errors.New("Message not found in this thread; it may have been moved or deleted")
	}
	if err := s.app.showThreadFromMCP(a.ThreadID, target, window, subject); err != nil {
		return nil, err
	}
	return map[string]any{"opened": true}, nil
}

func (a *App) showThreadFromMCP(threadID, messageID, window, subject string) error {
	if a.openThreadForMCP != nil {
		return a.openThreadForMCP(threadID, messageID, window, subject)
	}
	if a.runtimeContext() == nil || a.quitting.Load() {
		return errors.New("Meron's window is not ready")
	}
	if window == "new" {
		payload := map[string]any{"thread_id": threadID, "subject": subject}
		if messageID != "" {
			// The same snapshot a tab carries into its own window: the message
			// open and scrolled to the top, its older pages loaded first.
			payload["view"] = map[string]any{
				"overrides":       map[string]bool{messageID: true},
				"expandAll":       nil,
				"unreadOnArrival": []string{},
				"wasNewest":       []string{},
				"scroll":          map[string]any{"messageId": messageID, "offset": 0, "atBottom": false},
				"revealedRemote":  []string{},
			}
		}
		// A reader already showing the thread is only brought forward, keeping
		// its view; it is told to jump instead. One still closing reopens with
		// the snapshot above.
		a.composeMu.Lock()
		existing := a.threadWindows[threadID]
		closing := existing != nil && (existing.closeInProgress || existing.closing.Load())
		loading := existing != nil && !closing && !existing.ready
		reused := existing != nil && !closing && existing.ready
		a.composeMu.Unlock()
		if loading && messageID != "" {
			return errors.New("The reader window for this thread is still loading; try again in a moment")
		}
		session, err := a.openThreadWindow(payload)
		if err == nil && reused && messageID != "" {
			desktopruntime.EventsEmit(a.ctx, "threadWindow.jumpToMessage", map[string]any{"session": session, "message_id": messageID})
		}
		return err
	}
	// The main window's listeners are up once it has taken the notification
	// clicks that came before them; an event sent sooner would be lost.
	a.notificationClickMu.Lock()
	listening := a.notificationClickListened
	a.notificationClickMu.Unlock()
	if !listening {
		return errors.New("Meron is still starting; try again in a moment")
	}
	a.showMainWindow()
	desktopruntime.EventsEmit(a.ctx, "mcp.openThread", map[string]any{"thread_id": threadID, "message_id": messageID})
	return nil
}
