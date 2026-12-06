package meron

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func useTempMediaDirs(t *testing.T) {
	t.Helper()
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("XDG_RUNTIME_DIR", t.TempDir())
}

func TestStageComposerFileCopiesIntoMediaFolder(t *testing.T) {
	useTempMediaDirs(t)
	src := filepath.Join(t.TempDir(), "report.pdf")
	if err := os.WriteFile(src, []byte("%PDF-1.7 body"), 0o600); err != nil {
		t.Fatal(err)
	}
	file, err := stageComposerFile(src, "report.pdf", false)
	if err != nil {
		t.Fatal(err)
	}
	key, _ := file["key"].(string)
	name, ok := strings.CutPrefix(key, outgoingMediaPrefix)
	if !ok || !strings.HasSuffix(name, ".pdf") || strings.Contains(name, "/") {
		t.Fatalf("key = %q, want an outgoing .pdf key", key)
	}
	if file["mime"] != "application/pdf" || file["size"] != int64(13) || file["name"] != "report.pdf" ||
		file["digest"] != "5ac7fd3182af0cf2f631ea77ddcba40dbfc8a5bcc79ad108836414019f5eeec0" {
		t.Fatalf("file = %v", file)
	}
	path, err := mediaFilePath(key)
	if err != nil || filepath.Dir(path) != outgoingMediaDir() {
		t.Fatalf("path = %q, %v", path, err)
	}
	data, err := os.ReadFile(path)
	if err != nil || string(data) != "%PDF-1.7 body" {
		t.Fatalf("staged copy = %q, %v", data, err)
	}
	// They are the user's own files: clearing the cache leaves them alone.
	if _, err := (&App{}).storageClearCache(); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(path); err != nil {
		t.Fatalf("clearing the cache removed a composer file: %v", err)
	}
}

func TestStageComposerFileTypesByNameWhenAsked(t *testing.T) {
	useTempMediaDirs(t)
	src := filepath.Join(t.TempDir(), "logo.svg")
	_ = os.WriteFile(src, []byte(`<svg xmlns="http://www.w3.org/2000/svg"/>`), 0o600)
	file, err := stageComposerFile(src, "logo.svg", true)
	if err != nil {
		t.Fatal(err)
	}
	if file["mime"] != "image/svg+xml" {
		t.Fatalf("mime = %v", file["mime"])
	}
}

func TestStageComposerFileRefusesFolder(t *testing.T) {
	useTempMediaDirs(t)
	if _, err := stageComposerFile(t.TempDir(), "folder", false); err == nil {
		t.Fatal("staged a folder")
	}
}

func TestStageAttachmentKeepsDecryptedFilesInSecureFolder(t *testing.T) {
	useTempMediaDirs(t)
	if err := os.MkdirAll(secureMediaDir(), 0o700); err != nil {
		t.Fatal(err)
	}
	_ = os.WriteFile(filepath.Join(secureMediaDir(), "secret.txt"), []byte("plain text"), 0o600)
	res, err := (&App{}).stageAttachment(map[string]any{"key": secureMediaPrefix + "secret.txt", "filename": "secret.txt"})
	if err != nil {
		t.Fatal(err)
	}
	key, _ := res.(map[string]any)["key"].(string)
	if !strings.HasPrefix(key, secureMediaPrefix) {
		t.Fatalf("key = %q, want one in the secure folder", key)
	}
	if entries, _ := os.ReadDir(mediaDir()); len(entries) != 0 {
		t.Fatalf("decrypted file copied into the plain cache: %v", entries)
	}
}

func TestComposerUploadStreamsIntoMediaFolder(t *testing.T) {
	useTempMediaDirs(t)
	req := httptest.NewRequest(http.MethodPost, composerUploadPath+"?name=notes.txt", strings.NewReader("hello"))
	req.Header.Set(composerUploadHeader, "1")
	req.Header.Set("Content-Type", "text/plain")
	rec := httptest.NewRecorder()
	composerUploadHandler().ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("code = %d %s", rec.Code, rec.Body)
	}
	var file struct {
		Key, Name, Mime string
		Size            int64
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &file); err != nil {
		t.Fatal(err)
	}
	if file.Name != "notes.txt" || file.Mime != "text/plain" || file.Size != 5 || !strings.HasSuffix(file.Key, ".txt") {
		t.Fatalf("file = %+v", file)
	}
	path, err := mediaFilePath(file.Key)
	if err != nil || filepath.Dir(path) != outgoingMediaDir() {
		t.Fatalf("path = %q, %v", path, err)
	}
	if data, _ := os.ReadFile(path); string(data) != "hello" {
		t.Fatalf("stored = %q", data)
	}
}

func TestComposerUploadNeedsItsHeader(t *testing.T) {
	useTempMediaDirs(t)
	rec := httptest.NewRecorder()
	composerUploadHandler().ServeHTTP(rec, httptest.NewRequest(http.MethodPost, composerUploadPath+"?name=a", strings.NewReader("x")))
	if rec.Code != http.StatusForbidden {
		t.Fatalf("code = %d, want a form post refused", rec.Code)
	}
}

func TestSidecarAttachmentsResolveKeys(t *testing.T) {
	useTempMediaDirs(t)
	_ = os.MkdirAll(mediaDir(), 0o755)
	_ = os.WriteFile(filepath.Join(mediaDir(), "abc.txt"), []byte("x"), 0o600)
	out, err := sidecarAttachments([]AttachmentInput{
		{Filename: "a.txt", Mime: "text/plain", Key: "abc.txt"},
		{Filename: "b.png", Mime: "image/png", Data: "AQID", InlineID: "cid1"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if out[0]["path"] != filepath.Join(mediaDir(), "abc.txt") || out[0]["data"] != nil {
		t.Fatalf("keyed attachment = %v", out[0])
	}
	if out[1]["data"] != "AQID" || out[1]["path"] != nil || out[1]["inline_id"] != "cid1" {
		t.Fatalf("data attachment = %v", out[1])
	}
}

func TestSidecarAttachmentsRefuseMissingOrEscapingKeys(t *testing.T) {
	useTempMediaDirs(t)
	for _, key := range []string{"gone.txt", "../../etc/passwd"} {
		if _, err := sidecarAttachments([]AttachmentInput{{Filename: "a", Key: key}}); err == nil {
			t.Errorf("key %q accepted", key)
		}
	}
}

func TestPageCannotPassAttachmentPath(t *testing.T) {
	var req SendMailRequest
	if err := decode(map[string]any{"attachments": []any{map[string]any{"filename": "a", "path": "/etc/passwd"}}}, &req); err != nil {
		t.Fatal(err)
	}
	out, err := sidecarAttachments(req.Attachments)
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := out[0]["path"]; ok {
		t.Fatalf("a path from the page reached the core: %v", out[0])
	}
}

func TestRemoveStagedFilesTakesBackAFailedPick(t *testing.T) {
	useTempMediaDirs(t)
	src := filepath.Join(t.TempDir(), "notes.txt")
	if err := os.WriteFile(src, []byte("notes"), 0o600); err != nil {
		t.Fatal(err)
	}
	file, err := stageComposerFile(src, "notes.txt", false)
	if err != nil {
		t.Fatal(err)
	}
	received := filepath.Join(mediaDir(), "acct", "kept.txt")
	_ = os.MkdirAll(filepath.Dir(received), 0o755)
	_ = os.WriteFile(received, []byte("kept"), 0o600)
	removeStagedFiles([]any{file, map[string]any{"key": "acct/kept.txt"}})
	path, _ := mediaFilePath(file["key"].(string))
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("staged file still there: %v", err)
	}
	if _, err := os.Stat(received); err != nil {
		t.Fatalf("a received attachment went: %v", err)
	}
}

func TestSidecarAttachmentsSniffAnUnknownType(t *testing.T) {
	useTempMediaDirs(t)
	_ = os.MkdirAll(mediaDir(), 0o755)
	_ = os.WriteFile(filepath.Join(mediaDir(), "quoted"), []byte("GIF89a\x01\x00\x01\x00"), 0o600)
	out, err := sidecarAttachments([]AttachmentInput{{Filename: "inline-image", Key: "quoted"}})
	if err != nil {
		t.Fatal(err)
	}
	if out[0]["mime"] != "image/gif" {
		t.Fatalf("mime = %v, want the file's own", out[0]["mime"])
	}
}

func TestStoredExtensionIsURLSafe(t *testing.T) {
	for name, want := range map[string]string{
		"report.PDF":       ".pdf",
		"report.txt#final": "",
		"a.tar gz":         "",
		"noext":            "",
		"photo.jpeg?x=1":   "",
	} {
		if got := storedExtension(name); got != want {
			t.Errorf("storedExtension(%q) = %q, want %q", name, got, want)
		}
	}
}

func TestSidecarAttachmentsLeaveOutAGoneQuotedImage(t *testing.T) {
	useTempMediaDirs(t)
	out, err := sidecarAttachments([]AttachmentInput{{Filename: "quoted.png", Key: "acct/gone.png", InlineID: "cid1"}})
	if err != nil || len(out) != 0 {
		t.Fatalf("out = %v, %v; want the quoted image left out", out, err)
	}
	if _, err := sidecarAttachments([]AttachmentInput{{Filename: "mine.png", Key: outgoingMediaPrefix + "0b9d6f9e-5d2a-4c39-9c1b-2f8f5e0a7c11.png", InlineID: "cid2"}}); err == nil {
		t.Fatal("an attached image that went was left out unsaid")
	}
}
