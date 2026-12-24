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
	o.end(user)
	if empty, _ := o.settle(user, before, nil); empty {
		t.Fatal("an answer from before the change was taken up")
	}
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
