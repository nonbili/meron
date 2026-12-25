package main

import (
	"bufio"
	"context"
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// reminderCore is a worker with the reminders in the profile's file due, one
// a line: each worker.reminders claims the first. Its time zone is in the
// file zone.
const reminderCore = `#!/bin/sh
IFS= read -r bootstrap
printf '%s' "$TZ" > "$HOME/zone"
echo '{"event":"ready"}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\),"method".*/\1/p')
  case "$line" in
    *'"worker.reminders"'*)
      echo ask >> "$HOME/asks"
      due=; next=null
      if [ -s "$HOME/due" ]; then
        due=$(head -n 1 "$HOME/due"); sed -i 1d "$HOME/due"
        [ -s "$HOME/due" ] && next=$(date +%s)
      fi
      echo "{\"id\":$id,\"result\":{\"due\":[$due],\"next\":$next}}" ;;
    *'"worker.remindersStill"'*)
      echo "{\"id\":$id,\"result\":{\"keys\":[\"missed\"]}}" ;;
    *'"tasks.create"'*)
      echo "{\"id\":$id,\"result\":{\"ok\":true}}"
      echo '{"event":"tasks.changed","detail":{"method":"tasks.create"}}' ;;
    *) echo "{\"id\":$id,\"result\":{\"ok\":true}}" ;;
  esac
done
`

func workerFile(data, user, name string) string {
	raw, _ := os.ReadFile(filepath.Join(workerHome(profileDir(data, user)), name))
	return string(raw)
}

// fallDue has the fake core's next claims find a reminder of each title.
func fallDue(t *testing.T, data, user string, titles ...string) {
	t.Helper()
	home := workerHome(profileDir(data, user))
	if err := os.MkdirAll(home, 0o700); err != nil {
		t.Fatal(err)
	}
	var lines strings.Builder
	for _, title := range titles {
		lines.WriteString(`{"key":"task:` + title + `:1","kind":"tasks","item_id":"1","title":"` + title + `","body":"","at":1}` + "\n")
	}
	if err := os.WriteFile(filepath.Join(home, "due"), []byte(lines.String()), 0o600); err != nil {
		t.Fatal(err)
	}
}

func remind(t *testing.T, g *gateway) {
	g.srv.reminders.settle = 50 * time.Millisecond
	ctx, stop := context.WithCancel(context.Background())
	t.Cleanup(stop)
	go g.srv.runReminders(ctx)
}

// events streams client's events to the channel returned until ended.
func (g *gateway) events(client *http.Client, query string) (lines chan string, end func()) {
	g.t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	request, _ := http.NewRequestWithContext(ctx, http.MethodGet, g.server.URL+"/api/events"+query, nil)
	response, err := client.Do(request)
	if err != nil || response.StatusCode != http.StatusOK {
		g.t.Fatalf("events: %v %v", response, err)
	}
	lines = make(chan string, 32)
	go func() {
		defer func() { _ = response.Body.Close() }()
		scanner := bufio.NewScanner(response.Body)
		for scanner.Scan() {
			if line, ok := strings.CutPrefix(scanner.Text(), "data: "); ok {
				lines <- line
			}
		}
	}()
	g.t.Cleanup(cancel)
	return lines, cancel
}

func waitReminder(t *testing.T, lines chan string, title string) {
	t.Helper()
	deadline := time.After(10 * time.Second)
	for {
		select {
		case line := <-lines:
			if !strings.Contains(line, `"reminder.due"`) {
				continue
			}
			if !strings.Contains(line, `"title":"`+title+`"`) {
				t.Fatalf("reminder: %s, want %s", line, title)
			}
			return
		case <-deadline:
			t.Fatalf("no reminder of %s", title)
		}
	}
}

// Reminders are claimed only once an open app says it shows them, those that
// fell due before included, and again as tasks change.
func TestRemindersWaitForAnAppThatShowsThem(t *testing.T) {
	data := t.TempDir()
	g := newGateway(t, scriptCore(t, reminderCore), func(cfg *Config) { cfg.Data = data })
	remind(t, g)
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	fallDue(t, data, user, "Tide tables", "Harbour dues")

	silent, end := g.events(client, "")
	if status, body := g.invoke(client, "tasks.create", map[string]any{"title": "x"}); status != http.StatusOK {
		t.Fatalf("tasks.create: %d %s", status, body)
	}
	time.Sleep(300 * time.Millisecond)
	if asks := workerFile(data, user, "asks"); asks != "" {
		t.Fatal("reminders claimed with no app to show them")
	}
	end()

	lines, end := g.events(client, "?reminders=1")
	waitReminder(t, lines, "Tide tables")
	waitReminder(t, lines, "Harbour dues")
	fallDue(t, data, user, "Paint the hull")
	if status, _ := g.invoke(client, "tasks.create", map[string]any{"title": "x"}); status != http.StatusOK {
		t.Fatal("tasks.create")
	}
	waitReminder(t, lines, "Paint the hull")
	end()
	eventually(t, "the app gone", func() bool { return g.srv.reminders.session(user) == nil })
	for len(silent) > 0 {
		if line := <-silent; strings.Contains(line, "reminder.due") {
			t.Fatalf("an app gone heard %s", line)
		}
	}
}

// A device that shows reminders has them pushed, with nobody signed in, after
// a restart too; one from before it could isn't sent any.
func TestRemindersArePushed(t *testing.T) {
	f := newIdleServer(t)
	data, core := t.TempDir(), scriptCore(t, reminderCore)
	g := pushGateway(t, f, core, data)
	remind(t, g)
	device := newTestDevice(t)
	service, got := pushService(t, device, func() string { return g.srv.pusher.vapid.publicKey() })
	status, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret","device":"Ada's phone"}`)
	if status != http.StatusOK {
		t.Fatalf("sign-in: %d %v", status, out)
	}
	user := g.userID("user1@mail.localhost")
	fallDue(t, data, user, "Tide tables")

	old := device.registration(service.URL + "/up/1")
	if status, out := g.appRequest("POST", "/api/call", out["token"], old, nil); status != http.StatusOK {
		t.Fatalf("push.register: %d %s", status, out["error"])
	}
	time.Sleep(300 * time.Millisecond)
	if asks := workerFile(data, user, "asks"); asks != "" {
		t.Fatal("reminders claimed for a device that shows none")
	}
	now := strings.Replace(old, `"params":{`, `"params":{"reminders":true,`, 1)
	if now == old {
		t.Fatalf("registration: %s", old)
	}
	if status, out := g.appRequest("POST", "/api/call", out["token"], now, nil); status != http.StatusOK {
		t.Fatalf("push.register: %d %s", status, out["error"])
	}
	waitPush(t, got, `"title":"Tide tables"`)

	g.srv.watchers.stop()
	g.server.Close()
	fallDue(t, data, user, "Harbour dues")
	g = pushGateway(t, f, core, data)
	remind(t, g)
	waitPush(t, got, `"event":"reminder.due"`)
}

func TestWorkersRunInTheUsersTimeZone(t *testing.T) {
	data := t.TempDir()
	g := newGateway(t, scriptCore(t, reminderCore), func(cfg *Config) { cfg.Data = data })
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	for _, zone := range []string{"", "Local", "Mars/Olympus", "../../etc/passwd", "/etc/localtime"} {
		if status, _ := g.invoke(client, "user.setTimeZone", map[string]any{"time_zone": zone}); status != http.StatusUnprocessableEntity {
			t.Fatalf("time zone %q: %d", zone, status)
		}
	}
	for _, zone := range []string{"Asia/Tokyo", "America/New_York"} {
		if status, body := g.invoke(client, "user.setTimeZone", map[string]any{"time_zone": zone}); status != http.StatusOK {
			t.Fatalf("time zone %s: %d %s", zone, status, body)
		}
		if status, _ := g.invoke(client, "tasks.lists", nil); status != http.StatusOK {
			t.Fatal("tasks.lists")
		}
		if got := workerFile(data, user, "zone"); got != zone {
			t.Fatalf("worker in %q, want %q", got, zone)
		}
	}
}

// A stream that dropped, with a reminder sent on it that never arrived, has it
// on the app's next, which says where the last one ended; an app just opened
// has none of the old.
func TestRemindersAreSentAgainToAStreamThatDropped(t *testing.T) {
	g := newGateway(t, scriptCore(t, reminderCore))
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	open := func(last string) (id string, lines *bufio.Scanner) {
		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		t.Cleanup(cancel)
		request, _ := http.NewRequestWithContext(ctx, http.MethodGet, g.server.URL+"/api/events?reminders=1", nil)
		if last != "" {
			request.Header.Set("Last-Event-ID", last)
		}
		response, err := client.Do(request)
		if err != nil || response.StatusCode != http.StatusOK {
			t.Fatalf("events: %v %v", response, err)
		}
		t.Cleanup(func() { _ = response.Body.Close() })
		lines = bufio.NewScanner(response.Body)
		for lines.Scan() {
			if id, ok := strings.CutPrefix(lines.Text(), "id: "); ok {
				return id, lines
			}
		}
		t.Fatal("no id")
		return "", nil
	}
	next := func(lines *bufio.Scanner) string {
		for lines.Scan() {
			if data, ok := strings.CutPrefix(lines.Text(), "data: "); ok {
				return data
			}
		}
		t.Fatal("the stream ended")
		return ""
	}
	first, _ := open("")
	for _, key := range []string{"done since", "missed"} {
		g.srv.reminders.send(user, key, []byte(`{"event":"reminder.due","detail":{"key":"`+key+`"}}`), func(string, []byte) {})
	}
	again, lines := open(first)
	if again != first {
		t.Fatalf("the stream starts from %s, not %s", again, first)
	}
	if line := next(lines); !strings.Contains(line, `"missed"`) {
		t.Fatalf("sent %s", line)
	}
	// Days old, it is let go.
	g.srv.reminders.mu.Lock()
	for i := range g.srv.reminders.sent[user] {
		g.srv.reminders.sent[user][i].id -= int64(3 * remindersKept)
	}
	g.srv.reminders.mu.Unlock()
	if _, missed := g.srv.reminders.missed(user, 1, func() {}); len(missed) != 0 {
		t.Fatalf("sent again days later: %v", missed)
	}
	_, lines = open("")
	g.srv.events.publish(user, []byte(`{"event":"mail.synced","detail":{}}`))
	if line := next(lines); strings.Contains(line, `"missed"`) {
		t.Fatal("an app just opened was sent an old reminder")
	}
}

// A zone under the name browsers still give it is the one it is today, where
// the machine doesn't have it under that.
func TestRenamedTimeZones(t *testing.T) {
	for old, now := range renamedZones {
		if !validTimeZone(old) || !validTimeZone(now) {
			t.Errorf("%s, now %s: not both zones", old, now)
		}
	}
	g := newGateway(t, scriptCore(t, reminderCore))
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	if status, body := g.invoke(client, "user.setTimeZone", map[string]any{"time_zone": "Asia/Calcutta"}); status != http.StatusOK {
		t.Fatalf("user.setTimeZone: %d %s", status, body)
	}
	if zone := g.srv.users.timeZone(g.userID("ada@example.com")); zone != knownZone("Asia/Calcutta", machineHasZone) {
		t.Fatalf("kept %q", zone)
	}
	if zone := knownZone("Asia/Calcutta", func(string) bool { return false }); zone != "Asia/Kolkata" {
		t.Fatalf("a machine without the old name is given %q", zone)
	}
	if zone := knownZone("Europe/Kiev", func(name string) bool { return name == "Europe/Kiev" }); zone != "Europe/Kiev" {
		t.Fatalf("a machine without the new name is given %q", zone)
	}
}

func TestReminderSchedule(t *testing.T) {
	r := newReminders()
	now := time.Now()
	r.ask("ada")
	if wait, due := r.next(time.Now()); len(due) != 0 || wait > r.settle {
		t.Fatalf("asked before it settled: %v %v", wait, due)
	}
	later := now.Add(time.Minute)
	if _, due := r.next(later); len(due) != 1 {
		t.Fatal("not asked")
	}
	if _, due := r.next(later); len(due) != 0 {
		t.Fatal("asked twice at once")
	}
	soon := now.Add(30 * time.Second).Unix()
	r.asked("ada", &soon)
	if wait, due := r.next(now); len(due) != 0 || wait > 30*time.Second || wait < 28*time.Second {
		t.Fatalf("not at the next reminder: %v %v", wait, due)
	}
	// Changed while it was asked: what it said is out of date.
	r.next(later)
	r.ask("ada")
	r.asked("ada", nil)
	if wait, _ := r.next(time.Now()); wait > r.settle {
		t.Fatalf("a change missed: %v", wait)
	}
	r.next(later)
	r.failed("ada")
	if wait, due := r.next(time.Now()); len(due) != 0 || wait < 20*time.Second {
		t.Fatalf("tried again at once: %v %v", wait, due)
	}
	r.next(later)
	r.unseen("ada")
	if len(r.byUser) != 0 {
		t.Fatal("kept a user with nowhere to show reminders")
	}
}

// The real core: a task due now is reminded of in an open app.
func TestTheCoreReminds(t *testing.T) {
	g := newGateway(t, coreBinary(t), func(cfg *Config) { cfg.WorkerIdle = 5 * time.Second })
	remind(t, g)
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	lines, _ := g.events(client, "?reminders=1")
	eventually(t, "a first plan, from when reminders start", func() bool {
		g.srv.reminders.mu.Lock()
		defer g.srv.reminders.mu.Unlock()
		state := g.srv.reminders.byUser[g.userID("ada@example.com")]
		return state != nil && !state.busy && time.Until(state.at) > time.Minute
	})
	status, body := g.invoke(client, "tasks.create", map[string]any{
		"title": "Tide tables", "due_at": time.Now().Add(3 * time.Second).Unix(), "due_has_time": true,
	})
	if status != http.StatusOK || !json.Valid([]byte(body)) {
		t.Fatalf("tasks.create: %d %s", status, body)
	}
	waitReminder(t, lines, "Tide tables")
}
