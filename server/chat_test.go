package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

// chatScript is a chat process that answers every request with its method's
// params, and exits when asked to chat.leave.
const chatScript = `#!/bin/sh
[ "$MERON_WORKER_CHAT" = 1 ] || exit 3
read bootstrap
echo '{"event":"ready","detail":{}}'
while read -r line; do
  id=$(echo "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  case "$line" in *chat.leave*) exit 1;; esac
  echo '{"event":"chat.changed","detail":{"account_id":"a","chat_ids":[]}}'
  echo "{\"id\":$id,\"result\":$line}"
done
`

func withChat(cfg *Config) { cfg.Chat = true }

func scriptedChats(t *testing.T) *gateway {
	t.Helper()
	core := filepath.Join(t.TempDir(), "core")
	if err := os.WriteFile(core, []byte(chatScript), 0o700); err != nil {
		t.Fatal(err)
	}
	g := newGateway(t, core, withChat, func(cfg *Config) { cfg.NoWorkerSandbox = true })
	g.srv.chats.retryMin = 10 * time.Millisecond
	closeChats(t, g.srv.chats)
	return g
}

func closeChats(t *testing.T, chats *Chats) {
	t.Cleanup(func() {
		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		chats.Close(ctx)
	})
}

// addChatAccount leaves what a chat account does on the disk.
func (g *gateway) addChatAccount(user string) string {
	g.t.Helper()
	dir := filepath.Join(chatAccountsDir(g.cfg.Data, user), "00000000-0000-4000-8000-000000000000")
	if err := os.MkdirAll(filepath.Join(dir, "files"), 0o700); err != nil {
		g.t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "chat.db"), nil, 0o600); err != nil {
		g.t.Fatal(err)
	}
	return dir
}

func TestChatIsRefusedUnlessOffered(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	if status, _ := g.call(client, "chat.accounts", nil); status != http.StatusForbidden {
		t.Fatalf("chat.accounts: %d", status)
	}
	for _, value := range []string{"", "off", "on", "yes"} {
		offered, err := chatOffered(value)
		if offered != (value == "on") || (err != nil) != (value == "yes") {
			t.Fatalf("MERON_SERVER_CHAT=%q: %v, %v", value, offered, err)
		}
	}
}

func TestChatProcessStartsOnlyWhenNeeded(t *testing.T) {
	g := scriptedChats(t)
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	user := g.userID("user1@mail.localhost")
	if status, out := g.call(client, "chat.accounts", nil); status != http.StatusOK || !strings.Contains(string(out["result"]), `"matrix"`) {
		t.Fatalf("chat.accounts: %d %s", status, out)
	}
	if status, _ := g.call(client, "chat.list", nil); status != http.StatusOK {
		t.Fatalf("chat.list: %d", status)
	}
	if g.srv.chats.running(user) {
		t.Fatal("a user without chat accounts has a chat process")
	}
	events, _ := g.srv.events.subscribe(user)
	if status, out := g.call(client, "chat.signIn", nil); status != http.StatusOK {
		t.Fatalf("chat.signIn: %d %s", status, out["error"])
	}
	select {
	case event := <-events:
		if !strings.Contains(string(event), "chat.changed") {
			t.Fatalf("event: %s", event)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("no event")
	}
	// Given up on: it goes. With an account, it stays.
	g.srv.chats.sweep(time.Now())
	if !g.srv.chats.running(user) {
		t.Fatal("ended while the user may be signing in")
	}
	g.addChatAccount(user)
	g.srv.chats.sweep(time.Now().Add(2 * chatIdle))
	if !g.srv.chats.running(user) {
		t.Fatal("ended with a chat account")
	}
	if err := os.RemoveAll(chatAccountsDir(g.cfg.Data, user)); err != nil {
		t.Fatal(err)
	}
	g.srv.chats.sweep(time.Now().Add(2 * chatIdle))
	waitFor(t, "the idle process to end", func() bool { return !g.srv.chats.running(user) })
}

func TestChatAccountsInAnOddlyNamedFolder(t *testing.T) {
	chats := &Chats{cfg: Config{Data: filepath.Join(t.TempDir(), "meron[prod]")}}
	if chats.hasAccounts("u") {
		t.Fatal("an account out of nowhere")
	}
	dir := filepath.Join(chatAccountsDir(chats.cfg.Data, "u"), "a")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "chat.db"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if !chats.hasAccounts("u") {
		t.Fatal("the account isn't found")
	}
}

func TestHungChatProcessIsEnded(t *testing.T) {
	g := scriptedChats(t)
	user := "hung"
	chats := g.srv.chats
	chats.writeTimeout = 100 * time.Millisecond
	// It gets ready, then reads nothing more.
	core := filepath.Join(t.TempDir(), "core")
	script := "#!/bin/sh\nread bootstrap\necho '{\"event\":\"ready\",\"detail\":{}}'\nexec sleep 60\n"
	if err := os.WriteFile(core, []byte(script), 0o700); err != nil {
		t.Fatal(err)
	}
	chats.cfg.Core = core
	first := chats.start(user)
	<-first.ready
	if first.startErr != nil {
		t.Fatal(first.startErr)
	}
	// More than a pipe holds.
	params, _ := json.Marshal(map[string]string{"text": strings.Repeat("x", 1<<20)})
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	failed := make(chan error, 2)
	for range 2 {
		go func() {
			_, err := chats.Call(ctx, user, "chat.send", params)
			failed <- err
		}()
	}
	for range 2 {
		select {
		case err := <-failed:
			// Busy, for one that only asks once it has ended.
			if !errors.Is(err, errWorkerGone) && !errors.Is(err, errBusy) {
				t.Fatalf("a process that reads nothing: %v", err)
			}
		case <-time.After(10 * time.Second):
			t.Fatal("a request still waits for the hung process")
		}
	}
	waitFor(t, "the hung process to end", func() bool {
		select {
		case <-first.exited:
			return true
		default:
			return false
		}
	})
}

func TestChatProcessIsKept(t *testing.T) {
	g := scriptedChats(t)
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	user := g.userID("user1@mail.localhost")
	g.addChatAccount(user)
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	// As the gateway starts, with nobody signed in.
	go g.srv.chats.Run(ctx)
	waitFor(t, "the process", func() bool { return g.srv.chats.running(user) })
	settled := g.srv.chats.start(user)
	if status, _ := g.callWith(client, "user.setTimeZone", map[string]any{"time_zone": "Asia/Tokyo"}); status != http.StatusOK {
		t.Fatalf("user.setTimeZone: %d", status)
	}
	// Another device says otherwise before it has ended.
	g.srv.chats.Restart(user)
	waitFor(t, "a process in the new time zone", func() bool {
		g.srv.chats.mu.Lock()
		defer g.srv.chats.mu.Unlock()
		p := g.srv.chats.live[user]
		return p != nil && p != settled
	})
	first := g.srv.chats.start(user)
	if status, _ := g.call(client, "chat.leave", nil); status != http.StatusBadGateway {
		t.Fatalf("a request that ends the process: %d", status)
	}
	waitFor(t, "another process", func() bool {
		g.srv.chats.mu.Lock()
		defer g.srv.chats.mu.Unlock()
		p := g.srv.chats.live[user]
		return p != nil && p != first
	})
	// Removed by the administrator, in another process.
	if err := os.RemoveAll(profileDir(g.cfg.Data, user)); err != nil {
		t.Fatal(err)
	}
	g.srv.chats.sweep(time.Now())
	waitFor(t, "a removed user's process to end", func() bool { return !g.srv.chats.running(user) })
	time.Sleep(50 * time.Millisecond)
	if _, err := os.Stat(profileDir(g.cfg.Data, user)); err == nil || g.srv.chats.running(user) {
		t.Fatal("a removed user is back")
	}
}

func TestChatFilesGoByKey(t *testing.T) {
	g := scriptedChats(t)
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	user := g.userID("user1@mail.localhost")
	account := g.addChatAccount(user)
	profile := cacheDir(g.cfg.Cache, user)
	if err := os.MkdirAll(filepath.Join(profile, "outgoing"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(profile, "outgoing", "a.txt"), []byte("hello"), 0o600); err != nil {
		t.Fatal(err)
	}
	attached := filepath.Join(profile, "outgoing", "a.txt")
	send := func(file map[string]any) (int, string) {
		status, out := g.callWith(client, "chat.send", map[string]any{"text": "x", "files": []any{file}})
		return status, string(out["result"]) + string(out["error"])
	}
	status, sent := send(map[string]any{"key": "outgoing/a.txt", "name": "a.txt", "path": "/etc/passwd", "voice": true, "duration_ms": 1500})
	if status != http.StatusOK || strings.Contains(sent, "passwd") || !strings.Contains(sent, "/chat/tmp/send-") {
		t.Fatalf("chat.send: %d %s", status, sent)
	}
	if !strings.Contains(sent, `"voice":true`) || !strings.Contains(sent, `"duration_ms":1500`) {
		t.Fatalf("no longer a voice message: %s", sent)
	}
	if left, _ := filepath.Glob(filepath.Join(profile, "chat", "tmp", "send-*")); len(left) != 0 {
		t.Fatalf("copies left: %v", left)
	}
	if _, err := os.Stat(attached); err == nil {
		t.Fatal("a sent file still takes up room")
	}
	for _, file := range []map[string]any{
		{"path": "/etc/passwd", "name": "passwd"},
		{"key": "outgoing/../../../secret", "name": "x"},
		{"key": "outgoing/gone.txt", "name": "x"},
		{"key": "e2ee/a.txt", "name": "x"},
	} {
		if status, answer := send(file); status != http.StatusUnprocessableEntity {
			t.Fatalf("%v: %d %s", file, status, answer)
		}
	}

	// Each time a file is named counts.
	defer func(limit int64) { maxOutgoing = limit }(maxOutgoing)
	maxOutgoing = 12
	a := map[string]any{"key": "outgoing/a.txt", "name": "a.txt"}
	for count, want := range map[int]int{2: http.StatusOK, 3: http.StatusUnprocessableEntity} {
		if err := os.WriteFile(attached, []byte("hello"), 0o600); err != nil {
			t.Fatal(err)
		}
		files := slices.Repeat([]any{a}, count)
		if status, out := g.callWith(client, "chat.send", map[string]any{"text": "x", "files": files}); status != want {
			t.Fatalf("%d files: %d %s", count, status, out)
		}
	}
	if err := os.WriteFile(attached, []byte("larger than that"), 0o600); err != nil {
		t.Fatal(err)
	}
	if status, _ := send(a); status != http.StatusUnprocessableEntity {
		t.Fatalf("one too large: %d", status)
	}
	if _, err := os.Stat(attached); err != nil {
		t.Fatal("a file that wasn't sent is gone")
	}
	if len(chatFilesReserved.bytes) != 0 {
		t.Fatalf("still reserved: %v", chatFilesReserved.bytes)
	}

	// A received file, and nothing else in the folder.
	if err := os.WriteFile(filepath.Join(account, "files", "b.png"), []byte("picture"), 0o600); err != nil {
		t.Fatal(err)
	}
	outside := filepath.Join(t.TempDir(), "secret")
	if err := os.WriteFile(outside, []byte("secret"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(account, "files", "link.png")); err != nil {
		t.Fatal(err)
	}
	prefix := g.server.URL + "/media/chats/" + filepath.Base(account) + "/"
	for name, want := range map[string]int{"b.png": 200, "link.png": 404, "..%2Fchat.db": 404, "none.png": 404} {
		response, err := client.Get(prefix + name)
		if err != nil {
			t.Fatal(err)
		}
		_ = response.Body.Close()
		if response.StatusCode != want {
			t.Fatalf("%s: %d", name, response.StatusCode)
		}
	}
}

// matrixCall is a request to the homeserver itself.
func matrixCall(t *testing.T, method, address, token string, body any) map[string]any {
	t.Helper()
	encoded, _ := json.Marshal(body)
	request, _ := http.NewRequest(method, address, bytes.NewReader(encoded))
	request.Header.Set("Authorization", "Bearer "+token)
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = response.Body.Close() }()
	var out map[string]any
	_ = json.NewDecoder(response.Body).Decode(&out)
	if response.StatusCode != http.StatusOK {
		t.Fatalf("%s %s: %d %v", method, address, response.StatusCode, out)
	}
	return out
}

// TestChatOnAMatrixServer has a real core chat on a real homeserver, as
// e2e/scripts/with-matrix-server.ts runs one: also with the gateway restarted
// and nobody signed in to it.
func TestChatOnAMatrixServer(t *testing.T) {
	base := os.Getenv("MERON_MATRIX_SERVER")
	if base == "" {
		t.Skip("needs a homeserver: MERON_MATRIX_SERVER")
	}
	g := newGateway(t, coreBinary(t), withChat, func(cfg *Config) { cfg.AllowPrivateHosts = true })
	closeChats(t, g.srv.chats)
	api := base + "/_matrix/client/v3/"
	token := func(name string) string {
		return matrixCall(t, "POST", api+"login", "", map[string]any{
			"type": "m.login.password", "password": "secret",
			"identifier": map[string]any{"type": "m.id.user", "user": name},
		})["access_token"].(string)
	}
	alice, bob := token("alice"), token("bob")
	room := matrixCall(t, "POST", api+"createRoom", alice, map[string]any{"preset": "public_chat", "name": "Server"})["room_id"].(string)
	inRoom := api + "rooms/" + url.PathEscape(room)
	matrixCall(t, "POST", inRoom+"/join", bob, map[string]any{})
	says := func(text string) {
		matrixCall(t, "PUT", fmt.Sprintf("%s/send/m.room.message/%d", inRoom, time.Now().UnixNano()), bob,
			map[string]any{"msgtype": "m.text", "body": text})
	}
	says("before")

	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	user := g.userID("user1@mail.localhost")
	chat := func(method string, params any, result any) {
		t.Helper()
		status, out := g.callWith(client, method, params)
		if status != http.StatusOK {
			t.Fatalf("%s: %d %s", method, status, out["error"])
		}
		if err := json.Unmarshal(out["result"], result); err != nil {
			t.Fatalf("%s: %v in %s", method, err, out["result"])
		}
	}
	var step struct{ Attempt, Kind string }
	chat("chat.signIn", map[string]any{"input": "start", "service": "matrix"}, &step)
	for _, answer := range [][2]string{{"server", base}, {"username", "alice"}, {"password", "secret"}} {
		chat("chat.signIn", map[string]any{"input": answer[0], "attempt": step.Attempt, "value": answer[1]}, &step)
	}
	for tries := 0; step.Kind == "code" && tries < 2; tries++ {
		// The recovery key, which can be left out.
		chat("chat.signIn", map[string]any{"input": "code", "attempt": step.Attempt, "value": ""}, &step)
	}
	if step.Kind != "done" {
		t.Fatalf("signing in: %+v", step)
	}
	account := step.Attempt
	var id int64
	last := func() string {
		var list struct {
			Chats []struct {
				ID    int64  `json:"id"`
				Title string `json:"title"`
			} `json:"chats"`
		}
		chat("chat.list", map[string]any{}, &list)
		for _, one := range list.Chats {
			if one.Title == "Server" {
				id = one.ID
			}
		}
		if id == 0 {
			return ""
		}
		var page json.RawMessage
		chat("chat.messages", map[string]any{"account_id": account, "chat_id": id}, &page)
		return string(page)
	}
	slowly := func(what string, done func() bool) {
		t.Helper()
		for deadline := time.Now().Add(20 * time.Second); !done(); time.Sleep(200 * time.Millisecond) {
			if time.Now().After(deadline) {
				t.Fatalf("waited for %s: %s", what, last())
			}
		}
	}
	slowly("the first message", func() bool { return strings.Contains(last(), "before") })

	profile := cacheDir(g.cfg.Cache, user)
	if err := os.MkdirAll(filepath.Join(profile, "outgoing"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(profile, "outgoing", "a.txt"), []byte("hello"), 0o600); err != nil {
		t.Fatal(err)
	}
	var sent json.RawMessage
	chat("chat.send", map[string]any{
		"account_id": account, "chat_id": id, "text": "from the server",
		"files": []any{map[string]any{"key": "outgoing/a.txt", "name": "a.txt", "mime": "text/plain"}},
	}, &sent)
	slowly("what was sent to arrive", func() bool {
		messages, _ := json.Marshal(matrixCall(t, "GET", inRoom+"/messages?dir=b&limit=20", bob, nil))
		return bytes.Contains(messages, []byte("from the server")) && bytes.Contains(messages, []byte("mxc://"))
	})

	// The gateway starts again; nobody opens a page.
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	g.srv.chats.Close(ctx)
	again := newChats(g.cfg, g.keys, g.users, g.srv.events)
	closeChats(t, again)
	events, _ := g.srv.events.subscribe(user)
	running, stop := context.WithCancel(context.Background())
	defer stop()
	go again.Run(running)
	says("while away")
	deadline := time.After(20 * time.Second)
	for arrived := false; !arrived; {
		select {
		case event := <-events:
			arrived = strings.Contains(string(event), "chat.arrived") && strings.Contains(string(event), "while away")
		case <-deadline:
			t.Fatal("no word of a new message")
		}
	}
}
