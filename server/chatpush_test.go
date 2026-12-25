package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

func chatDetail(fields string) json.RawMessage {
	return json.RawMessage(`{"account_id":"a","chat_id":9007199254740993,` + fields + `}`)
}

func TestChatPushPayload(t *testing.T) {
	long := strings.Repeat("é", 5000)
	raw, err := chatPushPayload("u", chatArrivedEvent, chatDetail(fmt.Sprintf(
		`"message_id":31,"title":%q,"sender":"bob","text":%q,"count":2,"quiet":false,"can_send":true`, long, long)))
	if err != nil || len(raw) > maxPushPlaintext {
		t.Fatalf("%d bytes, %v", len(raw), err)
	}
	for _, want := range []string{`"event":"chat.arrived"`, `"chat_id":9007199254740993`, `"sender":"bob"`, `"count":2`, "…"} {
		if !strings.Contains(string(raw), want) {
			t.Fatalf("no %s in %s", want, raw)
		}
	}
	if raw, err := chatPushPayload("u", chatArrivedEvent, chatDetail(`"quiet":true`)); raw != nil || err != nil {
		t.Fatalf("in quiet hours: %s, %v", raw, err)
	}
	ids := make([]string, 2000)
	for i := range ids {
		ids[i] = fmt.Sprint(i)
	}
	raw, err = chatPushPayload("u", chatSettledEvent, chatDetail(`"left":[`+strings.Join(ids, ",")+`]`))
	if err != nil || !strings.Contains(string(raw), ",1999]") || strings.Contains(string(raw), "[0,") {
		t.Fatalf("settled: %s, %v", raw, err)
	}
}

func TestQueuesKeepOrder(t *testing.T) {
	var q queues
	var mu sync.Mutex
	var ran []int
	for i := range 50 {
		q.add("a", func() {
			mu.Lock()
			defer mu.Unlock()
			ran = append(ran, i)
		})
	}
	waitFor(t, "the jobs", func() bool { mu.Lock(); defer mu.Unlock(); return len(ran) == 50 })
	for i, got := range ran {
		if got != i {
			t.Fatalf("order: %v", ran)
		}
	}
	waitFor(t, "the queue to go", func() bool { q.mu.Lock(); defer q.mu.Unlock(); return len(q.waiting) == 0 })
}

// arrivingScript is a chat process that a message comes to, and that then has
// it read, for each request.
const arrivingScript = `#!/bin/sh
read bootstrap
echo '{"event":"ready","detail":{}}'
while read -r line; do
  id=$(echo "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  echo '{"event":"chat.changed","detail":{"account_id":"a","chat_ids":[7]}}'
  echo '{"event":"chat.arrived","detail":{"account_id":"a","chat_id":7,"message_id":31,"title":"Rowing club","sender":"bob","text":"Lunch?","count":1,"quiet":false}}'
  echo '{"event":"chat.settled","detail":{"account_id":"a","chat_id":7,"left":[]}}'
  echo "{\"id\":$id,\"result\":{}}"
done
`

func TestChatMessagesArePushed(t *testing.T) {
	f := newIdleServer(t)
	dir := t.TempDir()
	core := filepath.Join(dir, "core.sh")
	if err := os.WriteFile(core, []byte(fakeCore), 0o700); err != nil {
		t.Fatal(err)
	}
	chatCore := filepath.Join(dir, "chat.sh")
	if err := os.WriteFile(chatCore, []byte(arrivingScript), 0o700); err != nil {
		t.Fatal(err)
	}
	g := pushGateway(t, f, core, t.TempDir())
	cfg := g.srv.cfg
	cfg.Core, cfg.Chat, cfg.NoWorkerSandbox = chatCore, true, true
	g.srv.chats = newChats(cfg, g.keys, g.users, g.srv.events)
	g.srv.chats.onEvent = g.srv.chatEvent
	closeChats(t, g.srv.chats)

	device := newTestDevice(t)
	service, got := pushService(t, device, func() string { return g.srv.pusher.vapid.publicKey() })
	_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret","device":"Ada's phone"}`)
	token := out["token"]
	register := func(chats string) {
		t.Helper()
		body := strings.Replace(device.registration(service.URL+"/up/1"), `"params":{`, `"params":{"chats":`+chats+`,`, 1)
		if status, out := g.appRequest("POST", "/api/call", token, body, nil); status != http.StatusOK {
			t.Fatalf("push.register: %d %s", status, out["error"])
		}
	}
	arrives := func() {
		t.Helper()
		if status, out := g.appRequest("POST", "/api/call", token, `{"method":"chat.signIn","params":{}}`, nil); status != http.StatusOK {
			t.Fatalf("chat.signIn: %d %s", status, out["error"])
		}
	}
	// An app from before it showed them.
	register("false")
	arrives()
	select {
	case message := <-got:
		t.Fatalf("pushed to a device that shows none: %s", message)
	case <-time.After(300 * time.Millisecond):
	}
	register("true")
	arrives()
	waitPush(t, got, `"text":"Lunch?"`)
	waitPush(t, got, `"event":"chat.settled"`)
}
