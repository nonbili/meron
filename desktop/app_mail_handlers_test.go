package meron

import (
	"context"
	"encoding/json"
	"io"
	"os"
	"reflect"
	"strings"
	"testing"
	"unicode/utf8"
)

type sidecarCallRecord struct {
	Method string
	Params map[string]any
}

type sidecarResponsePlan struct {
	Result any
	Error  any
}

type recordingSidecarWriter struct {
	t         *testing.T
	sidecar   *Sidecar
	calls     []sidecarCallRecord
	responses []sidecarResponsePlan
}

func newMailHandlerTestApp(t *testing.T, responses ...sidecarResponsePlan) (*App, *recordingSidecarWriter) {
	t.Helper()
	sidecar := &Sidecar{
		started: true,
		pending: map[uint64]chan sidecarResponse{},
	}
	writer := &recordingSidecarWriter{t: t, sidecar: sidecar, responses: responses}
	sidecar.stdin = writer
	return &App{sidecar: sidecar}, writer
}

func (w *recordingSidecarWriter) Write(data []byte) (int, error) {
	var req struct {
		ID     uint64         `json:"id"`
		Method string         `json:"method"`
		Params map[string]any `json:"params"`
	}
	if err := json.Unmarshal(data, &req); err != nil {
		w.t.Fatalf("sidecar request JSON: %v", err)
	}
	w.calls = append(w.calls, sidecarCallRecord{Method: req.Method, Params: req.Params})
	if len(w.responses) == 0 {
		w.t.Fatalf("unexpected sidecar call %s with params %#v", req.Method, req.Params)
	}
	response := w.responses[0]
	w.responses = w.responses[1:]
	ch := w.sidecar.pending[req.ID]
	if ch == nil {
		w.t.Fatalf("missing pending response channel for request %d", req.ID)
	}
	ch <- sidecarResponse{Result: response.Result, Error: response.Error}
	return len(data), nil
}

func (w *recordingSidecarWriter) Close() error {
	return nil
}

var _ io.WriteCloser = (*recordingSidecarWriter)(nil)

// oauthMailboxPlan answers `oauth.mailbox` for a provider as the core does.
func oauthMailboxPlan(provider string) sidecarResponsePlan {
	if provider == "outlook" {
		return sidecarResponsePlan{Result: map[string]any{"auth_type": "outlook_oauth", "host": "outlook.office365.com", "port": 993, "smtp_host": "smtp-mail.outlook.com", "smtp_port": 587, "smtp_tls": false, "smtp_starttls": true}}
	}
	return sidecarResponsePlan{Result: map[string]any{"auth_type": "gmail_oauth", "host": "imap.gmail.com", "port": 993, "smtp_host": "smtp.gmail.com", "smtp_port": 465, "smtp_tls": true, "smtp_starttls": false}}
}

func assertCall(t *testing.T, got sidecarCallRecord, method string, params map[string]any) {
	t.Helper()
	if got.Method != method {
		t.Fatalf("method = %q, want %q", got.Method, method)
	}
	if !reflect.DeepEqual(got.Params, params) {
		t.Fatalf("%s params = %#v, want %#v", method, got.Params, params)
	}
}

func uint32sFromRPCParam(t *testing.T, value any) []uint32 {
	t.Helper()
	switch v := value.(type) {
	case []uint32:
		return v
	case []any:
		out := make([]uint32, 0, len(v))
		for _, item := range v {
			n, ok := item.(float64)
			if !ok {
				t.Fatalf("uid item = %#v (%T), want JSON number", item, item)
			}
			out = append(out, uint32(n))
		}
		return out
	default:
		t.Fatalf("uids = %#v (%T), want []uint32 or JSON array", value, value)
		return nil
	}
}

// The sidecar splits branch-compound keys, filters the thread to the subject
// branch itself, and shapes final bridge-ready message JSON; the bridge passes
// the key (and the exact thread id, for the messages' id fields) through and
// returns the response untouched.
func TestThreadReadPassesBranchKeyThrough(t *testing.T) {
	threadID := formatImapThreadID("acc", "INBOX", "k1#Todo")
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{
		"messages": []any{
			map[string]any{
				"id":        threadID + "#11",
				"thread_id": threadID,
				"subject":   "Re: Todo",
				"from_name": "Ann",
				"unread":    true,
			},
		},
	}})

	out, err := app.threadRead(map[string]any{"thread_id": threadID, "limit": float64(20), "before_cursor": "c1", "for_print": true})
	if err != nil {
		t.Fatal(err)
	}
	if len(writer.calls) != 1 {
		t.Fatalf("sidecar calls = %d, want 1", len(writer.calls))
	}
	assertCall(t, writer.calls[0], "messages.thread", map[string]any{
		"account":       "acc",
		"folder":        "INBOX",
		"thread_key":    "k1#Todo",
		"thread_id":     threadID,
		"limit":         float64(20),
		"before_cursor": "c1",
		"for_print":     true,
	})

	messages, _ := out.(map[string]any)["messages"].([]any)
	if len(messages) != 1 {
		t.Fatalf("messages = %#v, want the sidecar's rows unmodified", messages)
	}
	first, _ := messages[0].(map[string]any)
	if first["id"] != threadID+"#11" || first["from_name"] != "Ann" || first["unread"] != true {
		t.Fatalf("passed-through message = %#v", first)
	}
}

func TestFolderListPreservesServerSpecialUse(t *testing.T) {
	app, _ := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{
		"folders": []any{
			map[string]any{"name": "Spam", "role": "junk", "special_use": nil},
			map[string]any{"name": "[Gmail]/Spam", "role": "junk", "special_use": "junk"},
		},
	}})
	out, err := app.folderList(map[string]any{"account_id": "acc"})
	if err != nil {
		t.Fatal(err)
	}
	data, err := json.Marshal(out)
	if err != nil {
		t.Fatal(err)
	}
	var response struct {
		Folders []map[string]any `json:"folders"`
	}
	if err := json.Unmarshal(data, &response); err != nil {
		t.Fatal(err)
	}
	if len(response.Folders) != 2 {
		t.Fatalf("folders = %#v, want two folders", response.Folders)
	}
	if _, ok := response.Folders[0]["special_use"]; ok {
		t.Fatalf("folder without special use = %#v, want field omitted", response.Folders[0])
	}
	if got := response.Folders[1]["special_use"]; got != "junk" {
		t.Fatalf("special_use = %v, want junk", got)
	}
}

func TestFolderRenamePassesTheNewNameAndRefusesBadTargets(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{
		"ok":      true,
		"folder":  "Work",
		"renamed": []any{[]any{"Work", "Jobs"}, []any{"Work/Reports", "Jobs/Reports"}},
		"folders": []any{map[string]any{"name": "Jobs", "delimiter": "/"}},
	}})

	out, err := app.folderRename(map[string]any{"account_id": "acc", "folder_id": "Work", "name": "Jobs"})
	if err != nil {
		t.Fatal(err)
	}
	if len(writer.calls) != 1 {
		t.Fatalf("sidecar calls = %d, want 1", len(writer.calls))
	}
	assertCall(t, writer.calls[0], "folders.rename", map[string]any{"account": "acc", "folder": "Work", "name": "Jobs"})

	result, _ := out.(map[string]any)
	if renamed, _ := result["renamed"].([]any); len(renamed) != 2 {
		t.Fatalf("renamed = %#v, want the sidecar's subtree", result["renamed"])
	}
	folders, _ := result["folders"].([]Folder)
	if len(folders) != 1 || folders[0].ID != "Jobs" {
		t.Fatalf("folders = %#v, want the reshaped Jobs row", result["folders"])
	}

	app, writer = newMailHandlerTestApp(t)
	if _, err := app.folderRename(map[string]any{"account_id": "acc", "folder_id": "Work", "name": " "}); err == nil {
		t.Fatal("folderRename without a name succeeded, want an error")
	}
	if _, err := app.folderRename(map[string]any{"account_id": "unified", "folder_id": "Work", "name": "Jobs"}); err == nil {
		t.Fatal("folderRename on the unified view succeeded, want an error")
	}
	if len(writer.calls) != 0 {
		t.Fatalf("sidecar calls = %d, want the bad payloads refused locally", len(writer.calls))
	}
}

func TestFolderDeleteReshapesFoldersAndRefusesBadTargets(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{
		"ok":      true,
		"folder":  "Work",
		"deleted": float64(3),
		"removed": []any{"Work/Reports", "Work"},
		"folders": []any{map[string]any{"name": "INBOX", "delimiter": "/"}},
	}})

	out, err := app.folderDelete(map[string]any{"account_id": "acc", "folder_id": "Work"})
	if err != nil {
		t.Fatal(err)
	}
	if len(writer.calls) != 1 {
		t.Fatalf("sidecar calls = %d, want 1", len(writer.calls))
	}
	assertCall(t, writer.calls[0], "folders.delete", map[string]any{"account": "acc", "folder": "Work"})

	result, _ := out.(map[string]any)
	if result["deleted"] != float64(3) {
		t.Fatalf("deleted = %#v, want the sidecar's count", result["deleted"])
	}
	if removed, _ := result["removed"].([]any); len(removed) != 2 {
		t.Fatalf("removed = %#v, want the sidecar's subtree", result["removed"])
	}
	// The remaining folders come back in bridge shape, with ids and roles filled in.
	folders, _ := result["folders"].([]Folder)
	if len(folders) != 1 || folders[0].ID != "INBOX" || folders[0].Role != "inbox" {
		t.Fatalf("folders = %#v, want the reshaped INBOX row", result["folders"])
	}

	app, _ = newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{
		"ok":      false,
		"warning": "one child was deleted before DELETE failed",
		"removed": []any{"Work/Reports"},
		"folders": []any{map[string]any{"name": "Work", "delimiter": "/"}},
	}})
	out, err = app.folderDelete(map[string]any{"account_id": "acc", "folder_id": "Work"})
	if err != nil {
		t.Fatal(err)
	}
	result, _ = out.(map[string]any)
	if result["ok"] != false || result["warning"] != "one child was deleted before DELETE failed" {
		t.Fatalf("partial delete result = %#v", result)
	}

	app, writer = newMailHandlerTestApp(t)
	if _, err := app.folderDelete(map[string]any{"account_id": "acc"}); err == nil {
		t.Fatal("folderDelete without folder_id succeeded, want an error")
	}
	if _, err := app.folderDelete(map[string]any{"account_id": "unified", "folder_id": "Work"}); err == nil {
		t.Fatal("folderDelete on the unified view succeeded, want an error")
	}
	if len(writer.calls) != 0 {
		t.Fatalf("sidecar calls = %d, want the bad payloads refused locally", len(writer.calls))
	}
}

func TestMailMovePassesBranchKeyThrough(t *testing.T) {
	threadID := formatImapThreadID("acc", "INBOX", "k1#Todo")
	app, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"ok": true, "moved": float64(2)}},
	)

	out, err := app.mailMove(map[string]any{"thread_id": threadID, "target_folder_id": "Archive"})
	if err != nil {
		t.Fatal(err)
	}
	if got := out.(map[string]any)["moved"]; got != float64(2) {
		t.Fatalf("moved = %v, want 2", got)
	}
	if len(writer.calls) != 1 {
		t.Fatalf("sidecar calls = %#v, want one move", writer.calls)
	}
	assertCall(t, writer.calls[0], "messages.move", map[string]any{
		"account":       "acc",
		"folder":        "INBOX",
		"target_folder": "Archive",
		"thread_key":    "k1#Todo",
	})
}

func TestMailDeleteWithExplicitMessageIDsUsesUIDsAndMovedLocation(t *testing.T) {
	threadID := formatImapThreadID("acc", "INBOX", "k1#Todo")
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{
		"ok":      true,
		"deleted": float64(2),
		"trash":   "Trash",
	}})

	out, err := app.mailDelete(map[string]any{
		"thread_id":   threadID,
		"message_ids": []any{threadID + "#11", "12"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(writer.calls) != 1 {
		t.Fatalf("sidecar calls = %#v, want one delete", writer.calls)
	}
	if writer.calls[0].Method != "messages.delete" {
		t.Fatalf("method = %q, want messages.delete", writer.calls[0].Method)
	}
	if writer.calls[0].Params["account"] != "acc" || writer.calls[0].Params["folder"] != "INBOX" {
		t.Fatalf("delete params = %#v", writer.calls[0].Params)
	}
	if got, want := uint32sFromRPCParam(t, writer.calls[0].Params["uids"]), []uint32{11, 12}; !reflect.DeepEqual(got, want) {
		t.Fatalf("delete uids = %#v, want %#v", got, want)
	}

	obj := out.(map[string]any)
	if obj["thread_id"] != formatImapThreadID("acc", "Trash", "k1#Todo") {
		t.Fatalf("thread_id = %v, want trash thread location", obj["thread_id"])
	}
}

func TestMarkReadPassesBranchKeyThrough(t *testing.T) {
	threadID := formatImapThreadID("acc", "INBOX", "k1#Todo")
	app, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"ok": true}},
	)

	if _, err := app.markRead(map[string]any{"thread_id": threadID}); err != nil {
		t.Fatal(err)
	}
	if len(writer.calls) != 1 {
		t.Fatalf("sidecar calls = %#v, want one markRead", writer.calls)
	}
	assertCall(t, writer.calls[0], "messages.markRead", map[string]any{
		"account":    "acc",
		"folder":     "INBOX",
		"thread_key": "k1#Todo",
		"seen":       true,
	})
}

func TestMarkReadUsesExplicitMessageFolder(t *testing.T) {
	threadID := formatImapThreadID("acc", "INBOX", "topic")
	messageID := "acc#Sent#7"
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"ok": true}})

	if _, err := app.markRead(map[string]any{
		"thread_id": threadID, "folder": "Sent", "message_ids": []any{messageID},
	}); err != nil {
		t.Fatal(err)
	}
	assertCall(t, writer.calls[0], "messages.markRead", map[string]any{
		"account": "acc", "folder": "Sent", "uids": []any{float64(7)}, "seen": true,
	})
}

func TestMarkStarredPassesBranchKeyThrough(t *testing.T) {
	threadID := formatImapThreadID("acc", "INBOX", "k1#Todo")
	app, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"ok": true}},
	)

	if _, err := app.markStarred(map[string]any{"thread_id": threadID}); err != nil {
		t.Fatal(err)
	}
	if len(writer.calls) != 1 {
		t.Fatalf("sidecar calls = %#v, want one markStarred", writer.calls)
	}
	assertCall(t, writer.calls[0], "messages.markStarred", map[string]any{
		"account":    "acc",
		"folder":     "INBOX",
		"thread_key": "k1#Todo",
		"starred":    true,
	})
}

func TestMarkStarredUsesExplicitMessageFolder(t *testing.T) {
	threadID := formatImapThreadID("acc", "INBOX", "topic")
	messageID := "acc#Sent#7"
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"ok": true}})

	if _, err := app.markStarred(map[string]any{
		"thread_id": threadID, "folder": "Sent", "message_ids": []any{messageID},
	}); err != nil {
		t.Fatal(err)
	}
	assertCall(t, writer.calls[0], "messages.markStarred", map[string]any{
		"account": "acc", "folder": "Sent", "uids": []any{float64(7)}, "starred": true,
	})
}

func TestMailSendMapsPayloadToSidecarSend(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"ok": true}})

	out, err := app.mailSend(map[string]any{
		"account_id":  "acc",
		"to":          "bob@example.com",
		"cc":          "copy@example.com",
		"bcc":         "blind@example.com",
		"subject":     "Hello",
		"body":        "plain",
		"html":        "<p>plain</p>",
		"in_reply_to": "<parent@example.com>",
		"references":  "<root@example.com>",
		"reply_to":    "reply@example.com",
		"from":        "Alice <alice@example.com>",
		"message_id":  "<message@example.com>",
		"attachments": []any{
			map[string]any{"filename": "note.txt", "mime": "text/plain", "data": "bm90ZQ=="},
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	if !out.(map[string]any)["ok"].(bool) {
		t.Fatalf("send result = %#v", out)
	}
	if len(writer.calls) != 1 {
		t.Fatalf("sidecar calls = %#v, want send", writer.calls)
	}
	params := writer.calls[0].Params
	if writer.calls[0].Method != "send" {
		t.Fatalf("method = %q, want send", writer.calls[0].Method)
	}
	if params["account"] != "acc" || params["to"] != "bob@example.com" || params["message_id"] != "<message@example.com>" {
		t.Fatalf("send params = %#v", params)
	}
	attachments, ok := params["attachments"].([]any)
	if !ok || len(attachments) != 1 {
		t.Fatalf("attachments = %#v, want one attachment", params["attachments"])
	}
}

func TestEmlFilenameSanitizesSubject(t *testing.T) {
	cases := map[string]string{
		"Quarterly report":     "Quarterly report.eml",
		"re: ../../etc/passwd": "re ....etcpasswd.eml",
		"a\tb\x00c":            "abc.eml",
		"":                     "message.eml",
		"   ...  ":             "message.eml",
		`bad:name*?"<>|`:       "badname.eml",
		"CON":                  "_CON.eml",
		"com1.report":          "_com1.report.eml",
		"LPT0":                 "LPT0.eml",
	}
	for subject, want := range cases {
		if got := emlFilename(subject); got != want {
			t.Errorf("emlFilename(%q) = %q, want %q", subject, got, want)
		}
	}
	long := emlFilename(strings.Repeat("x", 400))
	if len(long) != 124 {
		t.Errorf("long filename length = %d, want 124", len(long))
	}
	multibyte := emlFilename(strings.Repeat("a", 119) + "é")
	if !utf8.ValidString(multibyte) {
		t.Errorf("multibyte filename %q is not valid UTF-8", multibyte)
	}
	if want := strings.Repeat("a", 119) + ".eml"; multibyte != want {
		t.Errorf("multibyte filename = %q, want %q", multibyte, want)
	}
}

func TestSaveMessageEmlRejectsFeedItems(t *testing.T) {
	app, writer := newMailHandlerTestApp(t)
	if _, err := app.saveMessageEml(context.Background(), map[string]any{"thread_id": "rssacc#rss#sub1#item1"}); err == nil {
		t.Fatal("saveMessageEml on a feed item = nil error, want rejection")
	}
	if len(writer.calls) != 0 {
		t.Fatalf("sidecar calls = %#v, want none", writer.calls)
	}
}

func TestMessageEmlSourceUsesUIDAndCurrentFolder(t *testing.T) {
	threadID := formatImapThreadID("acc", "INBOX", "k1")
	params, err := messageEmlSource(map[string]any{
		"thread_id":   threadID,
		"message_ids": []any{threadID + "#42"},
		"folder":      "Archive",
	})
	if err != nil {
		t.Fatal(err)
	}
	if params["account"] != "acc" || params["folder"] != "Archive" || params["uid"] != uint32(42) {
		t.Fatalf("source params = %#v", params)
	}
}

func TestAttachmentOpenableAllowsViewersAndBlocksExecutables(t *testing.T) {
	openable := []string{"report.pdf", "Photo.JPEG", "notes.md", "deck.pptx", "clip.mp4", "0.pdf"}
	for _, name := range openable {
		if !attachmentOpenable(name) {
			t.Fatalf("expected %q to be openable", name)
		}
	}

	// Double extensions are judged by the last one, and anything that can carry
	// code stays behind the save dialog.
	blocked := []string{"invoice.pdf.exe", "setup.msi", "run.sh", "launcher.desktop", "budget.xlsm", "old.doc", "report.odt", "sheet.ods", "files.zip", "noext"}
	for _, name := range blocked {
		if attachmentOpenable(name) {
			t.Fatalf("expected %q not to be openable", name)
		}
	}
}

func TestOpenAttachmentRefusesTraversalAndUnlistedTypes(t *testing.T) {
	if _, err := mediaFilePath(""); err == nil {
		t.Fatal("expected an empty key to be rejected")
	}
	// A traversing key is neutralised rather than escaping the media root.
	escaped, err := mediaFilePath("../../etc/passwd")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if !strings.HasPrefix(escaped, mediaDir()+string(os.PathSeparator)) {
		t.Fatalf("key escaped the media root: %s", escaped)
	}

	app := &App{}

	res, err := app.openAttachment(context.Background(), map[string]any{"key": "acc/INBOX/1/0.exe", "filename": "invoice.exe"})
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if opened, _ := res.(map[string]any)["opened"].(bool); opened {
		t.Fatal("expected an unlisted type not to be opened")
	}
}

func TestMailMoveAcrossAccountsPassesDestinationAndExactSource(t *testing.T) {
	for _, explicit := range []bool{false, true} {
		t.Run(map[bool]string{false: "thread", true: "explicit-uids"}[explicit], func(t *testing.T) {
			threadID := formatImapThreadID("acc", "INBOX", "k1#Todo")
			app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"ok": true, "moved": float64(2)}})
			payload := map[string]any{"thread_id": threadID, "target_account_id": "other", "target_folder_id": "INBOX"}
			if explicit {
				payload["message_ids"] = []any{"11", "12"}
			}
			if _, err := app.mailMove(payload); err != nil {
				t.Fatal(err)
			}
			if len(writer.calls) != 1 {
				t.Fatalf("sidecar calls = %#v, want one cross-account move", writer.calls)
			}
			want := map[string]any{"account": "acc", "folder": "INBOX", "target_account": "other", "target_folder": "INBOX"}
			if explicit {
				want["uids"] = []any{float64(11), float64(12)}
			} else {
				want["thread_key"] = "k1#Todo"
			}
			assertCall(t, writer.calls[0], "messages.move", want)
		})
	}
}

// An encrypted send that reached To/Cc but not every Bcc succeeds (a retry
// would deliver it twice) and names who didn't get it.
func TestMailSendReportsUndeliveredCopies(t *testing.T) {
	app, _ := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{
		"ok":          true,
		"undelivered": []any{"blind@example.com"},
		"unconfirmed": []any{"maybe@example.com"},
	}})

	out, err := app.mailSend(map[string]any{"account_id": "acc", "to": "bob@example.com", "bcc": "blind@example.com, maybe@example.com"})
	if err != nil {
		t.Fatal(err)
	}
	got, _ := out.(map[string]any)["undelivered"].([]string)
	if len(got) != 1 || got[0] != "blind@example.com" {
		t.Fatalf("send result = %#v, want blind@example.com undelivered", out)
	}
	unconfirmed, _ := out.(map[string]any)["unconfirmed"].([]string)
	if len(unconfirmed) != 1 || unconfirmed[0] != "maybe@example.com" {
		t.Fatalf("send result = %#v, want maybe@example.com unconfirmed", out)
	}
}

// Archive is one core call: the core decides what archiving means where the
// thread is viewed (mail_model::archive_plan), and its reply goes back as is.
func TestMailArchiveAsksTheCoreWithTheThreadKey(t *testing.T) {
	threadID := formatImapThreadID("acc", "[Gmail]/All Mail", "<root@example.com>")
	reply := map[string]any{"ok": true, "moved": float64(0), "already_archived": true, "thread_id": threadID}
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: reply})

	out, err := app.mailArchive(map[string]any{"thread_id": threadID})
	if err != nil {
		t.Fatal(err)
	}
	assertCall(t, writer.calls[0], "messages.archive", map[string]any{
		"account":    "acc",
		"folder":     "[Gmail]/All Mail",
		"thread_key": "<root@example.com>",
	})
	if len(writer.calls) != 1 {
		t.Fatalf("sidecar calls = %#v, want one messages.archive", writer.calls)
	}
	if result := out.(map[string]any); result["already_archived"] != true || result["thread_id"] != threadID {
		t.Fatalf("archive result = %#v, want the core's reply", result)
	}
}

func TestMailArchiveAsksTheCoreWithTheUID(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"ok": true}})

	if _, err := app.mailArchive(map[string]any{"thread_id": "acc#INBOX#7"}); err != nil {
		t.Fatal(err)
	}
	assertCall(t, writer.calls[0], "messages.archive", map[string]any{
		"account": "acc",
		"folder":  "INBOX",
		"uid":     float64(7),
	})
}

// A feed folder is renamed or deleted in the core, and the folders it returns
// are already in bridge shape: the RSS Inbox keeps its "inbox" id.
func TestFeedFolderRenameAndDeletePassTheCoreResultThrough(t *testing.T) {
	folders := []any{map[string]any{"id": "inbox", "name": "Inbox", "role": "inbox"}}
	app, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"ok": true, "renamed": []any{[]any{"Work", "Jobs"}}, "folders": folders}},
		sidecarResponsePlan{Result: map[string]any{"ok": true, "removed": []any{"Jobs"}, "folders": folders}},
	)
	out, err := app.folderRename(map[string]any{"account_id": "rss-feeds", "folder_id": "Work", "name": "Jobs"})
	if err != nil {
		t.Fatal(err)
	}
	assertCall(t, writer.calls[0], "folders.rename", map[string]any{"account": "rss-feeds", "folder": "Work", "name": "Jobs"})
	result, _ := out.(map[string]any)
	listed, _ := result["folders"].([]any)
	if first, _ := listed[0].(map[string]any); first["id"] != "inbox" {
		t.Fatalf("folders = %#v, want the core's own", result["folders"])
	}
	if _, err := app.folderDelete(map[string]any{"account_id": "rss-feeds", "folder_id": "Jobs"}); err != nil {
		t.Fatal(err)
	}
	assertCall(t, writer.calls[1], "folders.delete", map[string]any{"account": "rss-feeds", "folder": "Jobs"})
}

// A feed folder is made in the core, which returns it already in bridge shape.
func TestFeedFolderCreatePassesTheCoreResultThrough(t *testing.T) {
	created := map[string]any{"id": "News", "name": "News", "role": "folder", "account_id": "rss-feeds"}
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"folders": []any{created}}})
	out, err := app.folderCreate(map[string]any{"account_id": "rss-feeds", "name": "News"})
	if err != nil {
		t.Fatal(err)
	}
	assertCall(t, writer.calls[0], "folders.create", map[string]any{"account": "rss-feeds", "name": "News"})
	result, _ := out.(map[string]any)
	listed, _ := result["folders"].([]any)
	if len(listed) != 1 || listed[0].(map[string]any)["id"] != "News" {
		t.Fatalf("folders = %#v, want the core's own", result["folders"])
	}
}
