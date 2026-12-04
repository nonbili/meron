package meron

import (
	"context"
	"errors"
	"fmt"
	"io"
	"mime"
	"mime/multipart"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"

	"github.com/wailsapp/wails/v3/pkg/application"

	wailsRuntime "meron/internal/desktopruntime"
)

// The web version runs on a server, so the native file dialogs would open on
// the server's screen, if anywhere. Instead, a save dialog hands out a file in
// a private folder on the server; once the command that asked for it is done
// writing, the browser tab that ran the command is told to download it. An
// open dialog asks that tab to show its own file chooser and waits for the
// chosen files to be uploaded. Files travel as plain HTTP requests, streamed
// to and from disk. Nothing depends on a clock: a download is deleted once the
// browser has it, uploaded files once the tab's next pick replaces them, and
// whatever is left over when the server starts again.

const (
	webTransferPath = "/transfer/"
	// The most one upload may carry.
	webMaxUploadBytes = 2 << 30

	webDownloadEvent = "web.download"
	webPickEvent     = "web.pickFiles"
)

type webDownload struct {
	path    string
	name    string
	ownsDir bool // the folder holding path is the transfer's own, to delete with it
	offered bool
}

type webPick struct {
	dir      string
	client   string
	multiple bool
	closed   bool          // the command stopped waiting; set under the lock
	result   chan []string // nil when the browser cancelled
}

// webCall is one command call from a browser tab. Events are broadcast to
// every tab, so they name the tab they are for.
type webCall struct {
	client    string
	downloads []string // tokens of the files the call saves
}

type webCallKey struct{}

type webTransferState struct {
	mu        sync.Mutex
	root      func() string
	emit      func(name string, data any)
	downloads map[string]*webDownload
	picks     map[string]*webPick
	// Each tab's last uploaded files, kept until its next pick: a command
	// may need the same file again (a backup that turns out to need a
	// passphrase is read a second time).
	lastUpload map[string]string
}

var webTransfers = newWebTransferState(
	func() string { return filepath.Join(appCacheDir(), "web-transfer") },
	func(name string, data any) { wailsRuntime.EventsEmit(context.Background(), name, data) },
)

func newWebTransferState(root func() string, emit func(string, any)) *webTransferState {
	return &webTransferState{
		root: root, emit: emit,
		downloads:  map[string]*webDownload{},
		picks:      map[string]*webPick{},
		lastUpload: map[string]string{},
	}
}

// webClientOf names the browser tab a call came from: Wails puts the tab's
// window in the call's context.
func webClientOf(ctx context.Context) string {
	if call, ok := ctx.Value(webCallKey{}).(*webCall); ok {
		return call.client
	}
	if window, ok := ctx.Value(application.WindowKey).(interface{ ClientID() string }); ok {
		return window.ClientID()
	}
	return ""
}

// callStarted gives a command call a context that names it. The returned
// function ends the call: the files it saved are offered to its tab, unless
// the command failed, as a file it was writing may be cut short.
func (s *webTransferState) callStarted(ctx context.Context) (context.Context, func(err error)) {
	if ctx == nil {
		ctx = context.Background()
	}
	call := &webCall{client: webClientOf(ctx)}
	return context.WithValue(ctx, webCallKey{}, call), func(err error) {
		var ready []map[string]any
		s.mu.Lock()
		for _, token := range call.downloads {
			d := s.downloads[token]
			if d == nil {
				continue
			}
			if info, statErr := os.Stat(d.path); err != nil || statErr != nil || !info.Mode().IsRegular() {
				// Failed, cancelled, or nothing written.
				s.removeDownloadLocked(token)
				continue
			}
			d.offered = true
			ready = append(ready, downloadOffer(token, d.name, call.client))
		}
		s.mu.Unlock()
		for _, offer := range ready {
			s.emit(webDownloadEvent, offer)
		}
	}
}

func downloadOffer(token, name, client string) map[string]any {
	return map[string]any{"url": webTransferPath + "download/" + token, "name": name, "client": client}
}

func (s *webTransferState) removeDownloadLocked(token string) {
	d := s.downloads[token]
	delete(s.downloads, token)
	if d != nil && d.ownsDir {
		_ = os.RemoveAll(filepath.Dir(d.path))
	}
}

// newTransferDir makes a private folder for one transfer.
func (s *webTransferState) newTransferDir() (string, string, error) {
	token := randomBase64URL(18)
	dir := filepath.Join(s.root(), token)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", "", err
	}
	return token, dir, nil
}

// saveFile stands in for the save dialog: it returns where the command should
// write the file, which its tab downloads once the command is done.
func (s *webTransferState) saveFile(ctx context.Context, options wailsRuntime.SaveDialogOptions) (string, error) {
	call, ok := ctx.Value(webCallKey{}).(*webCall)
	if !ok {
		return "", errNoWebCall
	}
	token, dir, err := s.newTransferDir()
	if err != nil {
		return "", err
	}
	name := safeFilename(options.DefaultFilename)
	if options.DefaultFilename == "" {
		name = "download"
	}
	path := filepath.Join(dir, name)
	s.mu.Lock()
	s.downloads[token] = &webDownload{path: path, name: name, ownsDir: true}
	call.downloads = append(call.downloads, token)
	s.mu.Unlock()
	return path, nil
}

// offerFile lets the calling tab download a file that is already complete, in
// place of opening it with another app on the server.
func (s *webTransferState) offerFile(ctx context.Context, path string) {
	token := randomBase64URL(18)
	name := filepath.Base(path)
	s.mu.Lock()
	s.downloads[token] = &webDownload{path: path, name: name, offered: true}
	s.mu.Unlock()
	s.emit(webDownloadEvent, downloadOffer(token, name, webClientOf(ctx)))
}

// pickFiles stands in for the open dialog: the browser shows its file chooser
// and uploads the chosen files, whose paths on the server come back here. No
// paths and no error means the user cancelled. A tab shows one file chooser
// at a time, so a new pick ends one of the same tab still waiting, as
// cancelled.
func (s *webTransferState) pickFiles(ctx context.Context, title string, filters []wailsRuntime.FileFilter, imagesOnly, multiple bool) ([]string, error) {
	if ctx == nil {
		ctx = context.Background()
	}
	client := webClientOf(ctx)
	token, dir, err := s.newTransferDir()
	if err != nil {
		return nil, err
	}
	pick := &webPick{dir: dir, client: client, multiple: multiple, result: make(chan []string, 1)}
	s.mu.Lock()
	for _, earlier := range s.picks {
		if earlier.client != client {
			continue
		}
		select {
		case earlier.result <- nil:
		default:
		}
	}
	s.picks[token] = pick
	s.mu.Unlock()

	accept := webAccept(filters)
	if imagesOnly {
		accept = "image/*"
	}
	s.emit(webPickEvent, map[string]any{
		"url": webTransferPath + "upload/" + token, "title": title, "accept": accept, "multiple": multiple,
		"client": client,
	})

	var paths []string
	select {
	case paths = <-pick.result:
	case <-ctx.Done():
	}
	// From here on an upload still arriving is turned away, so nothing lands
	// in a folder after it is deleted.
	s.mu.Lock()
	defer s.mu.Unlock()
	pick.closed = true
	delete(s.picks, token)
	if len(paths) == 0 {
		_ = os.RemoveAll(dir)
		return nil, nil
	}
	if last := s.lastUpload[client]; last != "" {
		_ = os.RemoveAll(last)
	}
	s.lastUpload[client] = dir
	return paths, nil
}

// webAccept turns dialog filters ("*.png;*.jpg") into the browser's accept
// list (".png,.jpg"). A filter that matches everything accepts everything.
func webAccept(filters []wailsRuntime.FileFilter) string {
	var accept []string
	for _, filter := range filters {
		for _, pattern := range strings.Split(filter.Pattern, ";") {
			pattern = strings.TrimSpace(pattern)
			ext, ok := strings.CutPrefix(pattern, "*.")
			if !ok || ext == "" || ext == "*" {
				return ""
			}
			accept = append(accept, "."+ext)
		}
	}
	return strings.Join(accept, ",")
}

// cleanStaleTransfers deletes whatever a previous run left behind.
func (s *webTransferState) cleanStaleTransfers() {
	_ = os.RemoveAll(s.root())
}

func (s *webTransferState) handler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		rest := strings.TrimPrefix(r.URL.Path, webTransferPath)
		kind, token, _ := strings.Cut(rest, "/")
		switch {
		case kind == "download" && (r.Method == http.MethodGet || r.Method == http.MethodHead):
			s.serveDownload(w, r, token)
		case kind == "upload" && r.Method == http.MethodPost:
			s.receiveUpload(w, r, token)
		default:
			http.NotFound(w, r)
		}
	})
}

func (s *webTransferState) serveDownload(w http.ResponseWriter, r *http.Request, token string) {
	s.mu.Lock()
	d := s.downloads[token]
	s.mu.Unlock()
	if d == nil || !d.offered {
		http.NotFound(w, r)
		return
	}
	file, err := os.Open(d.path)
	if err != nil {
		http.NotFound(w, r)
		return
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil || !info.Mode().IsRegular() {
		http.NotFound(w, r)
		return
	}
	w.Header().Set("Content-Disposition", mime.FormatMediaType("attachment", map[string]string{"filename": d.name}))
	w.Header().Set("Content-Type", "application/octet-stream")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Cache-Control", "no-store")
	counted := &countingResponseWriter{ResponseWriter: w}
	http.ServeContent(counted, r, "", info.ModTime(), file)
	// Once the browser has the whole file, the server's copy has done its job.
	if r.Method == http.MethodGet && r.Header.Get("Range") == "" && counted.written == info.Size() {
		s.mu.Lock()
		if s.downloads[token] == d {
			s.removeDownloadLocked(token)
		}
		s.mu.Unlock()
	}
}

type countingResponseWriter struct {
	http.ResponseWriter
	written int64
}

func (w *countingResponseWriter) Write(p []byte) (int, error) {
	n, err := w.ResponseWriter.Write(p)
	w.written += int64(n)
	return n, err
}

// ReadFrom keeps the server's fast path of sending a file straight from disk.
func (w *countingResponseWriter) ReadFrom(r io.Reader) (int64, error) {
	n, err := io.Copy(w.ResponseWriter, r)
	w.written += n
	return n, err
}

// receiveUpload takes the files the browser picked for a waiting command, as
// multipart form parts named "file", or an empty "cancel" part. Each file is
// streamed to disk as it arrives.
func (s *webTransferState) receiveUpload(w http.ResponseWriter, r *http.Request, token string) {
	s.mu.Lock()
	pick := s.picks[token]
	s.mu.Unlock()
	if pick == nil {
		http.NotFound(w, r)
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, webMaxUploadBytes)
	reader, err := r.MultipartReader()
	if err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return
	}
	var paths []string
	cancelled := false
	for {
		part, err := reader.NextPart()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		switch part.FormName() {
		case "cancel":
			cancelled = true
		case "file":
			if len(paths) > 0 && !pick.multiple {
				http.Error(w, "one file only", http.StatusBadRequest)
				return
			}
			s.mu.Lock()
			closed := pick.closed
			s.mu.Unlock()
			if closed {
				http.Error(w, "no longer waiting", http.StatusGone)
				return
			}
			path, err := storeUploadedPart(pick.dir, len(paths), part)
			if err != nil {
				http.Error(w, err.Error(), http.StatusBadRequest)
				return
			}
			paths = append(paths, path)
		}
		_ = part.Close()
	}
	if cancelled {
		paths = nil
	} else if len(paths) == 0 {
		http.Error(w, "no files", http.StatusBadRequest)
		return
	}
	s.mu.Lock()
	closed := pick.closed
	answered := false
	if !closed {
		select {
		case pick.result <- paths:
			answered = true
		default:
		}
	}
	s.mu.Unlock()
	switch {
	case closed:
		// The command stopped waiting while the files arrived.
		_ = os.RemoveAll(pick.dir)
		http.Error(w, "no longer waiting", http.StatusGone)
	case answered:
		w.WriteHeader(http.StatusNoContent)
	default:
		http.Error(w, "already answered", http.StatusConflict)
	}
}

// storeUploadedPart writes one uploaded file into its own numbered folder, so
// files of the same name don't overwrite each other and each keeps its name.
func storeUploadedPart(dir string, index int, part *multipart.Part) (string, error) {
	name := "upload"
	if part.FileName() != "" {
		name = safeFilename(part.FileName())
	}
	fileDir := filepath.Join(dir, fmt.Sprint(index))
	if err := os.MkdirAll(fileDir, 0o700); err != nil {
		return "", err
	}
	path := filepath.Join(fileDir, name)
	out, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return "", err
	}
	if _, err := io.Copy(out, part); err != nil {
		_ = out.Close()
		return "", err
	}
	return path, out.Close()
}

// The dialog functions below replace the native ones in the web version.

func webOpenFileDialog(ctx context.Context, options wailsRuntime.OpenDialogOptions) (string, error) {
	paths, err := webTransfers.pickFiles(ctx, options.Title, options.Filters, false, false)
	if err != nil || len(paths) == 0 {
		return "", err
	}
	return paths[0], nil
}

func webSaveFileDialog(ctx context.Context, options wailsRuntime.SaveDialogOptions) (string, error) {
	return webTransfers.saveFile(ctx, options)
}

var errNoWebDirectoryChooser = errors.New("choosing a folder isn't available in the web version")

// errNoWebCall: a file was to be saved outside a command call from a tab,
// with no tab to hand it to.
var errNoWebCall = errors.New("saving a file isn't available here in the web version")
