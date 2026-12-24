package meron

import (
	"encoding/json"
	"time"
)

const reminderNotificationAccount = "__meron_reminder__"

type reminder struct {
	Key   string `json:"key"`
	Kind  string `json:"kind"`
	Title string `json:"title"`
	Body  string `json:"body"`
	At    int64  `json:"at"`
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

// showReminder raises r's notification, and returns its handle.
func (a *App) showReminder(r reminder) string {
	labels := a.currentNativeLabels()
	body := labels.calendar
	if r.Kind == "tasks" {
		body = labels.tasks
	}
	if r.Body != "" {
		body += " · " + r.Body
	}
	return a.showNotification(notification{title: r.Title, body: body, account: reminderNotificationAccount, threadID: r.Kind})
}

// deliverServerReminder raises the notification of a server profile's
// `reminder.due` event: its server planned and claimed it.
func (a *App) deliverServerReminder(detail any) {
	data, err := json.Marshal(detail)
	if err != nil {
		return
	}
	var r reminder
	if json.Unmarshal(data, &r) != nil || r.Key == "" {
		return
	}
	// Off the event stream: the platform's call can block briefly.
	go a.showReminder(r)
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
		handle := a.showReminder(r)
		// The tab found before claiming may have gone since; the claim stands.
		if serverMode && handle == "" {
			a.logf("reminder %s claimed with no browser tab to show it", r.Key)
		}
	}
}
