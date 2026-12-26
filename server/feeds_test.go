package main

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"io/fs"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// Only a feed account's removal is the worker's: a mailbox's stays the
// gateway's, however the request is put.
func TestNamesFeedAccount(t *testing.T) {
	for params, want := range map[string]bool{
		`{"id":"rss-1a2b"}`:                     true,
		`{"account":"rss-1a2b"}`:                true,
		`{"account":"rss-1a2b","id":"mail"}`:    true,
		`{"id":"mail"}`:                         false,
		`{"account":"mail","id":"rss-1a2b"}`:    false,
		`{"account":"","id":"rss-1a2b"}`:        false,
		`{"id":7}`:                              false,
		`{}`:                                    false,
		`{"id":"mail-000000000000"}`:            false,
		`{"id":"news-rss-1a2b","account":null}`: false,
	} {
		if got := namesFeedAccount(json.RawMessage(params)); got != want {
			t.Errorf("%s: %v, want %v", params, got, want)
		}
	}
}

func TestAddedFeedAccount(t *testing.T) {
	if got := addedFeedAccount(json.RawMessage(`{"account":{"id":"rss-new"}}`)); got != "rss-new" {
		t.Errorf("added: %q", got)
	}
}

func TestReadsFeedSettings(t *testing.T) {
	const feed = `"thread_id":"rss-1#rss#feed-1"`
	for params, want := range map[string]bool{
		`{` + feed + `}`:                                  true,
		`{` + feed + `,"settings":null}`:                  true,
		`{` + feed + `,"settings":{"retention_limit":5}}`: false,
	} {
		if got := readsFeedSettings("rss.feedSettings", json.RawMessage(params)); got != want {
			t.Errorf("%s: %v, want %v", params, got, want)
		}
	}
	if readsFeedSettings("rss.removeFeed", json.RawMessage(`{`+feed+`}`)) {
		t.Error("a removal is no read")
	}
}

func TestEditedFeedAccounts(t *testing.T) {
	for params, want := range map[string]string{
		`{"account":"rss-1","opml":""}`:                                "rss-1",
		`{"account_id":"rss-1","feed_url":"https://example.com/feed"}`: "rss-1",
		`{"thread_id":"rss-1#rss#feed-1","title":"Tides"}`:             "rss-1",
		`{"thread_id":"rss-1#rss#feed-1","target_account_id":"rss-2"}`: "rss-1 rss-2",
		`{"thread_id":"mail#INBOX#t.1"}`:                               "",
	} {
		if got := strings.Join(editedFeedAccounts(json.RawMessage(params)), " "); got != want {
			t.Errorf("%s: %q, want %q", params, got, want)
		}
	}
}

const tideFeed = `<?xml version="1.0"?><rss version="2.0"><channel>
<title>Tide tables</title><link>https://example.com</link>
<item><title>High water at noon</title><guid>tide-1</guid><description>Springs.</description></item>
</channel></rss>`

// A real worker keeps a user's feed account: added, refreshed, imported into,
// exported and removed through the gateway, which tells the user's other pages.
func TestAWorkerKeepsFeeds(t *testing.T) {
	feed := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/rss+xml")
		_, _ = io.WriteString(w, tideFeed)
	}))
	defer feed.Close()
	g := newGateway(t, coreBinary(t), func(cfg *Config) { cfg.AllowPrivateHosts = true })
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	events, _ := g.srv.events.subscribe(g.userID("ada@example.com"))
	call := func(method string, params map[string]any) string {
		t.Helper()
		status, out := g.callWith(client, method, params)
		if status != http.StatusOK {
			t.Fatalf("%s: %d %s", method, status, out["error"])
		}
		return string(out["result"])
	}

	id := addedFeedAccount(json.RawMessage(call("account.addRSS", map[string]any{"feed_url": feed.URL, "display_name": "Harbour"})))
	if !strings.HasPrefix(id, feedAccountPrefix) {
		t.Fatalf("added %q", id)
	}
	if changes := accountChanges(t, events); len(changes) != 1 || changes[0] != id {
		t.Fatalf("announced on add: %v", changes)
	}
	if list := call("mail.threadList", map[string]any{"account_id": id, "folder_id": "inbox"}); !strings.Contains(list, "Tide tables") {
		t.Fatalf("threads: %s", list)
	}
	opml, _ := json.Marshal(call("rss.exportOpml", map[string]any{"account": id}))
	if !strings.Contains(string(opml), feed.URL) {
		t.Fatalf("export: %s", opml)
	}
	if imported := call("rss.importOpml", map[string]any{"account": id, "opml": `<opml version="2.0"><body><outline type="rss" text="Harbour log" xmlUrl="` + feed.URL + `/log"/></body></opml>`}); imported != `{"imported":1}` {
		t.Fatalf("import: %s", imported)
	}
	call("mail.sync", map[string]any{"account_id": id})
	for deadline := time.Now().Add(20 * time.Second); ; time.Sleep(50 * time.Millisecond) {
		if strings.Contains(call("mail.threadList", map[string]any{"account_id": id, "folder_id": "inbox", "query": "log"}), "Harbour log") {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("the imported feed was never fetched")
		}
	}
	accountChanges(t, events)
	call("account.remove", map[string]any{"id": id})
	if changes := accountChanges(t, events); len(changes) != 1 || changes[0] != id {
		t.Fatalf("announced on remove: %v", changes)
	}
	if list := call("account.list", map[string]any{}); strings.Contains(list, id) || !strings.Contains(list, `"mail"`) {
		t.Fatalf("accounts: %s", list)
	}
}

// Feeds are the users' to name, so not one of the server's own network.
func TestFeedsAreOnPublicAddresses(t *testing.T) {
	asked := make(chan struct{}, 1)
	feed := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		asked <- struct{}{}
		_, _ = io.WriteString(w, tideFeed)
	}))
	defer feed.Close()
	g := newGateway(t, coreBinary(t))
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	status, out := g.callWith(client, "account.addRSS", map[string]any{"feed_url": feed.URL})
	if status != http.StatusUnprocessableEntity {
		t.Fatalf("added a feed on this machine: %d %s", status, out["result"])
	}
	select {
	case <-asked:
		t.Fatal("the feed was fetched")
	default:
	}
}

// runFeeds runs g's feed scheduler, without its long waits.
func runFeeds(t *testing.T, g *gateway) {
	g.srv.feeds.settle, g.srv.feeds.pause = 50*time.Millisecond, 50*time.Millisecond
	ctx, stop := context.WithCancel(context.Background())
	t.Cleanup(stop)
	go g.srv.runFeeds(ctx)
}

// feedsCore is a worker whose feeds are due a second after each run, once an
// account was added, until it is removed. It keeps each run's bootstrap, and a
// run takes as long as the profile's file slow says.
const feedsCore = `#!/bin/sh
IFS= read -r bootstrap
echo '{"event":"ready"}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\),"method".*/\1/p')
  result='{"ok":true}'
  case "$line" in
    *'"account.addRSS"'*) [ -f "$HOME/slowadd" ] && sleep 1; touch "$HOME/feeds"; result='{"account":{"id":"rss-1"}}' ;;
    *'"account.remove"'*) rm -f "$HOME/feeds" ;;
    *'"mail.sync"'*) printf '%s\n' "$bootstrap" >> "$HOME/syncs" ;;
    *'"worker.feedsRun"'*)
      printf '%s\n' "$bootstrap" >> "$HOME/runs"
      [ -f "$HOME/slow" ] && exec sleep 30
      next=null
      [ -f "$HOME/feeds" ] && next=$(($(date +%s) + 1))
      result="{\"next\":$next,\"accounts\":[\"rss-1\"]}" ;;
  esac
  echo "{\"id\":$id,\"result\":$result}"
done
`

func feedsGateway(t *testing.T, core, data string) *gateway {
	t.Helper()
	g := outboxGateway(t, core, data)
	runFeeds(t, g)
	return g
}

// feedRuns are the bootstraps of the runs of user's feeds.
func feedRuns(data, user string) []string {
	return strings.Fields(workerFile(data, user, "runs"))
}

// Feeds are fetched as they fall due with nobody signed in, after a restart
// too, without the user's password, which isn't kept for them; and no longer
// once the last feed account is gone.
func TestFeedsAreFetchedWithNoAppOpen(t *testing.T) {
	core, data := scriptCore(t, feedsCore), t.TempDir()
	g := feedsGateway(t, core, data)
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	if status, body := g.invoke(client, "account.addRSS", map[string]any{"feed_url": "https://example.com/feed"}); status != http.StatusOK {
		t.Fatalf("add: %d %s", status, body)
	}
	request, _ := http.NewRequest(http.MethodPost, g.server.URL+"/sign-out", nil)
	response, err := client.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	_ = response.Body.Close()
	signedOut := len(feedRuns(data, user))
	eventually(t, "runs with nobody signed in", func() bool { return len(feedRuns(data, user)) >= signedOut+3 })
	if g.srv.background.has(user) {
		t.Fatal("credentials kept for feeds")
	}
	if last := feedRuns(data, user); strings.Contains(last[len(last)-1], "user1password") {
		t.Fatal("feeds were fetched with the password")
	}

	g.srv.pool.Close(context.Background())
	restarted := len(feedRuns(data, user))
	g = feedsGateway(t, core, data)
	eventually(t, "a run after the restart", func() bool { return len(feedRuns(data, user)) > restarted })

	client = g.client()
	g.signIn(client, "ada@example.com", "user1password")
	if status, body := g.invoke(client, "account.remove", map[string]any{"id": "rss-1"}); status != http.StatusOK {
		t.Fatalf("remove: %d %s", status, body)
	}
	eventually(t, "the feeds forgotten", func() bool {
		g.srv.feeds.mu.Lock()
		defer g.srv.feeds.mu.Unlock()
		_, err := os.Stat(g.srv.feeds.path(user))
		return g.srv.feeds.byUser[user] == nil && errors.Is(err, fs.ErrNotExist)
	})
}

// Feeds just added are known to a gateway that restarts before their first run,
// and a run that began before a change doesn't undo that.
func TestAddedFeedsOutliveARestart(t *testing.T) {
	core, data := scriptCore(t, feedsCore), t.TempDir()
	// No scheduler: the first gateway never gets to a run.
	g := outboxGateway(t, core, data)
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	g.srv.feeds.ask(user)
	g.srv.feeds.next(time.Now().Add(time.Minute))
	if status, body := g.invoke(client, "account.addRSS", map[string]any{"feed_url": "https://example.com/feed"}); status != http.StatusOK {
		t.Fatalf("add: %d %s", status, body)
	}
	g.srv.feeds.ran(user, nil)
	g.srv.pool.Close(context.Background())
	feedsGateway(t, core, data)
	eventually(t, "a run after the restart", func() bool { return len(feedRuns(data, user)) > 0 })
}

// An app that opens its event stream, again maybe, is told to read the feeds:
// what the server fetched while it was away it never heard of.
func TestAnAppIsToldOfFeedsAsItOpens(t *testing.T) {
	g := feedsGateway(t, scriptCore(t, feedsCore), t.TempDir())
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	if status, body := g.invoke(client, "account.addRSS", map[string]any{"feed_url": "https://example.com/feed"}); status != http.StatusOK {
		t.Fatalf("add: %d %s", status, body)
	}
	for range 2 {
		lines, end := g.events(client, "")
		for deadline := time.After(15 * time.Second); ; {
			select {
			case line := <-lines:
				if !strings.Contains(line, `"mail.synced"`) || !strings.Contains(line, `"rss-1"`) {
					continue
				}
			case <-deadline:
				t.Fatal("never told")
			}
			break
		}
		end()
	}
}

// A feed whose add outlasts the client's connection is fetched all the same.
func TestAFeedAddedAsTheClientLeavesIsFetched(t *testing.T) {
	core, data := scriptCore(t, feedsCore), t.TempDir()
	g := feedsGateway(t, core, data)
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	home := workerHome(profileDir(data, user))
	if err := os.MkdirAll(home, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home, "slowadd"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	client.Timeout = 300 * time.Millisecond
	request, _ := http.NewRequest(http.MethodPost, g.server.URL+"/api/call", strings.NewReader(`{"method":"account.addRSS","params":{"feed_url":"https://example.com/feed"}}`))
	request.Header.Set("X-Meron-Request", "1")
	if response, err := client.Do(request); err == nil {
		_ = response.Body.Close()
		t.Fatal("answered before the client left")
	}
	eventually(t, "runs", func() bool { return len(feedRuns(data, user)) > 1 })
}

// A worker without the user's password, busy with their feeds, makes way for
// one with it as they open an app.
func TestAFeedRunMakesWayForItsUser(t *testing.T) {
	core, data := scriptCore(t, feedsCore), t.TempDir()
	g := feedsGateway(t, core, data)
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	user := g.userID("ada@example.com")
	home := workerHome(profileDir(data, user))
	if err := os.MkdirAll(home, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home, "slow"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	g.srv.feeds.ask(user)
	eventually(t, "a run", func() bool { return len(feedRuns(data, user)) > 0 })
	asked := time.Now()
	if status, body := g.invoke(client, "mail.sync", map[string]any{"account_id": "mail"}); status != http.StatusOK {
		t.Fatalf("sync: %d %s", status, body)
	}
	if took := time.Since(asked); took > 10*time.Second {
		t.Fatalf("the user waited %s for their feeds", took)
	}
	if !strings.Contains(workerFile(data, user, "syncs"), "user1password") {
		t.Fatal("the user's own request got a worker without their password")
	}
}

// With background work off, feeds are left to the apps that are open.
func TestFeedsStayWithBackgroundOff(t *testing.T) {
	data := t.TempDir()
	g := outboxGateway(t, scriptCore(t, feedsCore), data, func(cfg *Config) { cfg.Background = false })
	runFeeds(t, g)
	client := g.client()
	g.signIn(client, "ada@example.com", "user1password")
	if status, body := g.invoke(client, "account.addRSS", map[string]any{"feed_url": "https://example.com/feed"}); status != http.StatusOK {
		t.Fatalf("add: %d %s", status, body)
	}
	time.Sleep(500 * time.Millisecond)
	if runs := feedRuns(data, g.userID("ada@example.com")); len(runs) != 0 {
		t.Fatalf("%d runs", len(runs))
	}
}

// A real worker, asked by the gateway alone, fetches a feed that is due, and
// what it brings is pushed to the user's device.
func TestNewFeedItemsArePushed(t *testing.T) {
	feed := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/rss+xml")
		_, _ = io.WriteString(w, tideFeed)
	}))
	defer feed.Close()
	g := pushGateway(t, newIdleServer(t), coreBinary(t), t.TempDir())
	runFeeds(t, g)
	device := newTestDevice(t)
	service, got := pushService(t, device, func() string { return g.srv.pusher.vapid.publicKey() })
	_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret","device":"Ada's phone"}`)
	token := out["token"]
	call := func(body string) string {
		t.Helper()
		status, out := g.appRequest("POST", "/api/call", token, body, nil)
		if status != http.StatusOK {
			t.Fatalf("%s: %d %s", body, status, out["error"])
		}
		return string(out["result"])
	}
	call(device.registration(service.URL + "/up/1"))
	added := call(`{"method":"account.addRSS","params":{"feed_url":"` + feed.URL + `","display_name":"Harbour"}}`)
	id := addedFeedAccount(json.RawMessage(added))
	// Never fetched yet, so due: no app asks for it.
	opml, _ := json.Marshal(`<opml version="2.0"><body><outline type="rss" text="Harbour log" xmlUrl="` + feed.URL + `/log"/></body></opml>`)
	call(`{"method":"rss.importOpml","params":{"account":"` + id + `","opml":` + string(opml) + `}}`)
	select {
	case message := <-got:
		for _, want := range []string{`"account":"` + id + `"`, `"itemKey":"`, `"subject":"High water at noon"`} {
			if !strings.Contains(message, want) {
				t.Errorf("push: %s, want %s in it", message, want)
			}
		}
	case <-time.After(20 * time.Second):
		t.Fatal("nothing pushed")
	}
}
