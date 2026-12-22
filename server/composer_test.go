package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"
)

func TestStageOutgoingKeepsTheFolderBounded(t *testing.T) {
	profile := t.TempDir()
	staged, err := stageOutgoing(profile, "../Plan Notes.PDF", "application/pdf", 3, strings.NewReader("pdf"))
	if err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(staged.Key, outgoingMediaPrefix) || !strings.HasSuffix(staged.Key, ".pdf") ||
		staged.Name != "Plan Notes.PDF" || staged.Size != 3 || len(staged.Digest) != 64 {
		t.Fatalf("staged: %+v", staged)
	}
	if _, err := stageOutgoing(profile, "big.bin", "", maxOutgoing, io.LimitReader(zeros{}, maxOutgoing)); err != errOutgoingFull {
		t.Fatalf("over the cap: %v", err)
	}
	entries, _ := os.ReadDir(filepath.Join(profile, outgoingFolder))
	if len(entries) != 1 {
		t.Fatalf("a refused file was kept: %d files", len(entries))
	}
	// Old files go, making room.
	old := time.Now().Add(-2 * outgoingTTL)
	if err := os.Chtimes(filepath.Join(filepath.Join(profile, outgoingFolder), entries[0].Name()), old, old); err != nil {
		t.Fatal(err)
	}
	if pruneOutgoing(profile, time.Now().Add(-outgoingTTL)); fileCount(t, filepath.Join(profile, outgoingFolder)) != 0 {
		t.Fatal("an old file stayed")
	}
}

type zeros struct{}

func (zeros) Read(p []byte) (int, error) { clear(p); return len(p), nil }

func fileCount(t *testing.T, dir string) int {
	t.Helper()
	entries, err := os.ReadDir(dir)
	if err != nil && !os.IsNotExist(err) {
		t.Fatal(err)
	}
	return len(entries)
}

func TestWithAttachmentDataSendsBytesNotKeys(t *testing.T) {
	profile := t.TempDir()
	staged, err := stageOutgoing(profile, "a.txt", "text/plain", 5, strings.NewReader("hello"))
	if err != nil {
		t.Fatal(err)
	}
	params, _ := json.Marshal(map[string]any{
		"to": "user2@mail.localhost",
		"attachments": []map[string]any{
			{"filename": "a.txt", "mime": "text/plain", "key": staged.Key},
			{"filename": "pasted.png", "mime": "image/png", "data": "aGk="},
			// An image quoted from received mail, no longer cached: left out.
			{"filename": "q.png", "key": "mail/INBOX/9/0.png", "inline_id": "q"},
		},
	})
	took := false
	out, release, err := withAttachmentData(profile, params, func() (func(), error) {
		took = true
		return func() {}, nil
	})
	if err != nil || !took {
		t.Fatal(err, took)
	}
	release()
	var request struct {
		To          string           `json:"to"`
		Attachments []map[string]any `json:"attachments"`
	}
	if err := json.Unmarshal(out, &request); err != nil {
		t.Fatal(err)
	}
	if request.To != "user2@mail.localhost" || len(request.Attachments) != 2 {
		t.Fatalf("request: %s", out)
	}
	if _, keyed := request.Attachments[0]["key"]; keyed || request.Attachments[0]["data"] != base64.StdEncoding.EncodeToString([]byte("hello")) {
		t.Fatalf("staged file: %v", request.Attachments[0])
	}
	if request.Attachments[1]["data"] != "aGk=" {
		t.Fatalf("data attachment: %v", request.Attachments[1])
	}

	for name, attachment := range map[string]map[string]any{
		"a path":           {"filename": "p", "path": "/etc/passwd"},
		"a missing file":   {"filename": "gone.txt", "key": "outgoing/0000.txt"},
		"a key out":        {"filename": "db", "key": "../meron.db"},
		"an inline staged": {"filename": "i.png", "key": "outgoing/none.png", "inline_id": "i"},
	} {
		params, _ := json.Marshal(map[string]any{"attachments": []map[string]any{attachment}})
		if _, _, err := withAttachmentData(profile, params, func() (func(), error) { return func() {}, nil }); err == nil {
			t.Errorf("%s: sent", name)
		}
	}
}

// The composer's file commands and upload, through the gateway, on the
// user's own folder.
func TestComposerFilesThroughTheGateway(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	profile := cacheDir(g.cfg.Cache, g.userID("user1@mail.localhost"))

	upload := func(headers map[string]string) (*http.Response, stagedFile) {
		t.Helper()
		request, _ := http.NewRequest("POST", g.server.URL+"/composer/upload?name=notes.txt", bytes.NewReader([]byte("notes")))
		for k, v := range headers {
			request.Header.Set(k, v)
		}
		response, err := client.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = response.Body.Close() }()
		var staged stagedFile
		_ = json.NewDecoder(response.Body).Decode(&staged)
		return response, staged
	}
	if response, _ := upload(map[string]string{"Origin": g.server.URL}); response.StatusCode != http.StatusForbidden {
		t.Fatalf("upload without the page's header: %d", response.StatusCode)
	}
	response, staged := upload(map[string]string{"Origin": g.server.URL, "X-Meron-Upload": "1", "Content-Type": "text/plain"})
	if response.StatusCode != http.StatusOK || staged.Size != 5 || staged.Mime != "text/plain" {
		t.Fatalf("upload: %d %+v", response.StatusCode, staged)
	}
	if got, _ := os.ReadFile(filepath.Join(filepath.Join(profile, outgoingFolder), strings.TrimPrefix(staged.Key, outgoingMediaPrefix))); string(got) != "notes" {
		t.Fatalf("staged file: %q", got)
	}

	// A received attachment, staged and digested.
	if err := os.MkdirAll(filepath.Join(profile, workerFolder, "media", "mail"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(profile, workerFolder, "media", "mail", "1.txt"), []byte("notes"), 0o600); err != nil {
		t.Fatal(err)
	}
	status, out := g.callWith(client, "composer.stageAttachment", map[string]any{"key": "mail/1.txt", "filename": "fwd.txt"})
	var forwarded stagedFile
	_ = json.Unmarshal(out["result"], &forwarded)
	if status != http.StatusOK || !strings.HasPrefix(forwarded.Key, outgoingMediaPrefix) || forwarded.Digest != staged.Digest {
		t.Fatalf("stageAttachment: %d %s", status, out["result"])
	}
	status, out = g.callWith(client, "composer.attachmentDigest", map[string]any{"key": "mail/1.txt"})
	if status != http.StatusOK || !strings.Contains(string(out["result"]), staged.Digest) {
		t.Fatalf("attachmentDigest: %d %s", status, out["result"])
	}
	if status, _ := g.callWith(client, "composer.stageAttachment", map[string]any{"key": "../../master.key"}); status == http.StatusOK {
		t.Fatal("staged a file outside the user's folder")
	}

	// Released files go; the mail cache's stay.
	g.callWith(client, "composer.releaseFiles", map[string]any{"keys": []string{staged.Key, forwarded.Key, "mail/1.txt"}})
	if n := fileCount(t, filepath.Join(profile, outgoingFolder)); n != 0 {
		t.Fatalf("%d staged files left", n)
	}
	if _, err := os.Stat(filepath.Join(profile, workerFolder, "media", "mail", "1.txt")); err != nil {
		t.Fatalf("released the mail cache's file: %v", err)
	}
}

// callWith is call with params.
func (g *gateway) callWith(client *http.Client, method string, params any) (int, map[string]json.RawMessage) {
	g.t.Helper()
	body, _ := json.Marshal(map[string]any{"method": method, "params": params})
	return g.call(client, method, func(r *http.Request) {
		r.Body = io.NopCloser(bytes.NewReader(body))
		r.ContentLength = int64(len(body))
	})
}

// Uploads in flight reserve their room: concurrent ones can't each find the
// space only one has, and empty files can't pile up past the count.
func TestOutgoingQuotaCountsWhatIsInFlight(t *testing.T) {
	dir := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dir, outgoingFolder), 0o700); err != nil {
		t.Fatal(err)
	}
	var releases []func()
	for range maxOutgoing / maxComposerUpload {
		release, err := reserveOutgoing(dir, maxComposerUpload)
		if err != nil {
			t.Fatal(err)
		}
		releases = append(releases, release)
	}
	if _, err := reserveOutgoing(dir, maxComposerUpload); err != errOutgoingFull {
		t.Fatalf("past the cap while others upload: %v", err)
	}
	for _, release := range releases {
		release()
	}
	// Small uploads in flight count as files too.
	releases = nil
	for range maxOutgoingFiles {
		release, err := reserveOutgoing(dir, 0)
		if err != nil {
			t.Fatal(err)
		}
		releases = append(releases, release)
	}
	if _, err := reserveOutgoing(dir, 0); err != errOutgoingFull {
		t.Fatalf("past the file count in flight: %v", err)
	}
	for _, release := range releases {
		release()
	}
	for i := range maxOutgoingFiles {
		if err := os.WriteFile(filepath.Join(dir, outgoingFolder, strings.Repeat("e", 1)+string(rune('a'+i%26))+strings.Repeat("0", i/26+1)), nil, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := reserveOutgoing(dir, 0); err != errOutgoingFull {
		t.Fatalf("past the file count: %v", err)
	}
}

func TestDecryptedFilesAreNotStaged(t *testing.T) {
	profile := t.TempDir()
	if err := os.MkdirAll(filepath.Join(profile, workerFolder, "secure-media", "mail"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(profile, workerFolder, "secure-media", "mail", "1.txt"), []byte("secret"), 0o600); err != nil {
		t.Fatal(err)
	}
	params, _ := json.Marshal(map[string]any{"key": "e2ee/mail/1.txt"})
	if _, err := composerAnswers["composer.stageAttachment"](profile, params); err == nil {
		t.Fatal("staged a decrypted file")
	}
	if n := fileCount(t, filepath.Join(profile, outgoingFolder)); n != 0 {
		t.Fatalf("%d files staged", n)
	}
}

// A path is refused whatever else the request holds, before any worker sees it.
func TestAttachmentPathsAreRefused(t *testing.T) {
	g := newGateway(t, "/nonexistent")
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	for _, attachment := range []map[string]any{
		{"filename": "k", "path": "/etc/passwd"},
		{"filename": "k", "path": "/etc/passwd", "key": 123},
	} {
		for _, method := range []string{"mail.send", "mail.saveDraft"} {
			status, out := g.callWith(client, method, map[string]any{"attachments": []any{attachment}})
			if status != http.StatusUnprocessableEntity || !strings.Contains(string(out["error"]), "can't be read here") {
				t.Errorf("%s %v: %d %s", method, attachment, status, out["error"])
			}
		}
	}
}

// Whatever spelling a request uses, reading its files takes a turn.
func TestAttachmentReadsTakeATurn(t *testing.T) {
	profile := t.TempDir()
	staged, err := stageOutgoing(profile, "a.txt", "text/plain", 5, strings.NewReader("hello"))
	if err != nil {
		t.Fatal(err)
	}
	for _, request := range []string{
		`{"attachments":[{"key":1},{"key":"` + staged.Key + `"}]}`,
		`{"attachments":[{"key":"` + staged.Key + `","Key":""}]}`,
		`{"attachments":[{"key":"` + staged.Key + `"}],"Attachments":[]}`,
	} {
		took := false
		_, release, err := withAttachmentData(profile, json.RawMessage(request), func() (func(), error) {
			took = true
			return func() {}, nil
		})
		release()
		if err != nil || !took {
			t.Errorf("%s: read without a turn (%v)", request, err)
		}
	}
	// No turn, no reading.
	if _, _, err := withAttachmentData(profile, json.RawMessage(`{"attachments":[{"key":"`+staged.Key+`"}]}`), func() (func(), error) {
		return nil, errSendBusy
	}); err != errSendBusy {
		t.Fatalf("without a turn: %v", err)
	}
}

// A worker writes its cache folder, and could put a link to elsewhere where
// the outgoing folder or the mail cache is: the gateway then neither reads,
// writes nor prunes there.
func TestCacheLinksLeadNowhere(t *testing.T) {
	profile, elsewhere := t.TempDir(), t.TempDir()
	secret := filepath.Join(elsewhere, "secret.txt")
	old := time.Now().Add(-2 * outgoingTTL)
	if err := os.WriteFile(secret, []byte("not yours"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(secret, old, old); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(profile, workerFolder), 0o700); err != nil {
		t.Fatal(err)
	}
	for _, folder := range []string{outgoingFolder, "worker/media", "worker/secure-media"} {
		if err := os.Symlink(elsewhere, filepath.Join(profile, folder)); err != nil {
			t.Fatal(err)
		}
	}
	for _, key := range []string{"secret.txt", secureMediaPrefix + "secret.txt", outgoingMediaPrefix + "secret.txt"} {
		if f, err := openMedia(profile, key); err == nil {
			_ = f.Close()
			t.Errorf("%s read through a link", key)
		}
	}
	// Nor from one of the cache's folders into another: the mail cache's
	// keys never reach the decrypted files.
	inside := t.TempDir()
	for _, folder := range []string{"worker/media", "worker/secure-media"} {
		if err := os.MkdirAll(filepath.Join(inside, folder), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(inside, workerFolder, "secure-media", "plain.txt"), []byte("decrypted"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("../secure-media/plain.txt", filepath.Join(inside, workerFolder, "media", "plain.txt")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("worker/secure-media", filepath.Join(inside, outgoingFolder)); err != nil {
		t.Fatal(err)
	}
	for _, key := range []string{"plain.txt", outgoingMediaPrefix + "plain.txt"} {
		if f, err := openMedia(inside, key); err == nil {
			_ = f.Close()
			t.Errorf("%s reached the decrypted files", key)
		}
	}
	// Through outgoing linked to the decrypted files, nothing is staged,
	// pruned or released there.
	if _, err := stageOutgoing(inside, "a.txt", "text/plain", 5, strings.NewReader("hello")); err == nil {
		t.Error("staged into the decrypted files")
	}
	pruneOutgoing(inside, time.Now().Add(time.Hour))
	if _, err := composerAnswers["composer.releaseFiles"](inside, []byte(`{"keys":["`+outgoingMediaPrefix+`plain.txt"]}`)); err != nil {
		t.Fatal(err)
	}
	if entries, _ := os.ReadDir(filepath.Join(inside, workerFolder, "secure-media")); len(entries) != 1 {
		t.Errorf("the decrypted files are now %v", entries)
	}
	if f, err := openMedia(inside, secureMediaPrefix+"plain.txt"); err != nil {
		t.Errorf("its own key: %v", err)
	} else {
		_ = f.Close()
	}
	if _, err := stageOutgoing(profile, "a.txt", "text/plain", 5, strings.NewReader("hello")); err == nil {
		t.Error("staged through a link")
	}
	pruneOutgoing(profile, time.Now())
	if _, err := composerAnswers["composer.releaseFiles"](profile, []byte(`{"keys":["`+outgoingMediaPrefix+`secret.txt"]}`)); err != nil {
		t.Fatal(err)
	}
	entries, _ := os.ReadDir(elsewhere)
	if len(entries) != 1 || entries[0].Name() != "secret.txt" {
		t.Errorf("elsewhere now holds %v", entries)
	}
}

// A FIFO the worker leaves where a folder or file is waits for no writer:
// the gateway refuses it at once, quota lock and all.
func TestCacheFIFOsDontStall(t *testing.T) {
	profile := t.TempDir()
	if err := syscall.Mkfifo(filepath.Join(profile, outgoingFolder), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(profile, workerFolder, "media"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := syscall.Mkfifo(filepath.Join(profile, workerFolder, "media", "pipe"), 0o600); err != nil {
		t.Fatal(err)
	}
	done := make(chan struct{})
	go func() {
		defer close(done)
		if used, files := pruneOutgoing(profile, time.Now()); used != 0 || files != 0 {
			t.Errorf("pruned a FIFO: %d %d", used, files)
		}
		if _, err := reserveOutgoing(profile, 1); err != nil {
			t.Error(err)
		}
		if f, err := openMedia(profile, "pipe"); err == nil {
			_ = f.Close()
			t.Error("opened a FIFO as a file")
		}
	}()
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		t.Fatal("stalled on a FIFO")
	}
}
