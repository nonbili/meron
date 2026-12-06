package meron

import (
	"bytes"
	"context"
	"errors"
	"io"
	"mime/multipart"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/wailsapp/wails/v3/pkg/application"

	wailsRuntime "meron/internal/desktopruntime"
)

type recordedEvent struct {
	name string
	data map[string]any
}

func newTestWebTransfers(t *testing.T) (*webTransferState, func() []recordedEvent) {
	t.Helper()
	root := t.TempDir()
	var mu sync.Mutex
	var events []recordedEvent
	s := newWebTransferState(func() string { return root }, func(name string, data any) {
		mu.Lock()
		defer mu.Unlock()
		events = append(events, recordedEvent{name, data.(map[string]any)})
	})
	// Every tab stays open unless a test closes it.
	s.connected = func(string) bool { return true }
	return s, func() []recordedEvent {
		mu.Lock()
		defer mu.Unlock()
		return append([]recordedEvent(nil), events...)
	}
}

// browserTab stands in for the window Wails puts in a call's context.
type browserTab string

func (b browserTab) ClientID() string { return string(b) }

// tabCall starts a command call from the given browser tab.
func tabCall(s *webTransferState, tab string) (context.Context, func(error)) {
	return s.callStarted(context.WithValue(context.Background(), application.WindowKey, browserTab(tab)))
}

func TestWebSaveFileIsOfferedOnceTheCallIsDone(t *testing.T) {
	s, events := newTestWebTransfers(t)
	ctx, done := tabCall(s, "tab-1")
	path, err := s.saveFile(ctx, wailsRuntime.SaveDialogOptions{DefaultFilename: "../report.ics"})
	if err != nil {
		t.Fatal(err)
	}
	if filepath.Base(path) != "report.ics" {
		t.Fatalf("path = %q, want a file named report.ics", path)
	}
	if err := os.WriteFile(path, []byte("BEGIN:VCALENDAR"), 0o600); err != nil {
		t.Fatal(err)
	}
	if got := events(); len(got) != 0 {
		t.Fatalf("offered before the call was done: %v", got)
	}
	done(nil)

	got := events()
	if len(got) != 1 || got[0].name != webDownloadEvent || got[0].data["name"] != "report.ics" ||
		got[0].data["client"] != "tab-1" {
		t.Fatalf("events = %v, want one download of report.ics for tab-1", got)
	}

	rec := httptest.NewRecorder()
	s.handler().ServeHTTP(rec, httptest.NewRequest(http.MethodGet, got[0].data["url"].(string), nil))
	if rec.Code != http.StatusOK || rec.Body.String() != "BEGIN:VCALENDAR" {
		t.Fatalf("download = %d %q", rec.Code, rec.Body.String())
	}
	if cd := rec.Header().Get("Content-Disposition"); cd != `attachment; filename=report.ics` {
		t.Fatalf("Content-Disposition = %q", cd)
	}
}

func TestWebSaveFileWaitsOnlyForItsOwnCall(t *testing.T) {
	s, events := newTestWebTransfers(t)
	_, slow := tabCall(s, "tab-1")
	ctx, own := tabCall(s, "tab-2")
	path, _ := s.saveFile(ctx, wailsRuntime.SaveDialogOptions{DefaultFilename: "a.txt"})
	_ = os.WriteFile(path, []byte("a"), 0o600)
	own(nil)
	if got := events(); len(got) != 1 || got[0].data["client"] != "tab-2" {
		t.Fatalf("events = %v, want one download for tab-2 while another call still runs", got)
	}
	slow(nil)
	if got := events(); len(got) != 1 {
		t.Fatalf("events = %v, want no more", got)
	}
}

func TestWebSaveFileOfFailedCallIsDropped(t *testing.T) {
	s, events := newTestWebTransfers(t)
	ctx, done := tabCall(s, "tab-1")
	path, _ := s.saveFile(ctx, wailsRuntime.SaveDialogOptions{DefaultFilename: "a.txt"})
	_ = os.WriteFile(path, []byte("half"), 0o600)
	done(errors.New("disk full"))
	if got := events(); len(got) != 0 {
		t.Fatalf("events = %v, want none", got)
	}
	if _, err := os.Stat(filepath.Dir(path)); !os.IsNotExist(err) {
		t.Fatalf("transfer folder left behind: %v", err)
	}
}

func TestWebSaveFileNeedsACall(t *testing.T) {
	s, _ := newTestWebTransfers(t)
	if _, err := s.saveFile(context.Background(), wailsRuntime.SaveDialogOptions{}); !errors.Is(err, errNoWebCall) {
		t.Fatalf("err = %v", err)
	}
}

func TestWebSaveFileNeverWrittenIsDropped(t *testing.T) {
	s, events := newTestWebTransfers(t)
	ctx, done := tabCall(s, "tab-1")
	path, _ := s.saveFile(ctx, wailsRuntime.SaveDialogOptions{DefaultFilename: "a.txt"})
	done(nil)
	if got := events(); len(got) != 0 {
		t.Fatalf("events = %v, want none", got)
	}
	if _, err := os.Stat(filepath.Dir(path)); !os.IsNotExist(err) {
		t.Fatalf("transfer folder left behind: %v", err)
	}
}

func TestWebDownloadUnknownTokenIsNotFound(t *testing.T) {
	s, _ := newTestWebTransfers(t)
	rec := httptest.NewRecorder()
	s.handler().ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/transfer/download/nope", nil))
	if rec.Code != http.StatusNotFound {
		t.Fatalf("code = %d", rec.Code)
	}
}

func TestWebDownloadIsDeletedOnceFetched(t *testing.T) {
	s, events := newTestWebTransfers(t)
	ctx, done := tabCall(s, "tab-1")
	path, _ := s.saveFile(ctx, wailsRuntime.SaveDialogOptions{DefaultFilename: "a.txt"})
	_ = os.WriteFile(path, []byte("a"), 0o600)
	done(nil)
	url := events()[0].data["url"].(string)

	partial := httptest.NewRequest(http.MethodGet, url, nil)
	partial.Header.Set("Range", "bytes=0-0")
	s.handler().ServeHTTP(httptest.NewRecorder(), partial)
	if _, err := os.Stat(path); err != nil {
		t.Fatalf("download deleted after a partial fetch: %v", err)
	}

	rec := httptest.NewRecorder()
	s.handler().ServeHTTP(rec, httptest.NewRequest(http.MethodGet, url, nil))
	if rec.Code != http.StatusOK || rec.Body.String() != "a" {
		t.Fatalf("download = %d %q", rec.Code, rec.Body.String())
	}
	if _, err := os.Stat(filepath.Dir(path)); !os.IsNotExist(err) {
		t.Fatalf("fetched download still on disk: %v", err)
	}
	rec = httptest.NewRecorder()
	s.handler().ServeHTTP(rec, httptest.NewRequest(http.MethodGet, url, nil))
	if rec.Code != http.StatusNotFound {
		t.Fatalf("second fetch code = %d", rec.Code)
	}
}

func uploadRequest(t *testing.T, url string, files map[string]string, cancel bool) *http.Request {
	t.Helper()
	var body bytes.Buffer
	w := multipart.NewWriter(&body)
	for name, content := range files {
		part, _ := w.CreateFormFile("file", name)
		_, _ = io.WriteString(part, content)
	}
	if cancel {
		_ = w.WriteField("cancel", "")
	}
	_ = w.Close()
	req := httptest.NewRequest(http.MethodPost, url, &body)
	req.Header.Set("Content-Type", w.FormDataContentType())
	return req
}

// pickAndAnswer starts a pick and answers it the way the browser would.
func pickAndAnswer(t *testing.T, s *webTransferState, events func() []recordedEvent, answer func(url string) int) ([]string, int) {
	t.Helper()
	type result struct{ paths []string }
	out := make(chan result, 1)
	go func() {
		ctx, _ := tabCall(s, "tab-1")
		paths, err := s.pickFiles(ctx, "Restore backup", []wailsRuntime.FileFilter{{Pattern: "*.json"}}, false, true)
		if err != nil {
			t.Error(err)
		}
		out <- result{paths}
	}()
	before := len(events())
	var pick recordedEvent
	for deadline := time.Now().Add(2 * time.Second); ; {
		if got := events(); len(got) > before {
			pick = got[len(got)-1]
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("no pick event")
		}
		time.Sleep(5 * time.Millisecond)
	}
	if pick.name != webPickEvent || pick.data["accept"] != ".json" || pick.data["multiple"] != true {
		t.Fatalf("pick event = %v", pick)
	}
	code := answer(pick.data["url"].(string))
	return (<-out).paths, code
}

func TestWebPickFilesReceivesUploads(t *testing.T) {
	s, events := newTestWebTransfers(t)
	paths, code := pickAndAnswer(t, s, events, func(url string) int {
		rec := httptest.NewRecorder()
		s.handler().ServeHTTP(rec, uploadRequest(t, url, map[string]string{"../backup.json": "{}"}, false))
		return rec.Code
	})
	if code != http.StatusNoContent {
		t.Fatalf("upload code = %d", code)
	}
	if len(paths) != 1 || filepath.Base(paths[0]) != "backup.json" {
		t.Fatalf("paths = %v", paths)
	}
	if data, _ := os.ReadFile(paths[0]); string(data) != "{}" {
		t.Fatalf("content = %q", data)
	}
}

func TestWebPickFilesCancelled(t *testing.T) {
	s, events := newTestWebTransfers(t)
	paths, code := pickAndAnswer(t, s, events, func(url string) int {
		rec := httptest.NewRecorder()
		s.handler().ServeHTTP(rec, uploadRequest(t, url, nil, true))
		return rec.Code
	})
	if code != http.StatusNoContent || paths != nil {
		t.Fatalf("code = %d, paths = %v", code, paths)
	}
	if entries, _ := os.ReadDir(s.root()); len(entries) != 0 {
		t.Fatalf("cancelled pick left %d folders", len(entries))
	}
}

func TestWebPickKeepsUploadsUntilNextPick(t *testing.T) {
	s, events := newTestWebTransfers(t)
	upload := func(content string) func(string) int {
		return func(url string) int {
			rec := httptest.NewRecorder()
			s.handler().ServeHTTP(rec, uploadRequest(t, url, map[string]string{"backup.json": content}, false))
			return rec.Code
		}
	}
	first, _ := pickAndAnswer(t, s, events, upload("1"))
	if _, err := os.Stat(first[0]); err != nil {
		t.Fatalf("uploaded file gone before the next pick: %v", err)
	}
	second, _ := pickAndAnswer(t, s, events, upload("2"))
	if _, err := os.Stat(first[0]); !os.IsNotExist(err) {
		t.Fatalf("earlier upload still on disk: %v", err)
	}
	if data, _ := os.ReadFile(second[0]); string(data) != "2" {
		t.Fatalf("content = %q", data)
	}
}

func TestWebPickEndsEarlierPickStillWaiting(t *testing.T) {
	s, events := newTestWebTransfers(t)
	earlier := make(chan []string, 1)
	go func() {
		ctx, _ := tabCall(s, "tab-1")
		paths, _ := s.pickFiles(ctx, "First", nil, false, false)
		earlier <- paths
	}()
	for deadline := time.Now().Add(2 * time.Second); len(events()) == 0; time.Sleep(5 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatal("no pick event")
		}
	}
	later, _ := pickAndAnswer(t, s, events, func(url string) int {
		select {
		case paths := <-earlier:
			if paths != nil {
				t.Errorf("earlier pick got %v, want cancelled", paths)
			}
		case <-time.After(2 * time.Second):
			t.Error("earlier pick still waiting")
		}
		rec := httptest.NewRecorder()
		s.handler().ServeHTTP(rec, uploadRequest(t, url, map[string]string{"b.json": "{}"}, false))
		return rec.Code
	})
	if len(later) != 1 {
		t.Fatalf("later pick = %v", later)
	}
}

func TestWebUploadWithoutWaitingPickIsNotFound(t *testing.T) {
	s, _ := newTestWebTransfers(t)
	rec := httptest.NewRecorder()
	s.handler().ServeHTTP(rec, uploadRequest(t, "/transfer/upload/nope", map[string]string{"a": "a"}, false))
	if rec.Code != http.StatusNotFound {
		t.Fatalf("code = %d", rec.Code)
	}
}

func TestWebAccept(t *testing.T) {
	cases := []struct {
		filters []wailsRuntime.FileFilter
		want    string
	}{
		{nil, ""},
		{[]wailsRuntime.FileFilter{{Pattern: "*.png;*.jpg"}}, ".png,.jpg"},
		{[]wailsRuntime.FileFilter{{Pattern: "*.ics"}, {Pattern: "*.*"}}, ""},
	}
	for _, c := range cases {
		if got := webAccept(c.filters); got != c.want {
			t.Errorf("webAccept(%v) = %q, want %q", c.filters, got, c.want)
		}
	}
}

func waitForEvents(t *testing.T, events func() []recordedEvent, n int) []recordedEvent {
	t.Helper()
	for deadline := time.Now().Add(2 * time.Second); ; time.Sleep(5 * time.Millisecond) {
		if got := events(); len(got) >= n {
			return got
		}
		if time.Now().After(deadline) {
			t.Fatalf("want %d events, have %v", n, events())
		}
	}
}

func TestWebPickIsForItsTabAndLeavesOtherTabsWaiting(t *testing.T) {
	s, events := newTestWebTransfers(t)
	first := make(chan []string, 1)
	go func() {
		ctx, _ := tabCall(s, "tab-1")
		paths, _ := s.pickFiles(ctx, "First", nil, false, false)
		first <- paths
	}()
	waitForEvents(t, events, 1)
	go func() {
		ctx, _ := tabCall(s, "tab-2")
		_, _ = s.pickFiles(ctx, "Second", nil, false, false)
	}()
	got := waitForEvents(t, events, 2)
	if got[0].data["client"] != "tab-1" || got[1].data["client"] != "tab-2" {
		t.Fatalf("events = %v", got)
	}
	select {
	case paths := <-first:
		t.Fatalf("another tab's pick ended this one: %v", paths)
	case <-time.After(50 * time.Millisecond):
	}
	rec := httptest.NewRecorder()
	s.handler().ServeHTTP(rec, uploadRequest(t, got[0].data["url"].(string), map[string]string{"a.json": "{}"}, false))
	if paths := <-first; rec.Code != http.StatusNoContent || len(paths) != 1 {
		t.Fatalf("code = %d, paths = %v", rec.Code, paths)
	}
}

func TestWebSinglePickTakesOneFile(t *testing.T) {
	s, events := newTestWebTransfers(t)
	result := make(chan []string, 1)
	go func() {
		ctx, _ := tabCall(s, "tab-1")
		paths, _ := s.pickFiles(ctx, "One", nil, false, false)
		result <- paths
	}()
	url := waitForEvents(t, events, 1)[0].data["url"].(string)
	rec := httptest.NewRecorder()
	s.handler().ServeHTTP(rec, uploadRequest(t, url, map[string]string{"a.json": "{}", "b.json": "{}"}, false))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("code = %d", rec.Code)
	}
	assertPickCancelled(t, s, result)
}

// assertPickCancelled waits for a pick to end with no files and checks it
// left nothing on disk.
func assertPickCancelled(t *testing.T, s *webTransferState, result chan []string) {
	t.Helper()
	select {
	case paths := <-result:
		if paths != nil {
			t.Fatalf("paths = %v, want cancelled", paths)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("pick still waiting")
	}
	if entries, _ := os.ReadDir(s.root()); len(entries) != 0 {
		t.Fatalf("ended pick left %d folders", len(entries))
	}
}

func TestWebFailedUploadEndsThePick(t *testing.T) {
	s, events := newTestWebTransfers(t)
	result := make(chan []string, 1)
	go func() {
		ctx, _ := tabCall(s, "tab-1")
		paths, _ := s.pickFiles(ctx, "Restore backup", nil, false, true)
		result <- paths
	}()
	url := waitForEvents(t, events, 1)[0].data["url"].(string)
	// A part that is cut off halfway through.
	req := uploadRequest(t, url, map[string]string{"a.json": strings.Repeat("x", 1000)}, false)
	body, _ := io.ReadAll(req.Body)
	req.Body = io.NopCloser(bytes.NewReader(body[:len(body)/2]))
	rec := httptest.NewRecorder()
	s.handler().ServeHTTP(rec, req)
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("code = %d", rec.Code)
	}
	assertPickCancelled(t, s, result)
}

func TestWebPickEndsWhenItsTabCloses(t *testing.T) {
	s, events := newTestWebTransfers(t)
	s.tabCheck = 5 * time.Millisecond
	var open sync.Map
	open.Store("tab-1", true)
	s.connected = func(client string) bool { _, ok := open.Load(client); return ok }
	result := make(chan []string, 1)
	go func() {
		ctx, _ := tabCall(s, "tab-1")
		paths, _ := s.pickFiles(ctx, "Restore backup", nil, false, false)
		result <- paths
	}()
	waitForEvents(t, events, 1)
	select {
	case paths := <-result:
		t.Fatalf("pick of an open tab ended: %v", paths)
	case <-time.After(50 * time.Millisecond):
	}
	open.Delete("tab-1")
	assertPickCancelled(t, s, result)
}

func TestWebPickNeedsATab(t *testing.T) {
	s, events := newTestWebTransfers(t)
	if _, err := s.pickFiles(context.Background(), "Restore backup", nil, false, false); !errors.Is(err, errNoWebTab) {
		t.Fatalf("err = %v", err)
	}
	if got := events(); len(got) != 0 {
		t.Fatalf("events = %v, want none", got)
	}
}

func TestWebClosedTabsFilesAreDroppedWhenTheNextCallStarts(t *testing.T) {
	s, events := newTestWebTransfers(t)
	open := map[string]bool{"tab-1": true, "tab-2": true}
	var mu sync.Mutex
	s.connected = func(client string) bool { mu.Lock(); defer mu.Unlock(); return open[client] }

	// tab-1 is offered a download it never fetches, and keeps an upload.
	ctx, done := tabCall(s, "tab-1")
	saved, _ := s.saveFile(ctx, wailsRuntime.SaveDialogOptions{DefaultFilename: "a.txt"})
	_ = os.WriteFile(saved, []byte("a"), 0o600)
	done(nil)
	uploaded, _ := pickAndAnswer(t, s, events, func(url string) int {
		rec := httptest.NewRecorder()
		s.handler().ServeHTTP(rec, uploadRequest(t, url, map[string]string{"b.json": "{}"}, false))
		return rec.Code
	})
	// tab-2 is offered one too, which it hasn't fetched yet.
	ctx, done = tabCall(s, "tab-2")
	other, _ := s.saveFile(ctx, wailsRuntime.SaveDialogOptions{DefaultFilename: "c.txt"})
	_ = os.WriteFile(other, []byte("c"), 0o600)
	done(nil)

	mu.Lock()
	delete(open, "tab-1")
	mu.Unlock()
	_, done = tabCall(s, "tab-2")
	done(nil)
	for _, path := range []string{saved, uploaded[0]} {
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Fatalf("%s of the closed tab still on disk: %v", path, err)
		}
	}
	if _, err := os.Stat(other); err != nil {
		t.Fatalf("open tab's download gone: %v", err)
	}
}

func TestWebUploadAfterPickEndedIsTurnedAway(t *testing.T) {
	s, events := newTestWebTransfers(t)
	tab, _ := tabCall(s, "tab-1")
	ctx, cancel := context.WithCancel(tab)
	done := make(chan struct{})
	go func() {
		_, _ = s.pickFiles(ctx, "Gone", nil, false, false)
		close(done)
	}()
	url := waitForEvents(t, events, 1)[0].data["url"].(string)
	s.mu.Lock()
	pick := s.picks[strings.TrimPrefix(url, webTransferPath+"upload/")]
	s.mu.Unlock()
	cancel()
	<-done
	// What a request already past the lookup finds: the pick, closed.
	s.mu.Lock()
	s.picks["late"] = pick
	s.mu.Unlock()
	rec := httptest.NewRecorder()
	s.handler().ServeHTTP(rec, uploadRequest(t, webTransferPath+"upload/late", map[string]string{"a.json": "{}"}, false))
	if rec.Code != http.StatusGone {
		t.Fatalf("code = %d", rec.Code)
	}
	if _, err := os.Stat(pick.dir); !os.IsNotExist(err) {
		t.Fatalf("upload landed in the ended pick's folder: %v", err)
	}
}

func TestWebEmlExportSavesThroughTheBrowser(t *testing.T) {
	if !serverMode {
		t.Skip("the desktop app shows a native save dialog")
	}
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	a, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"uids": []any{float64(7), float64(8)}}},
		sidecarResponsePlan{Result: map[string]any{"saved": []any{}}},
	)
	ctx, done := webTransfers.callStarted(context.WithValue(context.Background(), application.WindowKey, browserTab("tab-1")))
	_, err := a.exportEml(ctx, map[string]any{"account_id": "acc", "folder_id": "INBOX", "name": "Inbox"})
	done(err)
	if errors.Is(err, errNoWebCall) {
		t.Fatal("the save dialog lost the call's browser tab")
	}
	if len(writer.calls) != 2 || writer.calls[1].Method != "messages.saveRawBatch" {
		t.Fatalf("sidecar calls = %v, want the export to get past the save dialog", writer.calls)
	}
}

func TestWebSaveFileStaysInItsFolder(t *testing.T) {
	s, _ := newTestWebTransfers(t)
	ctx, done := tabCall(s, "tab-1")
	defer done(nil)
	for _, name := range []string{"..", "a/..", " .. "} {
		path, err := s.saveFile(ctx, wailsRuntime.SaveDialogOptions{DefaultFilename: name})
		if err != nil {
			t.Fatal(err)
		}
		if dir := filepath.Dir(filepath.Dir(path)); dir != s.root() {
			t.Fatalf("%q saves to %q, outside a transfer folder of %q", name, path, s.root())
		}
	}
}

func TestWebFilesNeedATab(t *testing.T) {
	s, events := newTestWebTransfers(t)
	ctx, done := s.callStarted(context.Background())
	defer done(nil)
	if _, err := s.saveFile(ctx, wailsRuntime.SaveDialogOptions{DefaultFilename: "a.txt"}); !errors.Is(err, errNoWebTab) {
		t.Fatalf("saveFile err = %v", err)
	}
	if err := s.offerFile(ctx, filepath.Join(t.TempDir(), "a.txt")); !errors.Is(err, errNoWebTab) {
		t.Fatalf("offerFile err = %v", err)
	}
	if got := events(); len(got) != 0 {
		t.Fatalf("events = %v, want none", got)
	}
}

func TestWebPickIsAnsweredByOneRequest(t *testing.T) {
	s, events := newTestWebTransfers(t)
	result := make(chan []string, 1)
	go func() {
		ctx, _ := tabCall(s, "tab-1")
		paths, _ := s.pickFiles(ctx, "Restore backup", nil, false, false)
		result <- paths
	}()
	url := waitForEvents(t, events, 1)[0].data["url"].(string)
	// The first request is still streaming its file when a second arrives.
	body, writer := io.Pipe()
	form := multipart.NewWriter(writer)
	first := httptest.NewRequest(http.MethodPost, url, body)
	first.Header.Set("Content-Type", form.FormDataContentType())
	firstDone := make(chan int, 1)
	go func() {
		rec := httptest.NewRecorder()
		s.handler().ServeHTTP(rec, first)
		firstDone <- rec.Code
	}()
	part, _ := form.CreateFormFile("file", "a.json")
	_, _ = io.WriteString(part, "{")

	rec := httptest.NewRecorder()
	s.handler().ServeHTTP(rec, uploadRequest(t, url, map[string]string{"a.json": "{}"}, false))
	if rec.Code != http.StatusConflict {
		t.Fatalf("second request code = %d", rec.Code)
	}
	_, _ = io.WriteString(part, "}")
	_ = form.Close()
	_ = writer.Close()
	if code := <-firstDone; code != http.StatusNoContent {
		t.Fatalf("first request code = %d", code)
	}
	paths := <-result
	if data, err := os.ReadFile(paths[0]); err != nil || string(data) != "{}" {
		t.Fatalf("uploaded file = %q, %v", data, err)
	}
}
