package meron

import (
	"context"
	"encoding/json"
	"io"
	"os"
	"path/filepath"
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

// The core moves mail: the bridge hands the frontend's commands through as
// they are, and the core's answers back.
func TestMailPlacementGoesToTheCore(t *testing.T) {
	threadID := formatImapThreadID("acc", "INBOX", "k1#Todo")
	for command, payload := range map[string]map[string]any{
		"mail.delete":  {"thread_id": threadID, "message_ids": []any{threadID + "#11"}},
		"mail.move":    {"thread_id": threadID, "target_folder_id": "Archive"},
		"mail.copy":    {"thread_id": threadID, "target_account_id": "other", "target_folder_id": "INBOX"},
		"mail.archive": {"thread_id": threadID},
	} {
		reply := map[string]any{"ok": true, "moved": float64(1)}
		app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: reply})
		out, err := app.InvokeContext(context.Background(), command, payload)
		if err != nil {
			t.Fatal(err)
		}
		if len(writer.calls) != 1 {
			t.Fatalf("%s sidecar calls = %#v, want one", command, writer.calls)
		}
		assertCall(t, writer.calls[0], command, asJSON(t, payload).(map[string]any))
		if !reflect.DeepEqual(asJSON(t, out), asJSON(t, reply)) {
			t.Fatalf("%s = %#v, want the core's answer", command, out)
		}
	}
}

// The core sends the message; the bridge only puts the composer's files in
// place, by path, and hands everything else through.
func TestMailSendPutsComposerFilesInPlace(t *testing.T) {
	useTempMediaDirs(t)
	src := filepath.Join(t.TempDir(), "report.pdf")
	if err := os.WriteFile(src, []byte("%PDF-1.7 body"), 0o600); err != nil {
		t.Fatal(err)
	}
	file, err := stageComposerFile(src, "report.pdf", false)
	if err != nil {
		t.Fatal(err)
	}
	key := file["key"].(string)
	path, err := mediaFilePath(key)
	if err != nil {
		t.Fatal(err)
	}
	reply := map[string]any{"ok": true, "queued": false, "undelivered": []any{"blind@example.com"}}
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: reply})
	payload := map[string]any{
		"account_id":   "acc",
		"to":           "bob@example.com",
		"bcc":          "blind@example.com",
		"sent_preview": "preview-1",
		"attachments": []any{
			map[string]any{"filename": "report.pdf", "mime": "application/pdf", "key": key},
			map[string]any{"filename": "note.txt", "mime": "text/plain", "data": "bm90ZQ=="},
		},
	}
	out, err := app.mailSend(payload)
	if err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(out, reply) {
		t.Fatalf("result = %#v, want the core's", out)
	}
	if len(writer.calls) != 1 {
		t.Fatalf("sidecar calls = %#v, want one", writer.calls)
	}
	want := map[string]any{
		"account_id":   "acc",
		"to":           "bob@example.com",
		"bcc":          "blind@example.com",
		"sent_preview": "preview-1",
		"attachments": []any{
			map[string]any{"filename": "report.pdf", "mime": "application/pdf", "inline_id": "", "path": path},
			map[string]any{"filename": "note.txt", "mime": "text/plain", "inline_id": "", "data": "bm90ZQ=="},
		},
	}
	assertCall(t, writer.calls[0], "mail.send", want)
	// The frontend's own payload is left as it was.
	if _, ok := payload["attachments"].([]any)[0].(map[string]any)["path"]; ok {
		t.Fatal("payload changed")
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

// An encrypted send that reached To/Cc but not every Bcc succeeds (a retry
// would deliver it twice) and names who didn't get it.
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

// held says which draft or sent message holds key, if any.
func held(key string) string {
	composerFiles.mu.Lock()
	defer composerFiles.mu.Unlock()
	composerFiles.loadLocked()
	for owner, files := range composerFiles.owners {
		if _, ok := files[key]; ok {
			return owner
		}
	}
	return ""
}

// The core keeps the draft; the bridge claims the composer's files for it
// (from its provisional id on), puts them in place, and lets them go once
// the draft is discarded.
func TestDraftsHoldTheirComposerFiles(t *testing.T) {
	useTempComposerFiles(t)
	key := stageText(t, "greenhouse plan")
	path, err := mediaFilePath(key)
	if err != nil {
		t.Fatal(err)
	}
	attachment := map[string]any{"filename": "note.txt", "mime": "text/plain", "key": key}

	// Saved while the core is down: the provisional draft holds the file.
	offline := &App{}
	if _, err := offline.InvokeContext(context.Background(), "mail.saveDraft", map[string]any{
		"account_id": "grace@example.org", "draft_id": "draft-6", "attachments": []any{attachment},
	}); err == nil {
		t.Fatal("saved without the core")
	}
	if owner := held(key); owner != "draft-6" {
		t.Fatalf("held by %q, want draft-6", owner)
	}

	app, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"ok": true}},
		sidecarResponsePlan{Result: map[string]any{"ok": true, "deleted": 1, "permanent": true}},
	)
	if _, err := app.mailSaveDraft(map[string]any{
		"account_id": "grace@example.org", "draft_id": "draft-7", "previous_draft_id": "draft-6",
		"attachments": []any{attachment},
	}); err != nil {
		t.Fatal(err)
	}
	assertCall(t, writer.calls[0], "mail.saveDraft", map[string]any{
		"account_id": "grace@example.org", "draft_id": "draft-7", "previous_draft_id": "draft-6",
		"attachments": []any{map[string]any{"filename": "note.txt", "mime": "text/plain", "inline_id": "", "path": path}},
	})
	if owner := held(key); owner != "draft-7" {
		t.Fatalf("held by %q, want draft-7", owner)
	}

	if _, err := app.mailDiscardDraft(map[string]any{"account_id": "grace@example.org", "draft_id": "draft-7"}); err != nil {
		t.Fatal(err)
	}
	assertCall(t, writer.calls[1], "mail.discardDraft", map[string]any{"account_id": "grace@example.org", "draft_id": "draft-7"})
	if owner := held(key); owner != "" {
		t.Fatalf("still held by %q", owner)
	}
}
