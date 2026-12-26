package meron

import (
	"context"
	"encoding/json"
	"reflect"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

func operationResult(t *testing.T, result *mcp.CallToolResult) map[string]any {
	t.Helper()
	if result.IsError {
		t.Fatalf("tool failed: %#v", result)
	}
	data, err := json.Marshal(result.StructuredContent)
	if err != nil {
		t.Fatal(err)
	}
	var out map[string]any
	if err := json.Unmarshal(data, &out); err != nil || out == nil {
		t.Fatalf("no structured result: %s (%v)", data, err)
	}
	return out
}
func sendArgs() map[string]any {
	return map[string]any{"account_id": "allowed", "to": "reader@example.com", "cc": "copy@example.com", "bcc": "private@example.com", "subject": "Review", "body": "Exact body to review", "request_id": "send-1"}
}
func resolveMCP(t *testing.T, app *App, id string, approve bool) map[string]any {
	t.Helper()
	out, err := app.mcpSettings("mcp.resolve", map[string]any{"id": id, "approve": approve})
	if err != nil {
		t.Fatal(err)
	}
	return out.(map[string]any)
}

func TestMCPSendNeedsMeronApprovalAndExecutesOnce(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"ok": true}})
	s := testMCPService(t, app, false)
	s.config.Clients[0].Send = true
	session := connectTestMCP(t, s)
	queued := operationResult(t, callMCP(t, session, "send_message", sendArgs()))
	id := queued["operation_id"].(string)
	if queued["status"] != "pending_approval" || len(writer.calls) != 0 {
		t.Fatalf("sent before approval: %v %v", queued, writer.calls)
	}
	pending, err := app.mcpSettings("mcp.pending", nil)
	if err != nil {
		t.Fatal(err)
	}
	preview := pending.([]any)[0].(map[string]any)["preview"].(map[string]any)
	if preview["body"] != "Exact body to review" || preview["bcc"] != "private@example.com" {
		t.Fatal(preview)
	}
	// The external client cannot submit approval or smuggle an approval argument.
	forged := sendArgs()
	forged["confirmed"] = true
	if !callMCP(t, session, "send_message", forged).IsError {
		t.Fatal("accepted agent confirmation")
	}
	if result, err := connectTestMCP(t, s).CallTool(context.Background(), &mcp.CallToolParams{Name: "mcp.resolve", Arguments: map[string]any{"id": id, "approve": true}}); err == nil && !result.IsError {
		t.Fatal("approval exposed over MCP")
	}
	if result := resolveMCP(t, app, id, true); result["status"] != "completed" {
		t.Fatal(result)
	}
	if len(writer.calls) != 1 || writer.calls[0].Method != "mail.send" || writer.calls[0].Params["body"] != "Exact body to review" || writer.calls[0].Params["bcc"] != "private@example.com" {
		t.Fatal(writer.calls)
	}
	resolveMCP(t, app, id, true)
	retry := operationResult(t, callMCP(t, session, "send_message", sendArgs()))
	if retry["operation_id"] != id || retry["status"] != "completed" || len(writer.calls) != 1 {
		t.Fatal("retry sent again")
	}
	changed := sendArgs()
	changed["body"] = "Changed after approval"
	if !callMCP(t, session, "send_message", changed).IsError {
		t.Fatal("request ID reused with changed body")
	}
	status := operationResult(t, callMCP(t, session, "operation_status", map[string]any{"operation_id": id}))
	if status["status"] != "completed" {
		t.Fatal(status)
	}
}

func TestMCPSendShowsAndUsesChosenSender(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sendAsAccounts(), sendAsAccounts(), sidecarResponsePlan{Result: map[string]any{"ok": true}})
	s := testMCPService(t, app, false)
	s.config.Clients[0].Send = true
	session := connectTestMCP(t, s)
	args := sendArgs()
	args["from"] = "someone@example.com"
	if !callMCP(t, session, "send_message", args).IsError {
		t.Fatal("accepted an address that isn't the account's")
	}
	args["from"] = "studio@example.com"
	queued := operationResult(t, callMCP(t, session, "send_message", args))
	pending, err := app.mcpSettings("mcp.pending", nil)
	if err != nil {
		t.Fatal(err)
	}
	if preview := pending.([]any)[0].(map[string]any)["preview"].(map[string]any); preview["from"] != "Studio@example.com" {
		t.Fatal(preview)
	}
	resolveMCP(t, app, queued["operation_id"].(string), true)
	if sent := writer.calls[len(writer.calls)-1]; sent.Method != "mail.send" || sent.Params["from"] != "Studio@example.com" {
		t.Fatal(sent)
	}
}

func TestMCPCreateFolder(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"folders": []any{map[string]any{"id": "Work/Invoices"}}}})
	s := testMCPService(t, app, false)
	args := map[string]any{"account_id": "allowed", "name": " Work/Invoices "}
	if result, err := connectTestMCP(t, s).CallTool(context.Background(), &mcp.CallToolParams{Name: "create_folder", Arguments: args}); err == nil && !result.IsError {
		t.Fatal("created without the organizing permission")
	}
	s.config.Clients[0].Organize = true
	s.config.Clients[0].Accounts = append(s.config.Clients[0].Accounts, localAccountID)
	session := connectTestMCP(t, s)
	for _, bad := range []map[string]any{
		{"account_id": localAccountID, "name": "Work"},
		{"account_id": "allowed", "name": " "},
		{"account_id": "allowed", "name": "Work\r\nA1 DELETE INBOX"},
		{"account_id": "excluded", "name": "Work"},
	} {
		if !callMCP(t, session, "create_folder", bad).IsError {
			t.Fatalf("accepted %v", bad)
		}
	}
	if len(writer.calls) != 0 {
		t.Fatal(writer.calls)
	}
	created := operationResult(t, callMCP(t, session, "create_folder", args))
	if folders, _ := created["folders"].([]any); len(folders) != 1 {
		t.Fatal(created)
	}
	if call := writer.calls[0]; call.Method != "mail.folderCreate" || call.Params["account_id"] != "allowed" || call.Params["name"] != "Work/Invoices" {
		t.Fatal(call)
	}
}

func TestMCPSendIsApprovedWithItsSignature(t *testing.T) {
	composed := sidecarResponsePlan{Result: map[string]any{"html": "", "text": "Exact body to review\n\nAda", "attachments": []any{}}}
	app, writer := newMailHandlerTestApp(t, composed, sidecarResponsePlan{Result: map[string]any{"ok": true}})
	s := testMCPService(t, app, false)
	s.config.Clients[0].Send = true
	session := connectTestMCP(t, s)
	args := sendArgs()
	args["signature"] = "own:work"
	queued := operationResult(t, callMCP(t, session, "send_message", args))
	if call := writer.calls[0]; call.Method != "mcp.compose" || call.Params["account"] != "allowed" || call.Params["signature"] != "own:work" {
		t.Fatal(call)
	}
	pending, err := app.mcpSettings("mcp.pending", nil)
	if err != nil {
		t.Fatal(err)
	}
	if preview := pending.([]any)[0].(map[string]any)["preview"].(map[string]any); preview["body"] != "Exact body to review\n\nAda" {
		t.Fatal(preview)
	}
	operationResult(t, callMCP(t, session, "send_message", args))
	resolveMCP(t, app, queued["operation_id"].(string), true)
	if len(writer.calls) != 2 || writer.calls[1].Method != "mail.send" || writer.calls[1].Params["body"] != "Exact body to review\n\nAda" {
		t.Fatal(writer.calls)
	}
}

func TestMCPPendingOperationsFailClosed(t *testing.T) {
	for _, action := range []string{"deny", "expire", "revoke", "disable", "remove_account", "permission_removed"} {
		t.Run(action, func(t *testing.T) {
			app, writer := newMailHandlerTestApp(t)
			s := testMCPService(t, app, false)
			s.config.Clients[0].Send = true
			session := connectTestMCP(t, s)
			queued := operationResult(t, callMCP(t, session, "send_message", sendArgs()))
			id := queued["operation_id"].(string)
			switch action {
			case "deny":
				resolveMCP(t, app, id, false)
			case "expire":
				s.mu.Lock()
				s.operations[id].ExpiresAt = time.Now().Add(-time.Second)
				s.mu.Unlock()
			case "revoke":
				if _, err := app.mcpSettings("mcp.clientRevoke", map[string]any{"id": "client"}); err != nil {
					t.Fatal(err)
				}
			case "disable":
				if _, err := app.mcpSettings("mcp.enable", map[string]any{"enabled": false}); err != nil {
					t.Fatal(err)
				}
			case "remove_account":
				if err := s.removeAccount("allowed"); err != nil {
					t.Fatal(err)
				}
			case "permission_removed":
				s.mu.Lock()
				s.config.Clients[0].Send = false
				s.mu.Unlock()
			}
			result := resolveMCP(t, app, id, true)
			if result["status"] == "completed" || result["status"] == "pending_approval" || len(writer.calls) != 0 {
				t.Fatalf("did not fail closed: %v", result)
			}
		})
	}
}

func TestMCPWithoutConfirmationStillNeedsPermissionAndDoesNotRetryFailures(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Error: "SMTP response lost"})
	s := testMCPService(t, app, false)
	s.config.Clients[0].Send = true
	s.config.Clients[0].SendWithoutConfirmation = true
	session := connectTestMCP(t, s)
	result := operationResult(t, callMCP(t, session, "send_message", sendArgs()))
	if result["status"] != "failed" || len(writer.calls) != 1 {
		t.Fatal(result)
	}
	operationResult(t, callMCP(t, session, "send_message", sendArgs()))
	if len(writer.calls) != 1 {
		t.Fatal("failed send retried")
	}
	s.mu.Lock()
	s.config.Clients[0].Send = false
	s.mu.Unlock()
	args := sendArgs()
	args["request_id"] = "another"
	result2, err := session.CallTool(context.Background(), &mcp.CallToolParams{Name: "send_message", Arguments: args})
	if err == nil && !result2.IsError {
		t.Fatal("no-confirmation policy granted send permission")
	}
}

func TestMCPDeleteApprovalUsesFrozenServerSnapshot(t *testing.T) {
	snapshot := map[string]any{"account": "allowed", "folder": "Trash", "uidvalidity": float64(42), "uids": []any{float64(7)}, "messages": []any{map[string]any{"uid": float64(7), "subject": "Old message", "from": "sender@example.com"}}}
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: snapshot}, sidecarResponsePlan{Result: map[string]any{"ok": true, "deleted": 1}})
	s := testMCPService(t, app, false)
	s.config.Clients[0].Delete = true
	session := connectTestMCP(t, s)
	result := operationResult(t, callMCP(t, session, "empty_trash", map[string]any{"account_id": "allowed", "folder_id": "Trash", "request_id": "empty-1"}))
	if len(writer.calls) != 1 || writer.calls[0].Method != "mcp.prepareDelete" || writer.calls[0].Params["empty_trash"] != true {
		t.Fatal(writer.calls)
	}
	// A copy sent to the frontend cannot change the captured execution payload.
	pending, _ := app.mcpSettings("mcp.pending", nil)
	selection := pending.([]any)[0].(map[string]any)["preview"].(map[string]any)["selection"].(map[string]any)
	selection["uids"] = []any{float64(99)}
	id := result["operation_id"].(string)
	if resolveMCP(t, app, id, true)["status"] != "completed" {
		t.Fatal("delete failed")
	}
	if len(writer.calls) != 2 || writer.calls[1].Method != "mcp.delete" || !reflect.DeepEqual(writer.calls[1].Params, snapshot) {
		t.Fatalf("selection expanded or changed: %v", writer.calls)
	}
}

func TestMCPOrganizeUsesOnlyConstrainedCorePath(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"ok": true}})
	s := testMCPService(t, app, false)
	s.config.Clients[0].Organize = true
	session := connectTestMCP(t, s)
	result := callMCP(t, session, "organize_messages", map[string]any{"account_id": "allowed", "folder_id": "Drafts", "uids": []uint32{7}, "action": "trash"})
	if result.IsError || len(writer.calls) != 1 || writer.calls[0].Method != "mcp.organize" || writer.calls[0].Params["action"] != "trash" {
		t.Fatal(writer.calls)
	}
	for _, args := range []map[string]any{
		{"account_id": "excluded", "folder_id": "INBOX", "uids": []uint32{7}, "action": "trash"},
		{"account_id": "allowed", "folder_id": "INBOX", "uids": []uint32{}, "action": "trash"},
		{"account_id": "allowed", "folder_id": "INBOX", "uids": []uint32{7}, "action": "delete_permanently"},
	} {
		if !callMCP(t, session, "organize_messages", args).IsError {
			t.Fatal("unsafe organization accepted")
		}
	}
}

func TestMCPTagMessagesNeedsOrganizeAndAGrant(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"ok": true}})
	s := testMCPService(t, app, false)
	s.config.Clients[0].Organize = true
	session := connectTestMCP(t, s)
	args := map[string]any{"account_id": "allowed", "folder_id": "INBOX", "uids": []uint32{7}, "add": []string{"todo"}}
	result := callMCP(t, session, "tag_messages", args)
	if result.IsError || len(writer.calls) != 1 || writer.calls[0].Method != "messages.setTags" {
		t.Fatal(writer.calls)
	}
	for _, bad := range []map[string]any{
		{"account_id": "excluded", "folder_id": "INBOX", "uids": []uint32{7}, "add": []string{"todo"}},
		{"account_id": "allowed", "folder_id": "INBOX", "uids": []uint32{7}},
	} {
		if !callMCP(t, session, "tag_messages", bad).IsError {
			t.Fatal("unsafe tag change accepted")
		}
	}
}

func TestMCPOperationStatusIsClientScoped(t *testing.T) {
	app, _ := newMailHandlerTestApp(t)
	s := testMCPService(t, app, false)
	s.config.Clients[0].Send = true
	session := connectTestMCP(t, s)
	result := operationResult(t, callMCP(t, session, "send_message", sendArgs()))
	id := result["operation_id"].(string)
	s.mu.Lock()
	s.operations[id].client.ID = "another-client"
	s.mu.Unlock()
	if !callMCP(t, session, "operation_status", map[string]any{"operation_id": id}).IsError {
		t.Fatal("other client's operation disclosed")
	}
}

// heldSidecarWriter takes each request and leaves it unanswered until the test
// answers it, like a core waiting on a slow SMTP server.
type heldSidecarWriter struct{ ids chan uint64 }

func (w heldSidecarWriter) Write(data []byte) (int, error) {
	var req struct {
		ID uint64 `json:"id"`
	}
	if err := json.Unmarshal(data, &req); err != nil {
		return 0, err
	}
	w.ids <- req.ID
	return len(data), nil
}

func (heldSidecarWriter) Close() error { return nil }

func TestMCPSlowSendAnswersRunningWithoutHoldingTheService(t *testing.T) {
	sidecar := &Sidecar{started: true, pending: map[uint64]chan sidecarResponse{}}
	ids := make(chan uint64, 1)
	sidecar.stdin = heldSidecarWriter{ids}
	app := &App{sidecar: sidecar}
	s := testMCPService(t, app, false)
	s.config.Clients[0].Send = true
	s.config.Clients[0].SendWithoutConfirmation = true
	previousWait := mcpOperationWait
	mcpOperationWait = 50 * time.Millisecond
	t.Cleanup(func() { mcpOperationWait = previousWait })
	session := connectTestMCP(t, s)

	queued := operationResult(t, callMCP(t, session, "send_message", sendArgs()))
	id := queued["operation_id"].(string)
	if queued["status"] != "running" {
		t.Fatalf("slow send answered %v, want running", queued)
	}
	// The service stays usable while the send is out: status, settings, and a
	// retry, which finds the running send rather than sending again.
	if status := operationResult(t, callMCP(t, session, "operation_status", map[string]any{"operation_id": id})); status["status"] != "running" {
		t.Fatal(status)
	}
	if _, err := app.mcpSettings("mcp.status", nil); err != nil {
		t.Fatal(err)
	}
	if retry := operationResult(t, callMCP(t, session, "send_message", sendArgs())); retry["operation_id"] != id || retry["status"] != "running" {
		t.Fatal(retry)
	}

	request := <-ids
	sidecar.mu.Lock()
	ch := sidecar.pending[request]
	delete(sidecar.pending, request)
	sidecar.mu.Unlock()
	ch <- sidecarResponse{Result: map[string]any{"ok": true}}
	deadline := time.Now().Add(5 * time.Second)
	for {
		status := operationResult(t, callMCP(t, session, "operation_status", map[string]any{"operation_id": id}))
		if status["status"] == "completed" {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("send never completed: %v", status)
		}
		time.Sleep(10 * time.Millisecond)
	}
	select {
	case extra := <-ids:
		t.Fatalf("sent twice (request %d)", extra)
	default:
	}
}
