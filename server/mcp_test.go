package main

import (
	"encoding/base64"
	"encoding/json"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

// mcpCore is a worker that logs what it is asked in the profile's file asked,
// and finds a conversation in each account.
const mcpCore = `#!/bin/sh
IFS= read -r bootstrap
echo '{"event":"ready"}'
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$HOME/asked"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\),"method".*/\1/p')
  account=$(printf '%s' "$line" | sed -n 's/.*"account_id":"\([^"]*\)".*/\1/p')
  result='{"ok":true}'
  case "$line" in
    *'"account.list"'*) result='{"accounts":[{"id":"mail","email":"ada@example.com","display_name":"Ada","provider":"imap","aliases":[{"email":"Studio@example.com","name":"Studio"}]},{"id":"other","email":"studio@example.com"}]}' ;;
    *'"mail.threadList"'*) result="{\"threads\":[{\"id\":\"$account#INBOX#1\",\"date\":5}],\"next_cursor\":\"more\"}" ;;
    *'"mcp.compose"'*'"html":""'*) result='{"html":"","text":"Hi\n\nAda","attachments":[]}' ;;
    *'"mcp.compose"'*) result='{"html":"<p>Clean</p>","text":"Clean","attachments":[{"filename":"logo.png","mime":"image/png","inline_id":"logo@meron","data":"iVBORw=="}]}' ;;
    *'"mcp.prepareDelete"'*) result='{"account":"mail","folder":"INBOX","uidvalidity":7,"uids":[3],"messages":[{"uid":3,"subject":"Old tides"}]}' ;;
  esac
  # Not echo: where sh is dash, it makes line breaks of the \n in a result.
  printf '%s\n' "{\"id\":$id,\"result\":$result}"
done
`

type mcpFixture struct {
	*gateway
	page *http.Client
	user string
}

func newMCPFixture(t *testing.T) *mcpFixture {
	t.Helper()
	g := newGateway(t, scriptCore(t, mcpCore))
	f := &mcpFixture{gateway: g, page: g.client()}
	g.signIn(f.page, "ada@example.com", "user1password")
	f.user = g.userID("ada@example.com")
	return f
}

// asked is what the worker was asked to do with method, as it was sent.
func (f *mcpFixture) asked(method string) []string {
	lines := strings.Split(workerFile(f.cfg.Data, f.user, "asked"), "\n")
	return slices.DeleteFunc(lines, func(line string) bool {
		return !strings.Contains(line, `"`+method+`"`)
	})
}

// ask has the user's page run a command, which must go through.
func (f *mcpFixture) ask(method string, params map[string]any, into any) {
	f.t.Helper()
	status, body := f.invoke(f.page, method, params)
	if status != http.StatusOK {
		f.t.Fatalf("%s: %d %s", method, status, body)
	}
	answer := struct{ Result any }{into}
	if err := json.Unmarshal([]byte(body), &answer); err != nil {
		f.t.Fatal(err)
	}
}

type mcpGiven struct {
	Token  string
	Status struct {
		URL     string
		Clients []mcpClient
	}
}

func (f *mcpFixture) give(grant map[string]any) (token, id string) {
	f.t.Helper()
	params := map[string]any{"name": "Helper", "accounts": []string{mailAccount}}
	for key, value := range grant {
		params[key] = value
	}
	var given mcpGiven
	f.ask("mcp.clientSave", params, &given)
	if !validToken(given.Token) || given.Status.URL != f.server.URL+"/mcp" {
		f.t.Fatalf("given: %+v", given)
	}
	return given.Token, given.Status.Clients[len(given.Status.Clients)-1].ID
}

func (f *mcpFixture) post(token, body string, tweak func(*http.Request)) (int, string) {
	f.t.Helper()
	request, _ := http.NewRequest(http.MethodPost, f.server.URL+"/mcp", strings.NewReader(body))
	request.Header.Set("Content-Type", "application/json")
	if token != "" {
		request.Header.Set("Authorization", "Bearer "+token)
	}
	if tweak != nil {
		tweak(request)
	}
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		f.t.Fatal(err)
	}
	defer func() { _ = response.Body.Close() }()
	raw, _ := io.ReadAll(response.Body)
	return response.StatusCode, string(raw)
}

// use calls a tool, and returns what it answered and whether that is an error.
func (f *mcpFixture) use(token, tool string, args map[string]any) (string, bool) {
	f.t.Helper()
	body, _ := json.Marshal(map[string]any{
		"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": map[string]any{"name": tool, "arguments": args},
	})
	status, answer := f.post(token, string(body), nil)
	var response struct {
		Result struct {
			Content []struct{ Text string }
			IsError bool
		}
	}
	if err := json.Unmarshal([]byte(answer), &response); err != nil || status != http.StatusOK || len(response.Result.Content) != 1 {
		f.t.Fatalf("%s: %d %s", tool, status, answer)
	}
	return response.Result.Content[0].Text, response.Result.IsError
}

func (f *mcpFixture) operation(token, tool string, args map[string]any) (id, status string) {
	f.t.Helper()
	answer, failed := f.use(token, tool, args)
	var op struct {
		ID     string `json:"operation_id"`
		Status string
	}
	if failed || json.Unmarshal([]byte(answer), &op) != nil {
		f.t.Fatalf("%s: %s", tool, answer)
	}
	return op.ID, op.Status
}

func (f *mcpFixture) pending() (ids []string) {
	f.t.Helper()
	var waiting []struct{ ID string }
	f.ask("mcp.pending", nil, &waiting)
	for _, op := range waiting {
		ids = append(ids, op.ID)
	}
	return ids
}

func TestMCPSpeaksTheProtocol(t *testing.T) {
	f := newMCPFixture(t)
	token, _ := f.give(nil)
	for _, c := range []struct {
		body   string
		status int
		want   string
	}{
		{`{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}`, 200, `"protocolVersion":"2025-06-18"`},
		{`{"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":"1999-01-01"}}`, 200, `"protocolVersion":"` + mcpVersions[0] + `"`},
		{`{"jsonrpc":"2.0","id":2,"method":"ping"}`, 200, `"result":{}`},
		{`{"jsonrpc":"2.0","method":"notifications/initialized"}`, 202, ""},
		{`{"jsonrpc":"2.0","id":3,"method":"resources/list"}`, 200, `-32601`},
		{`{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"rm"}}`, 200, `-32602`},
		{`[{"jsonrpc":"2.0","id":1,"method":"ping"}]`, 400, `-32700`},
		{`{"id":1,"method":"ping"}`, 400, `-32600`},
		{`nonsense`, 400, `-32700`},
	} {
		if status, body := f.post(token, c.body, nil); status != c.status || !strings.Contains(body, c.want) {
			t.Errorf("%s: %d %s", c.body, status, body)
		}
	}
	ping := `{"jsonrpc":"2.0","id":1,"method":"ping"}`
	if status, _ := f.post(token, ping, func(r *http.Request) { r.Header.Set("MCP-Protocol-Version", "1999-01-01") }); status != http.StatusBadRequest {
		t.Errorf("another version: %d", status)
	}
	if status, _ := f.post(token, ping, func(r *http.Request) { r.Header.Set("Origin", f.server.URL) }); status != http.StatusForbidden {
		t.Errorf("a web page: %d", status)
	}
	if status, _ := f.post(token, ping, func(r *http.Request) { r.Method = http.MethodGet }); status != http.StatusMethodNotAllowed {
		t.Errorf("a stream: %d", status)
	}
	_, listed := f.post(token, `{"jsonrpc":"2.0","id":1,"method":"tools/list"}`, nil)
	if !strings.Contains(listed, `"read_thread"`) || strings.Contains(listed, `"send_message"`) || strings.Contains(listed, `"create_draft"`) {
		t.Errorf("tools of a client that may only read: %s", listed)
	}
}

// A credential is good at /mcp alone, and the apps' and pages' nowhere there:
// a client can't give itself access or approve what it asks.
func TestMCPCredentialsAreTheirOwn(t *testing.T) {
	f := newMCPFixture(t)
	token, id := f.give(nil)
	ping := `{"jsonrpc":"2.0","id":1,"method":"ping"}`
	_, device := f.deviceSignIn(`{"name":"ada@example.com","password":"user1password","device":"phone"}`)
	for _, wrong := range []string{"", "x", device["token"]} {
		if status, _ := f.post(wrong, ping, nil); status != http.StatusUnauthorized {
			t.Errorf("%q: %d", wrong, status)
		}
	}
	for _, method := range []string{"mcp.pending", "account.list"} {
		body := `{"method":"` + method + `","params":{}}`
		if status, _ := f.appRequest(http.MethodPost, "/api/call", token, body, http.DefaultClient); status != http.StatusUnauthorized {
			t.Errorf("%s with a client's credential: %d", method, status)
		}
	}
	// Neither is kept where the disk gives it, or the password, away.
	files := 0
	_ = filepath.WalkDir(f.cfg.Data, func(path string, entry os.DirEntry, _ error) error {
		if !entry.IsDir() && !strings.Contains(path, "/core/") {
			files++
			if raw, _ := os.ReadFile(path); strings.Contains(string(raw), token) || strings.Contains(string(raw), "user1password") {
				t.Errorf("%s holds a secret", path)
			}
		}
		return nil
	})
	if files == 0 {
		t.Fatal("nothing kept")
	}

	// It outlives a restart of the gateway, and its user signing out.
	f.srv.enableMCP(f.keys)
	request, _ := http.NewRequest(http.MethodPost, f.server.URL+"/sign-out", nil)
	response, err := f.page.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	_ = response.Body.Close()
	if answer, failed := f.use(token, "list_accounts", nil); failed || !strings.Contains(answer, "ada@example.com") {
		t.Fatalf("after a restart: %s", answer)
	}

	// Replaced, the old one stops and the client keeps its access.
	f.signIn(f.page, "ada@example.com", "user1password")
	var given mcpGiven
	f.ask("mcp.clientRegenerate", map[string]any{"id": id}, &given)
	if status, _ := f.post(token, ping, nil); status != http.StatusUnauthorized {
		t.Errorf("a replaced credential: %d", status)
	}
	if status, _ := f.post(given.Token, ping, nil); status != http.StatusOK {
		t.Errorf("its replacement: %d", status)
	}
	f.ask("mcp.clientRevoke", map[string]any{"id": id}, &given.Status)
	if status, _ := f.post(given.Token, ping, nil); status != http.StatusUnauthorized || len(given.Status.Clients) != 0 {
		t.Errorf("a revoked credential: %d, %+v", status, given.Status.Clients)
	}
}

// A client whose password the mail server refuses is out until its user
// replaces its credential, as the settings page tells them.
func TestMCPEndsWithItsPassword(t *testing.T) {
	f := newMCPFixture(t)
	token, _ := f.give(nil)
	session, ok := f.srv.mcp.sessions.get(token)
	if !ok {
		t.Fatal("no session")
	}
	f.srv.passwordRefused(session)
	if status, _ := f.post(token, `{"jsonrpc":"2.0","id":1,"method":"ping"}`, nil); status != http.StatusUnauthorized {
		t.Errorf("still in: %d", status)
	}
	var status struct{ Clients []mcpClient }
	f.ask("mcp.status", nil, &status)
	if len(status.Clients) != 1 || !status.Clients[0].Expired || status.Clients[0].Session != "" {
		t.Errorf("clients: %+v", status.Clients)
	}
}

func TestMCPKeepsToItsAccounts(t *testing.T) {
	f := newMCPFixture(t)
	key, err := f.users.credentials(f.user, "user1password").vaultKey()
	if err != nil {
		t.Fatal(err)
	}
	other, err := f.users.addAccount(f.user, key, MailAccount{Email: "studio@example.com"}, passwordSecret("x"))
	if err != nil {
		t.Fatal(err)
	}
	token, _ := f.give(nil)
	if answer, failed := f.use(token, "list_accounts", nil); failed || !strings.Contains(answer, "ada@") || strings.Contains(answer, "studio@") {
		t.Errorf("accounts: %s", answer)
	}
	for _, c := range []struct {
		tool string
		args map[string]any
	}{
		{"list_folders", map[string]any{"account_id": other.ID}},
		{"search_messages", map[string]any{"account_id": "unified"}},
		{"search_messages", map[string]any{"account_id": "view:1"}},
		{"read_thread", map[string]any{"thread_id": other.ID + "#INBOX#1"}},
		{"read_attachment", map[string]any{"account_id": mailAccount, "key": mailAccount + "/../" + other.ID + "/a.txt"}},
		{"create_draft", map[string]any{"account_id": mailAccount, "body": "Hello"}},
		{"search_messages", map[string]any{"account": other.ID}},
	} {
		if answer, failed := f.use(token, c.tool, c.args); !failed {
			t.Errorf("%s %v: %s", c.tool, c.args, answer)
		}
	}
	if answer, failed := f.use(token, "search_messages", nil); failed || strings.Contains(answer, other.ID) || !strings.Contains(answer, `"next_cursor":"more"`) {
		t.Errorf("search: %s", answer)
	}
	searches := f.asked("mail.threadList")
	if len(searches) != 1 {
		t.Errorf("searched: %v", searches)
	}
	for _, line := range searches {
		if strings.Contains(line, other.ID) || strings.Contains(line, "unified") {
			t.Errorf("asked: %s", line)
		}
	}
	// Every account: the real ones, still no view of several.
	all, _ := f.give(map[string]any{"name": "All", "accounts": []string{}, "all_accounts": true})
	if answer, _ := f.use(all, "search_messages", nil); !strings.Contains(answer, other.ID) {
		t.Errorf("search of all: %s", answer)
	}
	if _, failed := f.use(all, "search_messages", map[string]any{"account_id": "unified"}); !failed {
		t.Error("unified taken")
	}
	// One removed is no longer anyone's to read, should its id come back.
	if err := f.srv.mcp.dropAccount(f.user, mailAccount); err != nil {
		t.Fatal(err)
	}
	if _, failed := f.use(token, "list_folders", map[string]any{"account_id": mailAccount}); !failed {
		t.Error("a removed account read")
	}
}

func TestMCPAttachments(t *testing.T) {
	f := newMCPFixture(t)
	token, _ := f.give(nil)
	args := map[string]any{"account_id": mailAccount, "key": "mail/INBOX/3/notes.txt"}
	if answer, failed := f.use(token, "read_attachment", args); !failed || !strings.Contains(answer, "read_thread") {
		t.Errorf("not cached: %s", answer)
	}
	file := filepath.Join(cacheDir(f.cfg.Cache, f.user), workerFolder, "media", "mail/INBOX/3/notes.txt")
	if err := os.MkdirAll(filepath.Dir(file), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(file, []byte("tides"), 0o600); err != nil {
		t.Fatal(err)
	}
	if answer, failed := f.use(token, "read_attachment", args); failed || !strings.Contains(answer, `"data":"dGlkZXM="`) {
		t.Errorf("cached: %s", answer)
	}
}

// What a client sends waits for its user, and goes once, however often asked.
func TestMCPSendsOnceApproved(t *testing.T) {
	f := newMCPFixture(t)
	token, id := f.give(map[string]any{"send": true})
	message := map[string]any{"account_id": mailAccount, "to": "bob@example.com", "subject": "Tides", "body": "At noon", "request_id": "r1"}
	op, status := f.operation(token, "send_message", message)
	if status != mcpPending || !slices.Equal(f.pending(), []string{op}) {
		t.Fatalf("%s, waiting: %v", status, f.pending())
	}
	if again, _ := f.operation(token, "send_message", message); again != op {
		t.Error("asked again, another")
	}
	changed := map[string]any{"account_id": mailAccount, "to": "eve@example.com", "body": "At noon", "request_id": "r1"}
	if _, failed := f.use(token, "send_message", changed); !failed {
		t.Error("another message under the same request_id")
	}
	// Nobody else's to see or approve.
	stranger := f.client()
	f.signIn(stranger, "bob@example.com", "user1password")
	if _, body := f.invoke(stranger, "mcp.pending", nil); strings.Contains(body, op) {
		t.Error("shown to another user")
	}
	if status, _ := f.invoke(stranger, "mcp.resolve", map[string]any{"id": op, "approve": true}); status != http.StatusUnprocessableEntity {
		t.Errorf("approved by another user: %d", status)
	}
	if sent := f.asked("mail.send"); len(sent) != 0 {
		t.Fatalf("sent before its approval: %v", sent)
	}
	var done struct{ Status string }
	f.ask("mcp.resolve", map[string]any{"id": op, "approve": true}, &done)
	if done.Status != mcpCompleted {
		t.Fatalf("approved: %s", done.Status)
	}
	f.ask("mcp.resolve", map[string]any{"id": op, "approve": true}, &done)
	if _, status := f.operation(token, "send_message", message); status != mcpCompleted {
		t.Errorf("asked again once sent: %s", status)
	}
	if sent := f.asked("mail.send"); len(sent) != 1 || !strings.Contains(sent[0], "bob@example.com") {
		t.Fatalf("sent: %v", sent)
	}

	// Refused, or its client's access changed: not sent.
	message["request_id"] = "r2"
	op, _ = f.operation(token, "send_message", message)
	f.ask("mcp.resolve", map[string]any{"id": op, "approve": false}, &done)
	if done.Status != mcpDenied {
		t.Errorf("refused: %s", done.Status)
	}
	message["request_id"] = "r3"
	op, _ = f.operation(token, "send_message", message)
	f.ask("mcp.clientSave", map[string]any{"id": id, "name": "Helper", "accounts": []string{mailAccount}}, &mcpGiven{})
	if answer, _ := f.use(token, "operation_status", map[string]any{"operation_id": op}); !strings.Contains(answer, mcpCancelled) {
		t.Errorf("after its access changed: %s", answer)
	}
	if _, failed := f.use(token, "send_message", message); !failed {
		t.Error("sends without the permission")
	}
	if sent := f.asked("mail.send"); len(sent) != 1 {
		t.Fatalf("sent: %v", sent)
	}
	var seen struct{ Activity []mcpActivity }
	f.ask("mcp.status", nil, &seen)
	if !slices.ContainsFunc(seen.Activity, func(a mcpActivity) bool { return a.Tool == "send_message" && a.OK && a.Client == "Helper" }) {
		t.Errorf("activity: %+v", seen.Activity)
	}
}

func TestMCPActsWithoutAskingWhereAllowed(t *testing.T) {
	f := newMCPFixture(t)
	token, _ := f.give(map[string]any{"delete": true, "delete_without_confirmation": true, "send_without_confirmation": true, "organize": true, "drafts": true})
	args := map[string]any{"account_id": mailAccount, "folder_id": "INBOX", "uids": []int{3}, "request_id": "r1"}
	for range 2 {
		if _, status := f.operation(token, "delete_permanently", args); status != mcpCompleted {
			t.Fatalf("deleting: %s", status)
		}
	}
	// Exactly what was shown, once.
	if deleted := f.asked("mcp.delete"); len(deleted) != 1 || !strings.Contains(deleted[0], `"uidvalidity":7`) {
		t.Errorf("deleted: %v", deleted)
	}
	if answer, failed := f.use(token, "organize_messages", map[string]any{"account_id": mailAccount, "folder_id": "INBOX", "uids": []int{3}, "action": "archive"}); failed {
		t.Error(answer)
	}
	for _, bad := range []map[string]any{
		{"account_id": mailAccount, "folder_id": "INBOX", "uids": []int{3, 3}, "action": "archive"},
		{"account_id": mailAccount, "folder_id": "INBOX", "uids": []int{3}, "action": "shred"},
		{"account_id": mailAccount, "folder_id": "INBOX", "uids": []int{3}, "action": "move"},
	} {
		if _, failed := f.use(token, "organize_messages", bad); !failed {
			t.Errorf("taken: %v", bad)
		}
	}
	if answer, failed := f.use(token, "create_folder", map[string]any{"account_id": mailAccount, "name": " Work/Invoices "}); failed {
		t.Error(answer)
	}
	for _, bad := range []map[string]any{
		{"account_id": mailAccount, "name": " "},
		{"account_id": mailAccount, "name": "Work\r\nA1 DELETE INBOX"},
		{"account_id": "elsewhere", "name": "Work"},
	} {
		if _, failed := f.use(token, "create_folder", bad); !failed {
			t.Errorf("taken: %v", bad)
		}
	}
	if created := f.asked("mail.folderCreate"); len(created) != 1 || !strings.Contains(created[0], `"name":"Work/Invoices"`) {
		t.Errorf("created: %v", created)
	}
	if answer, failed := f.use(token, "create_draft", map[string]any{"account_id": mailAccount, "subject": "Hi\r\nBcc: eve@example.com", "body": "x"}); !failed {
		t.Errorf("a header with a line break: %s", answer)
	}
	if answer, failed := f.use(token, "create_draft", map[string]any{"account_id": mailAccount, "body": "Draft"}); failed || !strings.Contains(answer, "draft_id") {
		t.Errorf("draft: %s", answer)
	}
	if _, failed := f.use(token, "send_message", map[string]any{"account_id": mailAccount, "to": "bob@example.com", "body": "x", "request_id": "r2"}); !failed {
		t.Error("sends without the permission")
	}
}

func TestMCPSenderAndHTML(t *testing.T) {
	f := newMCPFixture(t)
	token, _ := f.give(map[string]any{"drafts": true, "send": true})
	if answer, _ := f.use(token, "list_accounts", nil); !strings.Contains(answer, `"send_as"`) || !strings.Contains(answer, "Studio@example.com") {
		t.Errorf("accounts: %s", answer)
	}
	if answer, failed := f.use(token, "create_draft", map[string]any{"account_id": mailAccount, "from": "studio@example.com", "html": "<p id=x>Clean</p>"}); failed {
		t.Fatal(answer)
	}
	// The gateway's JSON escapes < and >.
	saved := f.asked("mail.saveDraft")
	if len(saved) != 1 || !strings.Contains(saved[0], `"from":"Studio@example.com"`) || !strings.Contains(saved[0], `"body":"Clean"`) || strings.Contains(saved[0], "id=x") {
		t.Fatalf("saved: %v", saved)
	}
	for _, bad := range []map[string]any{
		{"from": "bob@example.com", "body": "x"},
		{"body": "x", "html": "<p>x</p>"},
		{"subject": "x"},
	} {
		bad["account_id"] = mailAccount
		if _, failed := f.use(token, "create_draft", bad); !failed {
			t.Errorf("taken: %v", bad)
		}
	}
	message := map[string]any{"account_id": mailAccount, "from": "studio@example.com", "to": "bob@example.com", "body": "x", "request_id": "r1"}
	op, _ := f.operation(token, "send_message", message)
	if _, body := f.invoke(f.page, "mcp.pending", nil); !strings.Contains(body, `"from":"Studio@example.com"`) {
		t.Errorf("preview: %s", body)
	}
	f.ask("mcp.resolve", map[string]any{"id": op, "approve": true}, &struct{}{})
	if sent := f.asked("mail.send"); len(sent) != 1 || !strings.Contains(sent[0], `"from":"Studio@example.com"`) {
		t.Errorf("sent: %v", sent)
	}
	if saved := f.asked("mail.saveDraft"); len(saved) != 1 {
		t.Errorf("saved: %v", saved)
	}
}

func TestMCPSignature(t *testing.T) {
	f := newMCPFixture(t)
	token, _ := f.give(map[string]any{"organize": true})
	if _, failed := f.use(token, "list_signatures", map[string]any{"account_id": mailAccount}); !failed {
		t.Error("lists signatures to a client that may not write")
	}
	token, _ = f.give(map[string]any{"drafts": true, "send": true})
	if answer, failed := f.use(token, "list_signatures", map[string]any{"account_id": mailAccount}); failed || len(f.asked("mcp.signatures")) != 1 {
		t.Error(answer)
	}
	if answer, failed := f.use(token, "create_draft", map[string]any{"account_id": mailAccount, "html": "<p>Hi</p>", "signature": "default"}); failed {
		t.Error(answer)
	}
	if saved := f.asked("mail.saveDraft"); len(saved) != 1 || !strings.Contains(saved[0], `"inline_id":"logo@meron"`) {
		t.Errorf("saved: %v", saved)
	}
	// The user approves the message as it is sent, and a retry composes nothing.
	args := map[string]any{"account_id": mailAccount, "to": "bob@example.com", "body": "Hi", "signature": "own:work", "request_id": "r1"}
	op, _ := f.operation(token, "send_message", args)
	if _, body := f.invoke(f.page, "mcp.pending", nil); !strings.Contains(body, `"body":"Hi\n\nAda"`) {
		t.Errorf("pending: %s", body)
	}
	composed := len(f.asked("mcp.compose"))
	if again, _ := f.operation(token, "send_message", args); again != op || len(f.asked("mcp.compose")) != composed {
		t.Error("a retry was composed anew")
	}
	f.ask("mcp.resolve", map[string]any{"id": op, "approve": true}, &struct{}{})
	if sent := f.asked("mail.send"); len(sent) != 1 || !strings.Contains(sent[0], `"body":"Hi\n\nAda"`) {
		t.Errorf("sent: %v", sent)
	}
}

func TestMCPRequestsExpire(t *testing.T) {
	f := newMCPFixture(t)
	token, _ := f.give(map[string]any{"send": true})
	op, _ := f.operation(token, "send_message", map[string]any{"account_id": mailAccount, "to": "bob@example.com", "body": "x", "request_id": "r1"})
	f.srv.mcp.mu.Lock()
	f.srv.mcp.operations[op].created = time.Now().Add(-mcpApprovalWait)
	f.srv.mcp.mu.Unlock()
	if ids := f.pending(); len(ids) != 0 {
		t.Errorf("still waiting: %v", ids)
	}
	var done struct{ Status string }
	f.ask("mcp.resolve", map[string]any{"id": op, "approve": true}, &done)
	if done.Status != mcpExpired || len(f.asked("mail.send")) != 0 {
		t.Errorf("approved too late: %s", done.Status)
	}
}

func TestMCPTurnedOff(t *testing.T) {
	g := newGateway(t, "/nonexistent", func(cfg *Config) { cfg.NoMCP = true })
	f := &mcpFixture{gateway: g, page: g.client()}
	g.signIn(f.page, "ada@example.com", "user1password")
	if status, _ := f.post("x", `{}`, nil); status != http.StatusNotFound {
		t.Errorf("/mcp: %d", status)
	}
	if status, _ := g.invoke(f.page, "mcp.status", nil); status != http.StatusForbidden {
		t.Errorf("mcp.status: %d", status)
	}
	if slices.Contains(g.srv.serverInfo().Commands, "mcp.status") {
		t.Error("offered")
	}
}

// The tools' schemas name arguments there are, and need ones they take.
func TestMCPToolSchemas(t *testing.T) {
	encoded, _ := json.Marshal(mcpArgs{
		AccountID: "x", FolderID: "x", Query: "x", Filter: "x", BeforeCursor: "x", ServerSearch: true, ThreadID: "x", Key: "x",
		To: "x", Cc: "x", Bcc: "x", Subject: "x", Signature: "x", From: "x", Body: "x", HTML: "x", InReplyTo: "x", References: "x", DraftID: "x", UIDs: []uint32{1},
		Name: "x", Action: "x", TargetFolderID: "x", Add: []string{"x"}, Remove: []string{"x"}, RequestID: "x", OperationID: "x",
		Filename: "x", Attachments: []string{"x"}, KeepAttachments: new(bool),
	})
	var known map[string]any
	_ = json.Unmarshal(encoded, &known)
	for _, tool := range mcpTools {
		for name := range tool.takes {
			if known[name] == nil {
				t.Errorf("%s takes %s, which nothing reads", tool.name, name)
			}
		}
		for _, name := range tool.needs {
			if tool.takes[name] == nil {
				t.Errorf("%s needs %s, which it doesn't take", tool.name, name)
			}
		}
	}
}

// The real core answers what the tools ask it.
func TestTheCoreAnswersMCP(t *testing.T) {
	endpoint, got := smtpServer(t)
	g := newGateway(t, coreBinary(t), func(cfg *Config) { cfg.SMTP, cfg.AllowPrivateHosts = endpoint, true })
	f := &mcpFixture{gateway: g, page: g.client()}
	g.signIn(f.page, "ada@example.com", "user1password")
	token, _ := f.give(map[string]any{"send": true, "send_without_confirmation": true, "organize": true, "delete": true})
	for tool, want := range map[string]string{"list_accounts": "ada@example.com", "search_messages": `"threads":[]`} {
		if answer, failed := f.use(token, tool, nil); failed || !strings.Contains(answer, want) {
			t.Errorf("%s: %s", tool, answer)
		}
	}
	for _, tool := range []string{"list_folders", "list_tags"} {
		if answer, failed := f.use(token, tool, map[string]any{"account_id": mailAccount}); failed {
			t.Errorf("%s: %s", tool, answer)
		}
	}
	if answer, failed := f.use(token, "list_signatures", map[string]any{"account_id": mailAccount}); failed || !strings.Contains(answer, `"signatures":[]`) {
		t.Errorf("list_signatures: %s", answer)
	}
	// No mail server to do these on, but the worker takes them up.
	for tool, more := range map[string]any{"organize_messages": "archive", "delete_permanently": nil} {
		args := map[string]any{"account_id": mailAccount, "folder_id": "INBOX", "uids": []int{3}}
		if more != nil {
			args["action"] = more
		} else {
			args["request_id"] = "d1"
		}
		if answer, failed := f.use(token, tool, args); !failed || strings.Contains(answer, "not available") || strings.Contains(answer, "unknown") {
			t.Errorf("%s: %s", tool, answer)
		}
	}
	if answer, failed := f.use(token, "create_folder", map[string]any{"account_id": mailAccount, "name": "Invoices"}); !failed || strings.Contains(answer, "not available") || strings.Contains(answer, "unknown") {
		t.Errorf("create_folder: %s", answer)
	}
	message := map[string]any{"account_id": mailAccount, "to": "bob@example.com", "subject": "Lighthouse", "body": "At the pier", "request_id": "r1"}
	if answer, failed := f.use(token, "send_message", message); failed {
		t.Fatal(answer)
	}
	select {
	case message := <-got:
		if !strings.Contains(message, "Subject: Lighthouse") || !strings.Contains(message, "At the pier") {
			t.Errorf("message: %s", message)
		}
	case <-time.After(20 * time.Second):
		t.Fatal("never sent")
	}
}

func TestMCPDraftAttachments(t *testing.T) {
	f := newMCPFixture(t)
	reader, _ := f.give(nil)
	if _, failed := f.use(reader, "create_upload", map[string]any{"account_id": mailAccount, "filename": "a.pdf"}); !failed {
		t.Error("an upload for a client that may not write drafts")
	}
	token, id := f.give(map[string]any{"drafts": true})
	other, _ := f.give(map[string]any{"drafts": true})
	upload := func(name string) (id, url string) {
		t.Helper()
		answer, failed := f.use(token, "create_upload", map[string]any{"account_id": mailAccount, "filename": name})
		var made struct {
			ID  string `json:"upload_id"`
			URL string `json:"upload_url"`
		}
		if failed || json.Unmarshal([]byte(answer), &made) != nil || !strings.HasPrefix(made.URL, f.server.URL+"/mcp/uploads/") {
			t.Fatal(answer)
		}
		return made.ID, made.URL
	}
	send := func(url, content string, header ...string) int {
		t.Helper()
		request, _ := http.NewRequest(http.MethodPut, url, strings.NewReader(content))
		if len(header) == 2 {
			request.Header.Set(header[0], header[1])
		}
		response, err := http.DefaultClient.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		_ = response.Body.Close()
		return response.StatusCode
	}
	stored := func() int {
		files, _ := os.ReadDir(filepath.Join(cacheDir(f.cfg.Cache, f.user), outgoingFolder))
		return len(files)
	}

	file, url := upload("../Report.pdf")
	draft := map[string]any{"account_id": mailAccount, "body": "Hi", "attachments": []string{file}}
	if _, failed := f.use(token, "create_draft", draft); !failed {
		t.Error("attached a file that was never sent")
	}
	for want, status := range map[int]int{
		http.StatusForbidden:            send(url, "x", "Origin", "https://example.com"),
		http.StatusUnsupportedMediaType: send(url, "x", "Content-Type", "multipart/form-data; boundary=x"),
		http.StatusNotFound:             send(f.server.URL+"/mcp/uploads/unknown", "x"),
		http.StatusOK:                   send(url, "%PDF-1.7"),
	} {
		if status != want {
			t.Errorf("upload: %d, want %d", status, want)
		}
	}
	if status := send(url, "other"); status != http.StatusConflict || stored() != 1 {
		t.Errorf("second file: %d, %d stored", status, stored())
	}
	if _, failed := f.use(other, "create_draft", draft); !failed {
		t.Error("another client took the upload")
	}
	if _, failed := f.use(token, "create_draft", map[string]any{"account_id": mailAccount, "body": "Hi", "attachments": []string{file, file}}); !failed {
		t.Error("took one upload twice")
	}
	if answer, failed := f.use(token, "create_draft", draft); failed {
		t.Fatal(answer)
	}
	data := base64.StdEncoding.EncodeToString([]byte("%PDF-1.7"))
	saved := f.asked("mail.saveDraft")
	if len(saved) != 1 || strings.Contains(saved[0], "keep_attachments") || strings.Contains(saved[0], `"key"`) {
		t.Fatalf("saved: %v", saved)
	}
	for _, want := range []string{`"filename":"Report.pdf"`, `"mime":"application/pdf"`, `"data":"` + data + `"`} {
		if !strings.Contains(saved[0], want) {
			t.Errorf("no %s in %s", want, saved[0])
		}
	}
	if _, failed := f.use(token, "create_draft", draft); !failed || stored() != 0 {
		t.Errorf("used upload is still there: %d stored", stored())
	}

	update := map[string]any{"account_id": mailAccount, "draft_id": "<a@example.com>", "body": "Hi"}
	for i, keep := range []bool{true, false} {
		if !keep {
			update["keep_attachments"] = false
		}
		if answer, failed := f.use(token, "update_draft", update); failed {
			t.Fatal(answer)
		}
		if saved := f.asked("mail.saveDraft"); strings.Contains(saved[i+1], `"keep_attachments":true`) != keep {
			t.Errorf("keep %v: %s", keep, saved[i+1])
		}
	}

	// One no draft used goes on its own.
	file, url = upload("a.txt")
	if status := send(url, "x"); status != http.StatusOK || stored() != 1 {
		t.Fatalf("upload: %d, %d stored", status, stored())
	}
	f.srv.sweepUploads()
	if stored() != 1 {
		t.Error("swept too early")
	}
	f.srv.mcp.mu.Lock()
	f.srv.mcp.uploads[file].expires = time.Now().Add(-time.Second)
	f.srv.mcp.mu.Unlock()
	f.srv.sweepUploads()
	if stored() != 0 {
		t.Error("expired upload stays")
	}

	// Once the credential is replaced, or access revoked, a URL handed out
	// before is worth nothing.
	_, url = upload("b.txt")
	var given mcpGiven
	f.ask("mcp.clientRegenerate", map[string]any{"id": id}, &given)
	if status := send(url, "x"); status != http.StatusNotFound {
		t.Errorf("after replacing the credential: %d", status)
	}
	token = given.Token
	_, url = upload("b.txt")
	f.ask("mcp.clientRevoke", map[string]any{"id": id}, &struct{}{})
	if status := send(url, "x"); status != http.StatusNotFound {
		t.Errorf("after revoking: %d", status)
	}
}
