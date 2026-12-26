//go:build integration

package meron

import (
	"context"
	"fmt"
	"net/http"
	"reflect"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

func TestIntegrationMCPRules(t *testing.T) {
	sidecar, _ := startSidecar(t)
	app := &App{sidecar: sidecar}
	s := testMCPService(t, app, false)
	s.config.Clients[0].Organize = true
	session := connectTestMCP(t, s)
	list, err := session.ListTools(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	for _, tool := range list.Tools {
		if strings.HasSuffix(tool.Name, "_rule") || strings.HasSuffix(tool.Name, "_rules") || tool.Name == "list_rule_targets" {
			t.Fatalf("rule tool without Manage mail rules: %s", tool.Name)
		}
	}

	s.mu.Lock()
	s.config.Clients[0].Accounts = nil
	s.config.Clients[0].Organize = false
	s.config.Clients[0].ManageRules = true
	s.mu.Unlock()

	call := func(name string, args map[string]any) map[string]any {
		t.Helper()
		return operationResult(t, callMCP(t, session, name, args))
	}
	listRules := func() []any {
		t.Helper()
		return call("list_rules", map[string]any{})["rules"].([]any)
	}
	create := func(rule map[string]any) map[string]any {
		t.Helper()
		return call("create_rule", map[string]any{"rule": rule})["rule"].(map[string]any)
	}
	first := create(map[string]any{
		"conditions": []map[string]any{{"field": "subject", "value": "Invoice"}, {"field": "attachment"}},
		"trigger":    "read", "delay_seconds": 300, "tags": []string{" Receipts "}, "disabled": true,
	})
	id := str(first, "id")
	if id == "" || !reflect.DeepEqual(first["tags"], []any{"receipts"}) || first["disabled"] != true {
		t.Fatalf("created rule = %v", first)
	}
	snapshot := []any{first}
	second := create(map[string]any{"star": true})
	if second["disabled"] != true {
		t.Fatalf("new rule was enabled by default: %v", second)
	}
	if targets := call("list_rule_targets", map[string]any{}); len(targets["accounts"].([]any)) != 0 {
		t.Fatalf("targets of an empty profile = %v", targets)
	}
	age := create(map[string]any{"trigger": "age", "star": true})
	if !callMCP(t, session, "update_rule", map[string]any{
		"rule_id": age["id"], "rule": map[string]any{"disabled": false},
	}).IsError {
		t.Fatal("activated an age rule over MCP")
	}
	call("delete_rule", map[string]any{"rule_id": age["id"]})
	updated := call("update_rule", map[string]any{
		"rule_id": id, "rule": map[string]any{"move_to": "archive"},
	})["rule"].(map[string]any)
	if updated["id"] != id || updated["move_to"] != "archive" || updated["disabled"] != true ||
		!reflect.DeepEqual(updated["tags"], first["tags"]) || !reflect.DeepEqual(updated["conditions"], first["conditions"]) {
		t.Fatalf("updated rule = %v", updated)
	}

	failed := callMCP(t, session, "update_rule", map[string]any{
		"rule_id": id, "rule": map[string]any{"move_to": "", "tags": []string{}},
	})
	if !failed.IsError || !reflect.DeepEqual(listRules(), []any{updated, second}) {
		t.Fatal("invalid edit changed the list or a valid edit changed rule order")
	}
	updated = call("update_rule", map[string]any{
		"rule_id": id, "rule": map[string]any{"disabled": false, "tags": []string{}, "delay_seconds": 0},
	})["rule"].(map[string]any)
	if updated["disabled"] != false || len(updated["tags"].([]any)) != 0 || updated["delay_seconds"] != float64(0) {
		t.Fatalf("explicitly cleared fields = %v", updated)
	}
	if !callMCP(t, session, "create_rule", map[string]any{
		"rule": map[string]any{"star": true, "accounts": []string{"unknown"}},
	}).IsError {
		t.Fatal("created a rule for an unknown account")
	}
	if !callMCP(t, session, "delete_rule", map[string]any{"rule_id": "missing"}).IsError {
		t.Fatal("deleted a missing rule")
	}
	stale := callMap(t, sidecar, "rules.set", map[string]any{"rules": snapshot, "expected_rules": snapshot})
	if stale["conflict"] != true || !reflect.DeepEqual(stale["rules"], listRules()) {
		t.Fatalf("stale desktop save = %v", stale)
	}
	if _, err := app.runRule(map[string]any{"id": id, "expected_rule": first}); err == nil {
		t.Fatal("ran a changed rule using its old definition")
	}
	if _, err := app.InvokeContext(context.Background(), "mail.ruleMatches", map[string]any{"id": id, "expected_rule": first}); err == nil {
		t.Fatal("counted matches for a changed rule using its old definition")
	}
	call("delete_rule", map[string]any{"rule_id": id})
	visible, err := app.InvokeContext(context.Background(), "mail.rules", map[string]any{})
	if err != nil || !reflect.DeepEqual(visible.(map[string]any)["rules"], []any{second}) {
		t.Fatalf("desktop rules after deletion = %v (%v)", visible, err)
	}

	// Several rules at once are saved together or not at all, disabled by default.
	pattern := map[string]any{"field": "subject", "value": `^invoice \d+`, "regex": true, "ignore_accents": true}
	if failed := callMCP(t, session, "import_rules", map[string]any{"rules": []map[string]any{
		{"conditions": []map[string]any{pattern}, "star": true},
		{"conditions": []map[string]any{{"field": "subject", "value": "(", "regex": true}}, "star": true},
	}}); !failed.IsError || len(listRules()) != 1 {
		t.Fatal("imported some rules of a batch with an invalid pattern")
	}
	if !callMCP(t, session, "import_rules", map[string]any{"rules": []map[string]any{
		{"trigger": "age", "delay_seconds": 60, "star": true, "disabled": false},
	}}).IsError {
		t.Fatal("imported an enabled age rule over MCP")
	}
	imported := call("import_rules", map[string]any{"rules": []map[string]any{
		{"conditions": []map[string]any{pattern, {"field": "body", "value": "paid", "skip_quoted": true}}, "star": true},
		{"conditions": []map[string]any{{"field": "folder", "value": "Lists"}}, "tags": []string{"lists"}},
	}})["rules"].([]any)
	if len(imported) != 2 || len(listRules()) != 3 {
		t.Fatalf("imported rules = %v", imported)
	}
	saved := imported[0].(map[string]any)
	if saved["disabled"] != true || !reflect.DeepEqual(saved["conditions"], []any{
		map[string]any{"field": "subject", "value": `^invoice \d+`, "negate": false, "regex": true, "ignore_accents": true},
		map[string]any{"field": "body", "value": "paid", "negate": false, "skip_quoted": true},
	}) {
		t.Fatalf("imported rule = %v", saved)
	}

	// What list_rules returns imports back as new rules.
	again := call("import_rules", map[string]any{"rules": []any{saved}})["rules"].([]any)
	if copied := again[0].(map[string]any); copied["id"] == saved["id"] || !reflect.DeepEqual(copied["conditions"], saved["conditions"]) {
		t.Fatalf("round-tripped rule = %v", copied)
	}
	imported = append(imported, again...)

	// A dry run takes a saved rule or a draft without actions, and changes nothing.
	tested := call("test_rule", map[string]any{"rule_id": str(saved, "id")})
	if tested["count"] != float64(0) || len(tested["messages"].([]any)) != 0 {
		t.Fatalf("test_rule = %v", tested)
	}
	call("test_rule", map[string]any{"rule": map[string]any{"conditions": []map[string]any{pattern}}})
	if !callMCP(t, session, "test_rule", map[string]any{}).IsError {
		t.Fatal("tested without a rule")
	}
	if !callMCP(t, session, "test_rule", map[string]any{"rule": map[string]any{"conditions": []map[string]any{{"field": "subject", "value": "[", "regex": true}}}}).IsError {
		t.Fatal("tested an invalid pattern")
	}

	// Running a rule wants it on, and with nothing to take there is nothing to approve.
	if !callMCP(t, session, "run_rule", map[string]any{"rule_id": str(saved, "id"), "request_id": "run-1"}).IsError {
		t.Fatal("ran a disabled rule")
	}
	call("update_rule", map[string]any{"rule_id": str(saved, "id"), "rule": map[string]any{"disabled": false}})
	ran := call("run_rule", map[string]any{"rule_id": str(saved, "id"), "request_id": "run-2"})
	if ran["status"] != "completed" || ran["result"].(map[string]any)["count"] != float64(0) {
		t.Fatalf("run_rule with no matches = %v", ran)
	}
	// Its outcome is kept for a retry, even once the permission is gone.
	if again := call("run_rule", map[string]any{"rule_id": str(saved, "id"), "request_id": "run-2"}); again["operation_id"] != ran["operation_id"] {
		t.Fatalf("retried run_rule = %v, first %v", again, ran)
	}
	for _, rule := range imported {
		call("delete_rule", map[string]any{"rule_id": str(rule.(map[string]any), "id")})
	}

	s.mu.Lock()
	s.config.Clients[0].ManageRules = false
	s.mu.Unlock()
	result, err := session.CallTool(context.Background(), &mcp.CallToolParams{Name: "list_rules", Arguments: map[string]any{}})
	if err == nil && !result.IsError {
		t.Fatal("existing session can still list rules after permission was removed")
	}
}

// Exercise the public MCP transport against the real core and mail server.
// Mutations are checked over independent IMAP connections, not the core cache.
func TestIntegrationMCP(t *testing.T) {
	server := startMailServer(t)
	sidecar, _ := startSidecar(t)
	connectAccount(t, sidecar, server, "allowed", "alice@mail.test")
	connectAccount(t, sidecar, server, "excluded", "bob@mail.test")
	app := &App{sidecar: sidecar}
	s := testMCPService(t, app, true)
	s.config.Clients[0].Send = true
	s.config.Clients[0].Organize = true
	s.config.Clients[0].Delete = true

	// Each subtest gets its own HTTP session and deadline.
	appendMessage := func(t *testing.T, user, folder, subject string) uint32 {
		t.Helper()
		imapAppend(t, server.imapPort, user, testPassword, folder, rawMessage([]string{
			"From: sender@mail.test", "To: " + user,
			"Subject: " + subject, fmt.Sprintf("Message-ID: <%s@mail.test>", strings.ReplaceAll(subject, " ", "-")),
			"Content-Type: text/plain; charset=utf-8",
		}, "Body for "+subject))
		return mcpAssertServerCopies(t, server, user, folder, subject, 1)[0]
	}

	t.Run("search read and account isolation", func(t *testing.T) {
		session := connectTestMCP(t, s)
		subject := "MCP visible message"
		uid := appendMessage(t, "alice@mail.test", "INBOX", subject)
		appendMessage(t, "bob@mail.test", "INBOX", "MCP private message")
		pollInbox(t, sidecar, "allowed", func(m map[string]any) bool { return str(m, "subject") == subject })
		private := pollInbox(t, sidecar, "excluded", func(m map[string]any) bool { return str(m, "subject") == "MCP private message" })

		accounts := operationResult(t, callMCP(t, session, "list_accounts", map[string]any{}))["accounts"].([]any)
		if len(accounts) != 1 || accounts[0].(map[string]any)["id"] != "allowed" {
			t.Fatalf("account leak: %v", accounts)
		}
		for _, args := range []map[string]any{
			{},
			{"account_id": "allowed", "query": subject, "server_search": true},
		} {
			result := operationResult(t, callMCP(t, session, "search_messages", args))
			threads := result["results"].(map[string]any)["threads"].([]any)
			if len(threads) != 1 || threads[0].(map[string]any)["subject"] != subject {
				t.Fatalf("search = %v", result)
			}
			thread := threads[0].(map[string]any)
			mcpWaitForBody(t, session, str(thread, "thread_id"), "Body for "+subject)
		}
		for _, tc := range []struct {
			tool string
			args map[string]any
		}{
			{"search_messages", map[string]any{"account_id": "excluded"}},
			{"read_thread", map[string]any{"thread_id": formatImapThreadID("excluded", "INBOX", str(private, "thread_key"))}},
			{"delete_permanently", map[string]any{"account_id": "excluded", "folder_id": "INBOX", "uids": []uint32{num(private, "uid")}, "request_id": "forbidden-delete"}},
		} {
			if !callMCP(t, session, tc.tool, tc.args).IsError {
				t.Fatalf("allowed access to excluded account: %s", tc.tool)
			}
		}
		mcpAssertServerCopies(t, server, "bob@mail.test", "INBOX", "MCP private message", 1)
		mcpAssertServerCopies(t, server, "alice@mail.test", "INBOX", subject, 1)
		if flags := imapFlags(t, server.imapPort, "alice@mail.test", testPassword, "INBOX", uid); strings.Contains(flags, `\Seen`) {
			t.Fatalf("MCP read marked message seen: %s", flags)
		}
	})

	t.Run("draft create update and trash", func(t *testing.T) {
		session := connectTestMCP(t, s)
		args := map[string]any{"account_id": "allowed", "to": "bob@mail.test", "subject": "MCP original draft", "body": "Original draft body"}
		created := operationResult(t, callMCP(t, session, "create_draft", args))
		mcpAssertServerCopies(t, server, "alice@mail.test", "Drafts", "MCP original draft", 1)
		args["draft_id"] = created["draft_id"]
		args["subject"] = "MCP updated draft"
		args["body"] = "Updated draft body"
		operationResult(t, callMCP(t, session, "update_draft", args))
		mcpAssertServerCopies(t, server, "alice@mail.test", "Drafts", "MCP original draft", 0)
		uids := mcpAssertServerCopies(t, server, "alice@mail.test", "Drafts", "MCP updated draft", 1)
		client := dialIMAP(t, server.imapPort, "alice@mail.test", testPassword)
		client.selectFolder("Drafts")
		body := strings.Join(client.do("UID FETCH %d (BODY.PEEK[TEXT])", uids[0]), "\n")
		client.close()
		if !strings.Contains(body, "Updated draft body") || strings.Contains(body, "Original draft body") {
			t.Fatalf("server draft body = %s", body)
		}
		mcpAssertServerCopies(t, server, "bob@mail.test", "INBOX", "MCP original draft", 0)
		mcpAssertServerCopies(t, server, "bob@mail.test", "INBOX", "MCP updated draft", 0)
		operationResult(t, callMCP(t, session, "organize_messages", map[string]any{"account_id": "allowed", "folder_id": "Drafts", "uids": uids, "action": "trash"}))
		mcpAssertServerCopies(t, server, "alice@mail.test", "Drafts", "MCP updated draft", 0)
		mcpAssertServerCopies(t, server, "alice@mail.test", "Trash", "MCP updated draft", 1)
	})

	t.Run("draft attachments are added and kept", func(t *testing.T) {
		session := connectTestMCP(t, s)
		upload := func(name, content string) string {
			id, url := newMCPUpload(t, session, name)
			if code, body := sendMCPUpload(t, s, url, http.MethodPut, content, nil); code != http.StatusOK {
				t.Fatalf("upload: %d %s", code, body)
			}
			return id
		}
		requireFiles := func(subject string, names ...string) {
			t.Helper()
			uids := mcpAssertServerCopies(t, server, "alice@mail.test", "Drafts", subject, 1)
			client := dialIMAP(t, server.imapPort, "alice@mail.test", testPassword)
			client.selectFolder("Drafts")
			raw := strings.Join(client.do("UID FETCH %d (BODY.PEEK[])", uids[0]), "\n")
			client.close()
			for _, name := range []string{"first", "second"} {
				has := strings.Contains(raw, name+".csv") && strings.Contains(raw, name+" file")
				if has != slices.Contains(names, name) {
					t.Fatalf("%s: has %s = %v: %s", subject, name, has, raw)
				}
			}
		}
		args := map[string]any{"account_id": "allowed", "subject": "MCP files one", "body": "One", "attachments": []string{upload("first.csv", "first file")}}
		created := operationResult(t, callMCP(t, session, "create_draft", args))
		args["draft_id"] = created["draft_id"]
		requireFiles("MCP files one", "first")
		args["subject"], args["attachments"] = "MCP files two", []string{upload("second.csv", "second file")}
		operationResult(t, callMCP(t, session, "update_draft", args))
		mcpAssertServerCopies(t, server, "alice@mail.test", "Drafts", "MCP files one", 0)
		requireFiles("MCP files two", "first", "second")
		delete(args, "attachments")
		args["subject"] = "MCP files three"
		operationResult(t, callMCP(t, session, "update_draft", args))
		requireFiles("MCP files three", "first", "second")
		args["subject"], args["keep_attachments"] = "MCP files four", false
		operationResult(t, callMCP(t, session, "update_draft", args))
		requireFiles("MCP files four")
	})

	t.Run("formatted draft from an alias", func(t *testing.T) {
		callMap(t, sidecar, "account.setAliases", map[string]any{"id": "allowed", "aliases": []map[string]any{{"email": "studio@mail.test", "name": "Studio"}}})
		session := connectTestMCP(t, s)
		operationResult(t, callMCP(t, session, "create_draft", map[string]any{"account_id": "allowed", "from": "studio@mail.test", "to": "bob@mail.test", "subject": "MCP formatted draft", "html": "<p onclick=\"x()\">Some <strong>bold</strong> text</p>"}))
		uids := mcpAssertServerCopies(t, server, "alice@mail.test", "Drafts", "MCP formatted draft", 1)
		client := dialIMAP(t, server.imapPort, "alice@mail.test", testPassword)
		client.selectFolder("Drafts")
		raw := strings.Join(client.do("UID FETCH %d (BODY.PEEK[])", uids[0]), "\n")
		client.close()
		for _, want := range []string{"studio@mail.test", "text/plain", "text/html", "<strong>bold</strong>"} {
			if !strings.Contains(raw, want) {
				t.Fatalf("draft lacks %q: %s", want, raw)
			}
		}
		if strings.Contains(raw, "onclick") {
			t.Fatalf("draft = %s", raw)
		}
	})

	t.Run("draft with a chosen signature", func(t *testing.T) {
		callMap(t, sidecar, "account.setSignature", map[string]any{"id": "allowed", "signature": map[string]any{
			"mode": "custom", "defaultId": "work", "signatures": []map[string]any{
				{"id": "work", "name": "Work", "html": "<p>Alice at work</p>"},
				{"id": "logo", "name": "Logo", "html": `<p>Alice</p><img src="data:image/png;base64,iVBORw0KGgo=">`},
			},
		}})
		session := connectTestMCP(t, s)
		listed := operationResult(t, callMCP(t, session, "list_signatures", map[string]any{"account_id": "allowed"}))["signatures"].([]any)
		if len(listed) != 2 || listed[0].(map[string]any)["default"] != true || listed[1].(map[string]any)["id"] != "own:logo" {
			t.Fatalf("signatures = %v", listed)
		}
		for subject, tc := range map[string]struct {
			args       map[string]any
			has, lacks string
		}{
			"MCP plain signed": {map[string]any{"body": "Hello", "signature": "default"}, "Alice at work", "text/html"},
			"MCP logo signed":  {map[string]any{"html": "<p>Hello</p>", "signature": "own:logo"}, "Content-ID: <meron-image-", "data:image"},
		} {
			tc.args["account_id"], tc.args["subject"] = "allowed", subject
			operationResult(t, callMCP(t, session, "create_draft", tc.args))
			uids := mcpAssertServerCopies(t, server, "alice@mail.test", "Drafts", subject, 1)
			client := dialIMAP(t, server.imapPort, "alice@mail.test", testPassword)
			client.selectFolder("Drafts")
			raw := strings.Join(client.do("UID FETCH %d (BODY.PEEK[])", uids[0]), "\n")
			client.close()
			if !strings.Contains(raw, tc.has) || strings.Contains(raw, tc.lacks) {
				t.Fatalf("%s = %s", subject, raw)
			}
		}
		if !callMCP(t, session, "create_draft", map[string]any{"account_id": "allowed", "subject": "MCP unknown signature", "body": "a", "signature": "app"}).IsError {
			t.Fatal("accepted a signature the account doesn't offer")
		}
		mcpAssertServerCopies(t, server, "alice@mail.test", "Drafts", "MCP unknown signature", 0)
	})

	t.Run("approved send and retry", func(t *testing.T) {
		session := connectTestMCP(t, s)
		args := map[string]any{"account_id": "allowed", "to": "bob@mail.test", "subject": "MCP approved send", "body": "Approved body", "request_id": "send-integration"}
		queued := operationResult(t, callMCP(t, session, "send_message", args))
		id := mcpRequireStatus(t, queued, "pending_approval")
		mcpAssertServerCopies(t, server, "bob@mail.test", "INBOX", "MCP approved send", 0)
		mcpRequireStatus(t, resolveMCP(t, app, id, true), "completed")
		pollInbox(t, sidecar, "excluded", func(m map[string]any) bool { return str(m, "subject") == "MCP approved send" })
		retry := operationResult(t, callMCP(t, session, "send_message", args))
		if mcpRequireStatus(t, retry, "completed") != id {
			t.Fatalf("retry created a new operation: %v", retry)
		}
		mcpRequireStatus(t, resolveMCP(t, app, id, true), "completed")
		mcpRequireStatus(t, operationResult(t, callMCP(t, session, "operation_status", map[string]any{"operation_id": id})), "completed")
		mcpAssertServerCopies(t, server, "bob@mail.test", "INBOX", "MCP approved send", 1)
		mcpAssertServerCopies(t, server, "alice@mail.test", "Sent", "MCP approved send", 1)
	})

	t.Run("trash moves only selected inbox messages", func(t *testing.T) {
		session := connectTestMCP(t, s)
		uid := appendMessage(t, "alice@mail.test", "INBOX", "MCP trash target")
		appendMessage(t, "alice@mail.test", "INBOX", "MCP trash neighbor")
		operationResult(t, callMCP(t, session, "organize_messages", map[string]any{
			"account_id": "allowed", "folder_id": "INBOX", "uids": []uint32{uid}, "action": "trash",
		}))
		mcpAssertServerCopies(t, server, "alice@mail.test", "INBOX", "MCP trash target", 0)
		mcpAssertServerCopies(t, server, "alice@mail.test", "Trash", "MCP trash target", 1)
		mcpAssertServerCopies(t, server, "alice@mail.test", "INBOX", "MCP trash neighbor", 1)
	})

	t.Run("create a folder and move into it", func(t *testing.T) {
		session := connectTestMCP(t, s)
		uid := appendMessage(t, "alice@mail.test", "INBOX", "MCP filed message")
		args := map[string]any{"account_id": "allowed", "name": "Reçus"}
		created := operationResult(t, callMCP(t, session, "create_folder", args))["folders"].([]any)
		folder := created[0].(map[string]any)
		if len(created) != 1 || folder["name"] != "Reçus" || str(folder, "delimiter") == "" {
			t.Fatalf("created = %v", created)
		}
		delimiter := str(folder, "delimiter")
		nested := operationResult(t, callMCP(t, session, "create_folder", map[string]any{"account_id": "allowed", "name": "Reçus" + delimiter + "2026"}))["folders"].([]any)
		if nested[0].(map[string]any)["name"] != "Reçus"+delimiter+"2026" {
			t.Fatalf("nested = %v", nested)
		}
		if !callMCP(t, session, "create_folder", args).IsError {
			t.Fatal("created the same folder twice")
		}
		operationResult(t, callMCP(t, session, "organize_messages", map[string]any{
			"account_id": "allowed", "folder_id": "INBOX", "uids": []uint32{uid}, "action": "move", "target_folder_id": folder["id"],
		}))
		mcpAssertServerCopies(t, server, "alice@mail.test", "INBOX", "MCP filed message", 0)
		mcpAssertServerCopies(t, server, "alice@mail.test", str(folder, "id"), "MCP filed message", 1)
	})

	t.Run("permanent deletion preserves unrelated deleted messages", func(t *testing.T) {
		session := connectTestMCP(t, s)
		uid := appendMessage(t, "alice@mail.test", "INBOX", "MCP delete target")
		other := appendMessage(t, "alice@mail.test", "INBOX", "MCP unrelated deleted flag")
		client := dialIMAP(t, server.imapPort, "alice@mail.test", testPassword)
		client.selectFolder("INBOX")
		client.do(`UID STORE %d +FLAGS (\Deleted)`, other)
		client.close()
		args := map[string]any{"account_id": "allowed", "folder_id": "INBOX", "uids": []uint32{uid}, "request_id": "delete-supported"}
		queued := operationResult(t, callMCP(t, session, "delete_permanently", args))
		id := mcpRequireStatus(t, queued, "pending_approval")
		mcpAssertServerCopies(t, server, "alice@mail.test", "INBOX", "MCP delete target", 1)
		mcpRequireStatus(t, resolveMCP(t, app, id, true), "completed")
		mcpAssertServerCopies(t, server, "alice@mail.test", "INBOX", "MCP delete target", 0)
		mcpAssertServerCopies(t, server, "alice@mail.test", "INBOX", "MCP unrelated deleted flag", 1)
		mcpRequireStatus(t, operationResult(t, callMCP(t, session, "delete_permanently", args)), "completed")
	})

	t.Run("empty trash uses the approved snapshot", func(t *testing.T) {
		session := connectTestMCP(t, s)
		appendMessage(t, "alice@mail.test", "Trash", "MCP trash snapshot")
		args := map[string]any{"account_id": "allowed", "folder_id": "Trash", "request_id": "empty-trash-supported"}
		queued := operationResult(t, callMCP(t, session, "empty_trash", args))
		id := mcpRequireStatus(t, queued, "pending_approval")
		mcpAssertServerCopies(t, server, "alice@mail.test", "Trash", "MCP trash snapshot", 1)
		appendMessage(t, "alice@mail.test", "Trash", "MCP trash new arrival")
		mcpRequireStatus(t, resolveMCP(t, app, id, true), "completed")
		mcpAssertServerCopies(t, server, "alice@mail.test", "Trash", "MCP trash snapshot", 0)
		mcpAssertServerCopies(t, server, "alice@mail.test", "Trash", "MCP trash new arrival", 1)
		mcpRequireStatus(t, operationResult(t, callMCP(t, session, "empty_trash", args)), "completed")
		mcpAssertServerCopies(t, server, "alice@mail.test", "Trash", "MCP trash new arrival", 1)
	})
}

// Keep the no-UIDPLUS refusal coverage with a Dovecot fixture whose advertised
// capabilities omit UIDPLUS. Production deletion must never fall back to a
// mailbox-wide EXPUNGE that could remove another client's flagged messages.
func TestIntegrationMCPWithoutUIDPLUS(t *testing.T) {
	server := startMailServerWithConfig(t, "imap_capability = IMAP4rev1 IDLE MOVE\n")
	sidecar, _ := startSidecar(t)
	connectAccount(t, sidecar, server, "allowed", "alice@mail.test")
	app := &App{sidecar: sidecar}
	s := testMCPService(t, app, true)
	s.config.Clients[0].Delete = true
	appendMessage := func(t *testing.T, user, folder, subject string) uint32 {
		t.Helper()
		imapAppend(t, server.imapPort, user, testPassword, folder, rawMessage([]string{
			"From: sender@mail.test", "To: " + user, "Subject: " + subject,
			fmt.Sprintf("Message-ID: <%s@mail.test>", strings.ReplaceAll(subject, " ", "-")),
			"Content-Type: text/plain; charset=utf-8",
		}, "Body for "+subject))
		return mcpAssertServerCopies(t, server, user, folder, subject, 1)[0]
	}
	t.Run("permanent deletion fails closed without UIDPLUS", func(t *testing.T) {
		session := connectTestMCP(t, s)
		uid := appendMessage(t, "alice@mail.test", "INBOX", "MCP delete target")
		other := appendMessage(t, "alice@mail.test", "INBOX", "MCP unrelated deleted flag")
		// Refusing deletion must also preserve messages flagged by another client.
		client := dialIMAP(t, server.imapPort, "alice@mail.test", testPassword)
		client.selectFolder("INBOX")
		client.do(`UID STORE %d +FLAGS (\Deleted)`, other)
		client.close()
		args := map[string]any{"account_id": "allowed", "folder_id": "INBOX", "uids": []uint32{uid}, "request_id": "delete-unsupported"}
		for range 2 {
			mcpRequireUIDPLUSRefusal(t, callMCP(t, session, "delete_permanently", args))
		}
		mcpAssertServerCopies(t, server, "alice@mail.test", "INBOX", "MCP delete target", 1)
		mcpAssertServerCopies(t, server, "alice@mail.test", "Trash", "MCP delete target", 0)
		mcpAssertServerCopies(t, server, "alice@mail.test", "INBOX", "MCP unrelated deleted flag", 1)
		if flags := imapFlags(t, server.imapPort, "alice@mail.test", testPassword, "INBOX", uid); strings.Contains(flags, `\Deleted`) {
			t.Fatalf("refused deletion changed flags: %s", flags)
		}
	})

	t.Run("empty trash fails closed without UIDPLUS", func(t *testing.T) {
		session := connectTestMCP(t, s)
		appendMessage(t, "alice@mail.test", "Trash", "MCP trash snapshot")
		args := map[string]any{"account_id": "allowed", "folder_id": "Trash", "request_id": "empty-trash"}
		mcpRequireUIDPLUSRefusal(t, callMCP(t, session, "empty_trash", args))
		mcpAssertServerCopies(t, server, "alice@mail.test", "Trash", "MCP trash snapshot", 1)
		appendMessage(t, "alice@mail.test", "Trash", "MCP trash new arrival")
		mcpRequireUIDPLUSRefusal(t, callMCP(t, session, "empty_trash", args))
		mcpAssertServerCopies(t, server, "alice@mail.test", "Trash", "MCP trash snapshot", 1)
		mcpAssertServerCopies(t, server, "alice@mail.test", "Trash", "MCP trash new arrival", 1)
		pending, err := app.mcpSettings("mcp.pending", nil)
		if err != nil || len(pending.([]any)) != 0 {
			t.Fatalf("unsupported deletion queued approval: %v (%v)", pending, err)
		}
	})
}

func mcpRequireUIDPLUSRefusal(t *testing.T, result *mcp.CallToolResult) {
	t.Helper()
	if result.IsError {
		for _, content := range result.Content {
			if text, ok := content.(*mcp.TextContent); ok && strings.Contains(text.Text, "requires IMAP UIDPLUS") {
				return
			}
		}
	}
	t.Fatalf("want UIDPLUS refusal, got %+v", result)
}

func mcpRequireStatus(t *testing.T, result map[string]any, status string) string {
	t.Helper()
	id := str(result, "operation_id")
	if result["status"] != status || id == "" {
		t.Fatalf("want operation status %s: %v", status, result)
	}
	return id
}

func mcpAssertServerCopies(t *testing.T, server *mailServer, user, folder, subject string, want int) []uint32 {
	t.Helper()
	uids := imapSearchSubject(t, server.imapPort, user, testPassword, folder, subject)
	if len(uids) != want {
		t.Fatalf("%s %s subject %q: server UIDs %v, want %d copies", user, folder, subject, uids, want)
	}
	return uids
}

func mcpWaitForBody(t *testing.T, session *mcp.ClientSession, threadID, body string) {
	t.Helper()
	deadline := time.Now().Add(30 * time.Second)
	for {
		result := operationResult(t, callMCP(t, session, "read_thread", map[string]any{"thread_id": threadID}))
		messages, _ := result["messages"].([]any)
		for _, message := range messages {
			if strings.Contains(str(message.(map[string]any), "body"), body) {
				return
			}
		}
		if time.Now().After(deadline) {
			t.Fatalf("body %q never loaded: %v", body, result)
		}
		time.Sleep(200 * time.Millisecond)
	}
}
