package meron

import (
	"encoding/json"
	"strings"
	"time"
)

const reminderNotificationAccount = "__meron_reminder__"

type reminder struct {
	Key   string `json:"key"`
	Kind  string `json:"kind"`
	Title string `json:"title"`
	Body  string `json:"body"`
	At    int64  `json:"at"`
	// ThreadID is the mail a task was made from, which a click opens.
	ThreadID string `json:"thread_id"`
}

// Runs while Meron is open, including when its window is hidden in the tray.
// The core keeps delivery receipts across restarts and revalidates on claim.
func (a *App) runReminders() {
	tick := time.NewTicker(30 * time.Second)
	defer tick.Stop()
	for {
		a.deliverDueReminders(time.Now().Unix())
		select {
		case <-a.ctx.Done():
			return
		case <-tick.C:
		}
	}
}

// reminderOpensMail says whether a reminder's click opens mail: its target is
// a thread id then, and else only the reminder's kind.
func reminderOpensMail(target string) bool { return strings.Contains(target, "#") }

// showReminder raises the notification of r, a reminder of profile's, and
// returns its handle.
func (a *App) showReminder(r reminder, profile string) string {
	labels := a.currentNativeLabels()
	body := labels.calendar
	if r.Kind == "tasks" {
		body = labels.tasks
	}
	if r.Body != "" {
		body += " · " + r.Body
	}
	target := r.Kind
	if reminderOpensMail(r.ThreadID) {
		target = profileNotificationThread(profile, r.ThreadID)
	}
	return a.showNotification(notification{title: r.Title, body: body, account: reminderNotificationAccount, threadID: target})
}

// deliverServerReminder raises the notification of a server profile's
// `reminder.due` event: its server planned and claimed it.
func (a *App) deliverServerReminder(detail any, profile string) {
	data, err := json.Marshal(detail)
	if err != nil {
		return
	}
	var r reminder
	if json.Unmarshal(data, &r) != nil || r.Key == "" {
		return
	}
	// Off the event stream: the platform's call can block briefly.
	go a.showReminder(r, profile)
}

func (a *App) deliverDueReminders(now int64) {
	if a.sidecar == nil || !a.sidecar.Started() {
		return
	}
	// In the web version a reminder is shown by a browser tab; with none open
	// it stays due, unclaimed, until one is.
	if serverMode && webNotifications.tab() == "" {
		return
	}
	result, err := a.sidecar.Call("reminders.list", map[string]any{"due_only": true})
	if err != nil {
		a.logf("reminders: %v", err)
		return
	}
	data, err := json.Marshal(result)
	if err != nil {
		return
	}
	var plan struct {
		Reminders []reminder `json:"reminders"`
	}
	if json.Unmarshal(data, &plan) != nil {
		return
	}
	for _, r := range plan.Reminders {
		if r.At > now {
			break
		}
		// Checked again for each, so a tab gone mid-batch leaves the rest due.
		if serverMode && webNotifications.tab() == "" {
			return
		}
		result, err := a.sidecar.Call("reminders.claim", map[string]any{"key": r.Key})
		if err != nil {
			a.logf("claim reminder: %v", err)
			continue
		}
		data, err := json.Marshal(result)
		if err != nil {
			continue
		}
		var claim struct {
			Reminder *reminder `json:"reminder"`
		}
		if json.Unmarshal(data, &claim) != nil || claim.Reminder == nil {
			continue
		}
		r = *claim.Reminder
		handle := a.showReminder(r, localProfileID)
		// The tab found before claiming may have gone since; the claim stands.
		if serverMode && handle == "" {
			a.logf("reminder %s claimed with no browser tab to show it", r.Key)
		}
	}
}
