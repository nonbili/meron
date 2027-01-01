package main

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

// outboxCore is a worker with an outbox of one message: when it is due is in
// the profile's file next, and each one sent is logged in sent, with the
// password the worker had.
const outboxCore = `#!/bin/sh
IFS= read -r bootstrap
echo '{"event":"ready"}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\),"method".*/\1/p')
  next=null
  case "$line" in
    *'"scheduled.create"'*) printf '%s' "$line" | sed -n 's/.*"send_at":\([0-9]*\).*/\1/p' > "$HOME/next" ;;
    *'"scheduled.cancel"'*) rm -f "$HOME/next" ;;
    *'"worker.outboxRun"'*)
      if [ -f "$HOME/next" ] && [ "$(cat "$HOME/next")" -le "$(date +%s)" ]; then
        rm "$HOME/next"
        printf '%s\n' "$bootstrap" | sed -n 's/.*"password":"\([^"]*\)".*/\1/p' >> "$HOME/sent"
      fi ;;
  esac
  [ -f "$HOME/next" ] && next=$(cat "$HOME/next")
  echo "{\"id\":$id,\"result\":{\"next\":$next}}"
done
`

// outboxGateway is a gateway on data with its scheduler running.
func outboxGateway(t *testing.T, core, data string, options ...func(*Config)) *gateway {
	t.Helper()
	g := newGateway(t, core, append([]func(*Config){func(cfg *Config) {
		cfg.Data = data
		cfg.Background = true
		cfg.AllowPrivateHosts = true
	}}, options...)...)
	if err := g.srv.enableBackground(g.keys); err != nil {
		t.Fatal(err)
	}
	ctx, stop := context.WithCancel(context.Background())
	t.Cleanup(stop)
	go g.srv.runOutbox(ctx)
	t.Cleanup(g.srv.watchers.stop)
	return g
}

func scriptCore(t *testing.T, script string) string {
	t.Helper()
	core := filepath.Join(t.TempDir(), "core")
	if err := os.WriteFile(core, []byte(script), 0o700); err != nil {
		t.Fatal(err)
	}
	return core
}

// invoke calls method with params as client, and returns the status and body.
func (g *gateway) invoke(client *http.Client, method string, params map[string]any) (int, string) {
	g.t.Helper()
	if params == nil {
		params = map[string]any{}
	}
	body, _ := json.Marshal(map[string]any{"method": method, "params": params})
	request, _ := http.NewRequest(http.MethodPost, g.server.URL+"/api/call", strings.NewReader(string(body)))
	request.Header.Set("X-Meron-Request", "1")
	response, err := client.Do(request)
	if err != nil {
		g.t.Fatal(err)
	}
	defer func() { _ = response.Body.Close() }()
	raw, _ := io.ReadAll(response.Body)
	return response.StatusCode, string(raw)
}

func eventually(t *testing.T, what string, ok func() bool) {
	t.Helper()
	for deadline := time.Now().Add(15 * time.Second); !ok(); time.Sleep(20 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatalf("never: %s", what)
		}
	}
}

func sentBy(data, user string) string {
	raw, _ := os.ReadFile(filepath.Join(workerHome(profileDir(data, user)), "sent"))
	return strings.TrimSpace(string(raw))
}

func TestMailToSendLaterGoesOnceSignedOut(t *testing.T) {
	data := t.TempDir()
	g := outboxGateway(t, scriptCore(t, outboxCore), data)
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	if g.srv.background.has(user) {
		t.Fatal("credentials kept before any mail waits")
	}
	status, body := g.invoke(client, "scheduled.create", map[string]any{"to": "bob@example.com", "send_at": time.Now().Unix() + 3})
	if status != http.StatusOK {
		t.Fatalf("scheduled.create: %d %s", status, body)
	}
	if !g.srv.background.has(user) || !g.srv.outbox.has(user) {
		t.Fatal("nothing kept to send with")
	}
	request, _ := http.NewRequest(http.MethodPost, g.server.URL+"/sign-out", nil)
	response, err := client.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	_ = response.Body.Close()
	if !g.srv.background.has(user) {
		t.Fatal("signing out dropped the credentials of mail that waits")
	}
	if got := sentBy(data, user); got != "" {
		t.Fatalf("sent too early: %q", got)
	}
	eventually(t, "the message sent", func() bool { return sentBy(data, user) == "user1password" })
	eventually(t, "the credentials destroyed", func() bool { return !g.srv.background.has(user) })
	if _, err := os.Stat(g.srv.outbox.path(user)); err == nil {
		t.Fatal("the outbox's file stayed")
	}
}

func TestMailToSendLaterSurvivesARestart(t *testing.T) {
	data, core := t.TempDir(), scriptCore(t, outboxCore)
	first := newGateway(t, core, func(cfg *Config) { cfg.Data, cfg.Background, cfg.AllowPrivateHosts = data, true, true })
	if err := first.srv.enableBackground(first.keys); err != nil {
		t.Fatal(err)
	}
	client := first.client()
	first.signIn(client, "ada@example.com", "user1password")
	user := first.userID("ada@example.com")
	// No scheduler runs in this one: it is as if stopped until the mail is due.
	if status, body := first.invoke(client, "scheduled.create", map[string]any{"to": "bob@example.com", "send_at": time.Now().Unix() + 1}); status != http.StatusOK {
		t.Fatalf("scheduled.create: %d %s", status, body)
	}
	first.pool.Stop(user)
	eventually(t, "its worker gone", func() bool { return !hasWorker(first.pool, user) })
	outboxGateway(t, core, data)
	eventually(t, "the message sent", func() bool { return sentBy(data, user) == "user1password" })
}

func TestTakingBackTheLastMessageEndsBackgroundWork(t *testing.T) {
	g := outboxGateway(t, scriptCore(t, outboxCore), t.TempDir())
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	g.invoke(client, "scheduled.create", map[string]any{"to": "bob@example.com", "send_at": time.Now().Unix() + 3600})
	if !g.srv.background.has(user) {
		t.Fatal("nothing kept to send with")
	}
	if status, body := g.invoke(client, "scheduled.cancel", map[string]any{"id": "x"}); status != http.StatusOK {
		t.Fatalf("scheduled.cancel: %d %s", status, body)
	}
	eventually(t, "the credentials destroyed", func() bool { return !g.srv.background.has(user) && !g.srv.outbox.has(user) })
}

func TestSendLaterIsOffWithoutBackgroundWork(t *testing.T) {
	g := outboxGateway(t, scriptCore(t, outboxCore), t.TempDir(), func(cfg *Config) { cfg.Background = false })
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	for method := range schedules {
		if status, _ := g.invoke(client, method, map[string]any{"send_at": time.Now().Unix() + 60}); status != http.StatusForbidden {
			t.Errorf("%s: %d, want refused", method, status)
		}
		if slices.Contains(g.srv.serverInfo().Commands, method) {
			t.Errorf("%s is offered", method)
		}
	}
	if g.srv.background.has(g.userID("ada@example.com")) {
		t.Error("credentials kept")
	}
	// What waits from before can still be seen and taken back.
	for _, method := range []string{"scheduled.list", "scheduled.cancel"} {
		if status, body := g.invoke(client, method, nil); status != http.StatusOK {
			t.Errorf("%s: %d %s", method, status, body)
		}
	}
	// The scheduler's own commands are no client's.
	for _, method := range []string{outboxRun, outboxNext} {
		if status, _ := g.invoke(client, method, nil); status != http.StatusForbidden {
			t.Errorf("%s: %d, want refused", method, status)
		}
	}
}

// A user whose background work alone is off isn't offered it either.
func TestSendLaterIsOfferedPerUser(t *testing.T) {
	g := outboxGateway(t, scriptCore(t, outboxCore), t.TempDir())
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	offered := func() bool {
		status, body := g.invoke(client, "system.check", nil)
		if status != http.StatusOK {
			t.Fatalf("system.check: %d %s", status, body)
		}
		return strings.Contains(body, `"send_later":true`) && strings.Contains(body, `"feeds_scheduled":true`)
	}
	if !offered() {
		t.Fatal("not offered")
	}
	users, user, off := g.srv.users, g.userID("ada@example.com"), false
	users.mu.Lock()
	record, err := users.load(user)
	if err == nil {
		record.Background = &off
		err = users.save(record)
	}
	users.mu.Unlock()
	if err != nil {
		t.Fatal(err)
	}
	if offered() {
		t.Fatal("offered to a user it is off for")
	}
	// Mail waiting from before has no credentials kept again as they sign in.
	if err := g.srv.outbox.begin(user, time.Now().Unix()+3600); err != nil {
		t.Fatal(err)
	}
	session := &Session{Email: "ada@example.com", User: user, Credentials: users.credentials(user, "user1password"), ended: g.srv.neverEnded}
	if g.srv.refreshBackground(session) || g.srv.background.has(user) {
		t.Fatal("credentials kept for a user background work is off for")
	}
}

// A client gone while its message is being queued doesn't have the gateway
// forget it.
func TestAMessageQueuedAfterItsClientLeftStillGoes(t *testing.T) {
	data := t.TempDir()
	// Slow to queue, answering other requests meanwhile, as the core does.
	slow := strings.Replace(outboxCore, `*'"scheduled.create"'*) `,
		`*'"scheduled.create"'*) (sleep 1; date +%s > "$HOME/next.new"; mv "$HOME/next.new" "$HOME/next"; echo "{\"id\":$id,\"result\":{}}") & continue ;;
    never) `, 1)
	g := outboxGateway(t, scriptCore(t, slow), data)
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	ctx, leave := context.WithTimeout(context.Background(), 500*time.Millisecond)
	defer leave()
	body := fmt.Sprintf(`{"method":"scheduled.create","params":{"to":"bob@example.com","send_at":%d}}`, time.Now().Unix()+1)
	request, _ := http.NewRequestWithContext(ctx, http.MethodPost, g.server.URL+"/api/call", strings.NewReader(body))
	request.Header.Set("X-Meron-Request", "1")
	if response, err := client.Do(request); err == nil {
		_ = response.Body.Close()
		t.Fatal("answered before the client left")
	}
	eventually(t, "the message sent", func() bool { return sentBy(data, user) == "user1password" })
}

func TestOutboxTakesUpOnlyWhatIsCurrent(t *testing.T) {
	data := t.TempDir()
	keys, err := loadKeys(filepath.Join(data, "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	user := strings.Repeat("ab", 16)
	if err := os.MkdirAll(profileDir(data, user), 0o700); err != nil {
		t.Fatal(err)
	}
	o := newOutbox(data, keys)
	now := time.Now()
	if err := o.begin(user, now.Unix()+100); err != nil {
		t.Fatal(err)
	}
	_, before, _ := o.tend(user, now)
	// Asked while a message was being queued: "nothing waits" is out of date.
	if empty, _ := o.settle(user, before, nil); empty || !o.has(user) {
		t.Fatal("a message being queued was forgotten")
	}
	o.end(user, true)
	if empty, _ := o.settle(user, before, nil); empty {
		t.Fatal("an answer from before the change was taken up")
	}
	// The worker never answered the change: it may be queuing still.
	_, unanswered, _ := o.tend(user, now)
	if empty, _ := o.settle(user, unanswered, nil); empty || !o.has(user) {
		t.Fatal("a message that may be queued still was forgotten")
	}
	// What it does say is due meanwhile isn't held up.
	_, unanswered, _ = o.tend(user, now)
	if _, err := o.settle(user, unanswered, new(now.Unix())); err != nil {
		t.Fatal(err)
	}
	if _, due := o.next(now.Add(2 * time.Second)); !slices.Equal(due, []string{user}) {
		t.Fatal("mail that is due was held up by a request unanswered")
	}
	o.byUser[user].unsure = time.Time{}
	_, current, _ := o.tend(user, now)
	next := now.Unix() + 50
	if empty, err := o.settle(user, current, &next); empty || err != nil {
		t.Fatal(empty, err)
	}
	again := newOutbox(data, keys)
	if err := again.load(); err != nil {
		t.Fatal(err)
	}
	if _, due := again.next(now); len(due) != 0 {
		t.Fatalf("due early: %v", due)
	}
	if _, due := again.next(now.Add(51 * time.Second)); !slices.Equal(due, []string{user}) {
		t.Fatalf("not due: %v", due)
	}
	// Unreadable, its worker is asked at once.
	if err := os.WriteFile(o.path(user), []byte("?"), 0o600); err != nil {
		t.Fatal(err)
	}
	broken := newOutbox(data, keys)
	if err := broken.load(); err != nil {
		t.Fatal(err)
	}
	if _, due := broken.next(now); len(due) != 1 {
		t.Fatal("an unreadable outbox was forgotten")
	}
}

// smtpServer takes mail and hands on each message.
func smtpServer(t *testing.T) (Endpoint, chan string) {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = listener.Close() })
	got := make(chan string, 8)
	serve := func(conn net.Conn) {
		defer func() { _ = conn.Close() }()
		lines := bufio.NewReader(conn)
		say := func(text string) { _, _ = fmt.Fprintf(conn, "%s\r\n", text) }
		say("220 test")
		for {
			line, err := lines.ReadString('\n')
			if err != nil {
				return
			}
			switch command := strings.ToUpper(strings.TrimSpace(line)); {
			case strings.HasPrefix(command, "EHLO"):
				say("250-test")
				say("250 AUTH PLAIN LOGIN")
			case strings.HasPrefix(command, "AUTH PLAIN"):
				say("235 ok")
			case command == "DATA":
				say("354 go on")
				var message strings.Builder
				for {
					line, err := lines.ReadString('\n')
					if err != nil {
						return
					}
					if line == ".\r\n" {
						break
					}
					message.WriteString(line)
				}
				say("250 taken")
				got <- message.String()
			case command == "QUIT":
				say("221 bye")
				return
			default:
				say("250 ok")
			}
		}
	}
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			go serve(conn)
		}
	}()
	return Endpoint{Host: "127.0.0.1", Port: listener.Addr().(*net.TCPAddr).Port, Security: "none"}, got
}

// The real core queues a message with its attachment, and sends it when it
// is due, no worker having run in between.
func TestTheCoreSendsLater(t *testing.T) {
	core := coreBinary(t)
	endpoint, got := smtpServer(t)
	g := outboxGateway(t, core, t.TempDir(), func(cfg *Config) { cfg.SMTP = endpoint })
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	due := time.Now().Unix() + 4
	status, body := g.invoke(client, "scheduled.create", map[string]any{
		"id": "later-1", "account_id": mailAccount, "to": "bob@example.com", "subject": "Lighthouse", "body": "See you at the pier",
		"send_at":     due,
		"attachments": []map[string]any{{"filename": "notes.txt", "mime": "text/plain", "data": "dGlkZXM="}},
	})
	if status != http.StatusOK {
		t.Fatalf("scheduled.create: %d %s", status, body)
	}
	if _, body := g.invoke(client, "scheduled.list", nil); !strings.Contains(body, "Lighthouse") {
		t.Fatalf("scheduled.list: %s", body)
	}
	eventually(t, "its worker gone", func() bool { return !hasWorker(g.pool, user) })
	select {
	case message := <-got:
		if time.Now().Unix() < due {
			t.Fatal("sent early")
		}
		if !strings.Contains(message, "Subject: Lighthouse") || !strings.Contains(message, "notes.txt") {
			t.Fatalf("message: %s", message)
		}
	case <-time.After(20 * time.Second):
		_, body := g.invoke(client, "scheduled.list", nil)
		t.Fatalf("never sent: %s", body)
	}
	eventually(t, "the credentials destroyed", func() bool { return !g.srv.background.has(user) })
	select {
	case <-got:
		t.Fatal("sent twice")
	case <-time.After(3 * time.Second):
	}
}

// guestCore is outboxCore where an event with guests leaves mail to them due
// at once, unless the calendar is the one whose own server invites.
var guestCore = strings.NewReplacer(
	`  esac`, `    *'"calendar.guestSender"'*)
      server=false
      case "$line" in *'"calendar":"google"'*) server=true ;; esac
      invited=false
      case "$line" in *'"event_id":"review"'*) invited=true ;; esac
      echo "{\"id\":$id,\"result\":{\"server\":$server,\"invited\":$invited}}"
      continue ;;
    *'"calendar.delete"'*|*'"maya@example.com"'*)
      case "$line" in
        *'"calendar":"google"'*) ;;
        *) echo 0 > "$HOME/next"; echo "{\"id\":$id,\"result\":{\"mailed\":1}}"; continue ;;
      esac ;;
  esac`,
).Replace(outboxCore)

func TestMailToGuestsGoesInTheBackground(t *testing.T) {
	data := t.TempDir()
	g := outboxGateway(t, scriptCore(t, guestCore), data)
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	if status, body := g.invoke(client, "calendar.create", map[string]any{"title": "Lunch"}); status != http.StatusOK {
		t.Fatalf("calendar.create: %d %s", status, body)
	}
	if g.srv.background.has(user) {
		t.Fatal("credentials kept for an event without guests")
	}
	guests := []map[string]any{{"addr": "maya@example.com"}}
	if status, body := g.invoke(client, "calendar.create", map[string]any{"title": "Review", "guests": guests}); status != http.StatusOK {
		t.Fatalf("calendar.create: %d %s", status, body)
	}
	eventually(t, "the invitation sent", func() bool { return sentBy(data, user) == "user1password" })
	// Only the answer says a deletion has guests to tell.
	if status, body := g.invoke(client, "calendar.delete", map[string]any{"event_id": "review"}); status != http.StatusOK {
		t.Fatalf("calendar.delete: %d %s", status, body)
	}
	eventually(t, "the cancellation sent", func() bool { return sentBy(data, user) == "user1password\nuser1password" })
	eventually(t, "the credentials destroyed", func() bool { return !g.srv.background.has(user) })
}

func TestGuestsAreRefusedWhereNothingCouldMailThem(t *testing.T) {
	g := newGateway(t, scriptCore(t, guestCore), func(cfg *Config) { cfg.AllowPrivateHosts = true })
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	guests := []map[string]any{{"addr": "maya@example.com"}}
	status, body := g.invoke(client, "calendar.create", map[string]any{"guests": guests})
	if status == http.StatusOK || !strings.Contains(body, "can't send invitations") {
		t.Fatalf("calendar.create: %d %s", status, body)
	}
	if status, body := g.invoke(client, "calendar.create", map[string]any{"guests": guests, "calendar": "google"}); status != http.StatusOK {
		t.Fatalf("calendar.create where its server invites: %d %s", status, body)
	}
	// Its guests were invited before the background work went off.
	for _, method := range []string{"calendar.update", "calendar.delete"} {
		if status, body := g.invoke(client, method, map[string]any{"event_id": "review"}); status == http.StatusOK {
			t.Fatalf("%s: %d %s", method, status, body)
		}
		if status, body := g.invoke(client, method, map[string]any{"event_id": "lunch", "calendar": "google"}); status != http.StatusOK {
			t.Fatalf("%s without guests: %d %s", method, status, body)
		}
	}
	for cancelled, want := range map[string]int{"": http.StatusOK, "mail-1": 0} {
		restore := map[string]any{"restore": map[string]any{"id": "review", "cancelled_by": cancelled}}
		if status, body := g.invoke(client, "calendar.restore", restore); (status == http.StatusOK) != (want == http.StatusOK) {
			t.Fatalf("calendar.restore cancelled by %q: %d %s", cancelled, status, body)
		}
	}
}
