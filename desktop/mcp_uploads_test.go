package meron

import (
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

// sendMCPUpload sends content to an upload_url, with no credential.
func sendMCPUpload(t *testing.T, s *mcpService, url, method, content string, tweak func(*http.Request)) (int, string) {
	t.Helper()
	path, ok := strings.CutPrefix(url, "http://"+mcpAddress)
	if !ok {
		t.Fatalf("upload_url = %q", url)
	}
	r := httptest.NewRequest(method, path, strings.NewReader(content))
	r.Host = mcpAddress
	if tweak != nil {
		tweak(r)
	}
	w := httptest.NewRecorder()
	s.handler().ServeHTTP(w, r)
	return w.Code, w.Body.String()
}

func newMCPUpload(t *testing.T, session *mcp.ClientSession, filename string) (id, url string) {
	t.Helper()
	made := operationResult(t, callMCP(t, session, "create_upload", map[string]any{"account_id": "allowed", "filename": filename}))
	id, _ = made["upload_id"].(string)
	url, _ = made["upload_url"].(string)
	return id, url
}

func TestMCPDraftAttachments(t *testing.T) {
	t.Setenv("TMPDIR", t.TempDir())
	ok := sidecarResponsePlan{Result: map[string]any{"ok": true}}
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Error: "offline"}, ok, ok, ok)
	s := testMCPService(t, app, true)
	session := connectTestMCP(t, s)
	id, url := newMCPUpload(t, session, "../Report.pdf")
	draft := map[string]any{"account_id": "allowed", "body": "Hi", "attachments": []string{id}}
	if !callMCP(t, session, "create_draft", draft).IsError || len(writer.calls) != 0 {
		t.Fatal("attached a file that was never sent")
	}
	if code, body := sendMCPUpload(t, s, url, http.MethodPut, "%PDF-1.7", nil); code != http.StatusOK || !strings.Contains(body, `"size":8`) {
		t.Fatal(code, body)
	}
	if code, _ := sendMCPUpload(t, s, url, http.MethodPut, "other", nil); code != http.StatusConflict {
		t.Fatalf("second file: %d", code)
	}
	// A save that fails leaves the upload for a retry; one that works uses it up.
	if !callMCP(t, session, "create_draft", draft).IsError {
		t.Fatal("reported a failed save as done")
	}
	if result := callMCP(t, session, "create_draft", draft); result.IsError {
		t.Fatal(result)
	}
	files, _ := writer.calls[1].Params["attachments"].([]any)
	if len(files) != 1 || writer.calls[1].Params["keep_attachments"] != nil {
		t.Fatal(writer.calls[1])
	}
	file := files[0].(map[string]any)
	path, _ := file["path"].(string)
	if file["filename"] != "Report.pdf" || file["mime"] != "application/pdf" || path == "" {
		t.Fatal(file)
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("used upload stays: %v", err)
	}
	if !callMCP(t, session, "create_draft", draft).IsError || len(writer.calls) != 2 {
		t.Fatal("used an upload twice")
	}

	update := map[string]any{"account_id": "allowed", "draft_id": "<a@example.com>", "body": "Hi"}
	for i, want := range []any{true, nil} {
		if i == 1 {
			update["keep_attachments"] = false
		}
		if result := callMCP(t, session, "update_draft", update); result.IsError {
			t.Fatal(result)
		}
		if last := writer.calls[len(writer.calls)-1]; last.Params["keep_attachments"] != want {
			t.Fatal(last)
		}
	}
}

func TestMCPUploadRefusals(t *testing.T) {
	t.Setenv("TMPDIR", t.TempDir())
	app, _ := newMailHandlerTestApp(t)
	s := testMCPService(t, app, true)
	session := connectTestMCP(t, s)
	credential := s.config.Clients[0].TokenHash
	id, url := newMCPUpload(t, session, "a.txt")
	for name, tc := range map[string]struct {
		method string
		tweak  func(*http.Request)
		want   int
	}{
		"web page":   {http.MethodPut, func(r *http.Request) { r.Header.Set("Origin", "https://example.com") }, http.StatusForbidden},
		"other host": {http.MethodPut, func(r *http.Request) { r.Host = "example.com" }, http.StatusForbidden},
		"read":       {http.MethodGet, nil, http.StatusMethodNotAllowed},
		"form":       {http.MethodPost, func(r *http.Request) { r.Header.Set("Content-Type", "multipart/form-data; boundary=x") }, http.StatusUnsupportedMediaType},
		"unknown":    {http.MethodPut, func(r *http.Request) { r.URL.Path = mcpUploadPrefix + "x" }, http.StatusNotFound},
		"too large":  {http.MethodPut, func(r *http.Request) { r.ContentLength = mcpUploadMaxBytes + 1 }, http.StatusRequestEntityTooLarge},
		"breaks off": {http.MethodPut, func(r *http.Request) { r.Body = io.NopCloser(io.MultiReader(strings.NewReader("a"), brokenReader{})) }, http.StatusBadRequest},
	} {
		if code, body := sendMCPUpload(t, s, url, tc.method, "a", tc.tweak); code != tc.want {
			t.Errorf("%s: %d %s", name, code, body)
		}
	}
	// None of that used the URL up. A length not told is measured.
	if code, body := sendMCPUpload(t, s, url, http.MethodPut, "abc", func(r *http.Request) { r.ContentLength = -1 }); code != http.StatusOK || !strings.Contains(body, `"size":3`) {
		t.Fatal(code, body)
	}
	// The hour starts anew when a file arrives, or a save with it fails.
	for _, use := range []func(){
		func() {},
		func() {
			_, done, err := s.uploads.take(credential, []string{id})
			if err != nil {
				t.Fatal(err)
			}
			s.uploads.byID[id].expires = time.Now().Add(-time.Second)
			done(false)
		},
	} {
		use()
		if left := time.Until(s.uploads.byID[id].expires); left < mcpUploadTTL-time.Minute {
			t.Fatalf("time left = %v", left)
		}
	}
	if _, _, err := s.uploads.take("other", []string{id}); err == nil {
		t.Fatal("another client took the upload")
	}
	if _, _, err := s.uploads.take(credential, []string{id, id}); err == nil {
		t.Fatal("took one upload twice")
	}

	// What waits is bounded together, and a file held for one arriving counts.
	s.uploads.byID[id].size = mcpUploadsMaxBytes - 2
	second, secondURL := newMCPUpload(t, session, "b.txt")
	if code, _ := sendMCPUpload(t, s, secondURL, http.MethodPut, "abc", nil); code != http.StatusRequestEntityTooLarge {
		t.Fatalf("over the total: %d", code)
	}
	path := s.uploads.byID[id].path
	s.uploads.byID[id].expires = time.Now().Add(-time.Second)
	if code, _ := sendMCPUpload(t, s, secondURL, http.MethodPut, "abc", nil); code != http.StatusOK {
		t.Fatalf("after the first expired: %d", code)
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("expired file stays: %v", err)
	}

	// Without the permission, or once the credential is replaced, a URL handed
	// out before is worth nothing.
	_, third := newMCPUpload(t, session, "c.txt")
	s.config.Clients[0].TokenHash = "replaced"
	if code, _ := sendMCPUpload(t, s, third, http.MethodPut, "abc", nil); code != http.StatusNotFound {
		t.Fatalf("after replacing the credential: %d", code)
	}
	s.config.Clients[0].TokenHash = credential
	s.config.Clients[0].Drafts = false
	if code, _ := sendMCPUpload(t, s, third, http.MethodPut, "abc", nil); code != http.StatusNotFound {
		t.Fatalf("without permission: %d", code)
	}
	path = s.uploads.byID[second].path
	s.close()
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("file stays after quitting: %v", err)
	}
}

type brokenReader struct{}

func (brokenReader) Read([]byte) (int, error) { return 0, fmt.Errorf("connection lost") }
