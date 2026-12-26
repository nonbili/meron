package meron

import (
	"errors"
	"fmt"
	"io"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
)

// Files MCP clients attach to drafts. A tool call can't carry a file, and a
// path would be the client's own, which Meron can't always read (Flatpak). So
// create_upload hands out a one-time URL, the client sends the file's bytes
// there, and create_draft or update_draft names the upload. The URL is the
// only credential it takes, so the client's own need not reach a shell.
//
// The files wait in the system's temporary folder: one never used that
// outlives this run is cleaned up with the rest of it.

const (
	mcpUploadPrefix = "/mcp/uploads/"
	// One file, and all files waiting for a client or put in a draft at once.
	mcpUploadMaxBytes  = 50 << 20
	mcpUploadsMaxBytes = 64 << 20
	mcpMaxUploads      = 32
	mcpUploadTTL       = time.Hour
	// How long a file may take to arrive.
	mcpUploadTimeout = 10 * time.Minute
)

type mcpUpload struct {
	// client is the hash of the credential it was asked for with: replacing
	// that ends its uploads too.
	client string
	name   string
	// path is set once the file is there.
	path string
	// size of the file, or the room held for one arriving.
	size    int64
	expires time.Time
	// busy while the file arrives or a draft is saved with it.
	busy bool
}

type mcpUploads struct {
	mu   sync.Mutex
	byID map[string]*mcpUpload
}

type mcpUploadArgs struct {
	AccountID string `json:"account_id" jsonschema:"Account the draft is in"`
	Filename  string `json:"filename" jsonschema:"Name the attachment has in the message, with its extension, such as report.pdf"`
}

type mcpUploadError struct {
	status  int
	message string
}

func (e *mcpUploadError) Error() string { return e.message }

func (u *mcpUploads) create(client, filename string) (id string, expires time.Time, err error) {
	if strings.TrimSpace(filename) == "" || len(filename) > 255 || strings.ContainsAny(filename, "\r\n\x00") {
		return "", time.Time{}, errors.New("filename must be 1–255 bytes, without line breaks")
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	u.expireLocked()
	waiting := 0
	for _, upload := range u.byID {
		if upload.client == client {
			waiting++
		}
	}
	if waiting >= mcpMaxUploads {
		return "", time.Time{}, errors.New("too many uploads are waiting; use them in a draft first, or wait for them to expire")
	}
	if u.byID == nil {
		u.byID = map[string]*mcpUpload{}
	}
	id = uuid.NewString()
	upload := &mcpUpload{client: client, name: safeFilename(filename)}
	u.byID[id] = upload
	u.idleLocked(upload)
	return id, upload.expires, nil
}

// idleLocked starts the time an upload nothing is using has left. It starts
// anew after each use, so a file that arrived late can still be attached.
func (u *mcpUploads) idleLocked(upload *mcpUpload) {
	upload.busy = false
	upload.expires = time.Now().Add(mcpUploadTTL)
	time.AfterFunc(mcpUploadTTL+time.Second, func() {
		u.mu.Lock()
		defer u.mu.Unlock()
		u.expireLocked()
	})
}

func (u *mcpUploads) expireLocked() {
	for id, upload := range u.byID {
		if !upload.busy && time.Now().After(upload.expires) {
			u.dropLocked(id)
		}
	}
}

func (u *mcpUploads) dropLocked(id string) {
	if upload := u.byID[id]; upload != nil && upload.path != "" {
		_ = os.Remove(upload.path)
	}
	delete(u.byID, id)
}

// clear drops every file, when Meron quits.
func (u *mcpUploads) clear() {
	u.mu.Lock()
	defer u.mu.Unlock()
	for id := range u.byID {
		u.dropLocked(id)
	}
}

// client is whose upload id is, while it can still be used.
func (u *mcpUploads) client(id string) (string, bool) {
	u.mu.Lock()
	defer u.mu.Unlock()
	u.expireLocked()
	upload := u.byID[id]
	if upload == nil {
		return "", false
	}
	return upload.client, true
}

// receive writes the file for upload id, length bytes long (-1 when unknown).
// One that fails leaves the URL good for another try.
func (u *mcpUploads) receive(id string, length int64, from io.Reader) (size int64, err error) {
	u.mu.Lock()
	upload := u.byID[id]
	if upload == nil {
		u.mu.Unlock()
		return 0, &mcpUploadError{http.StatusNotFound, "Unknown or expired upload URL"}
	}
	if upload.busy || upload.path != "" {
		u.mu.Unlock()
		return 0, &mcpUploadError{http.StatusConflict, "This upload URL was already used; get another with create_upload"}
	}
	room := int64(mcpUploadsMaxBytes)
	for _, other := range u.byID {
		if other.client == upload.client {
			room -= other.size
		}
	}
	limit := min(int64(mcpUploadMaxBytes), room)
	if length > limit || limit <= 0 {
		u.mu.Unlock()
		return 0, mcpUploadTooLarge()
	}
	if length >= 0 {
		limit = length
	}
	upload.busy, upload.size = true, limit
	u.mu.Unlock()

	path, size, err := writeMCPUpload(from, limit)
	u.mu.Lock()
	defer u.mu.Unlock()
	u.idleLocked(upload)
	if u.byID[id] != upload {
		// Cleared meanwhile.
		if path != "" {
			_ = os.Remove(path)
		}
		return 0, &mcpUploadError{http.StatusNotFound, "Unknown or expired upload URL"}
	}
	upload.path, upload.size = path, size
	return size, err
}

func mcpUploadTooLarge() error {
	return &mcpUploadError{http.StatusRequestEntityTooLarge, fmt.Sprintf("The file is too large: at most %d MB each, and %d MB for all files waiting to be attached", mcpUploadMaxBytes>>20, mcpUploadsMaxBytes>>20)}
}

func writeMCPUpload(from io.Reader, limit int64) (path string, size int64, err error) {
	out, err := os.CreateTemp("", "meron-upload-*")
	if err != nil {
		return "", 0, err
	}
	size, err = io.Copy(out, io.LimitReader(from, limit+1))
	if closeErr := out.Close(); err == nil {
		err = closeErr
	}
	if err == nil && size > limit {
		err = mcpUploadTooLarge()
	}
	if err != nil {
		_ = os.Remove(out.Name())
		return "", 0, err
	}
	return out.Name(), size, nil
}

// take gives a draft being saved the files of client's uploads ids, as the
// core reads attachments. done says whether it was saved: then the uploads are
// used up, else they can be used again.
func (u *mcpUploads) take(client string, ids []string) (attachments []any, done func(saved bool), err error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	u.expireLocked()
	taken := []string{}
	release := func(saved bool) {
		for _, id := range taken {
			if upload := u.byID[id]; upload != nil {
				if saved {
					u.dropLocked(id)
				} else {
					u.idleLocked(upload)
				}
			}
		}
	}
	for _, id := range ids {
		upload := u.byID[id]
		switch {
		case upload == nil || upload.client != client:
			err = fmt.Errorf("unknown, used or expired upload %q; get another with create_upload", id)
		case upload.busy:
			err = fmt.Errorf("upload %q is still arriving, in use, or listed twice", id)
		case upload.path == "":
			err = fmt.Errorf("no file was sent to the upload_url of %q yet", id)
		}
		if err != nil {
			release(false)
			return nil, nil, err
		}
		upload.busy = true
		taken = append(taken, id)
		attachments = append(attachments, map[string]any{"filename": upload.name, "mime": mcpUploadType(upload), "path": upload.path})
	}
	return attachments, func(saved bool) {
		u.mu.Lock()
		defer u.mu.Unlock()
		release(saved)
	}, nil
}

func mcpUploadType(upload *mcpUpload) string {
	if named, _, err := mime.ParseMediaType(mime.TypeByExtension(filepath.Ext(upload.name))); err == nil {
		return named
	}
	if sniffed, _, err := mime.ParseMediaType(sniffContentType(upload.path)); err == nil {
		return sniffed
	}
	return "application/octet-stream"
}

func (s *mcpService) createUpload(a mcpUploadArgs, c mcpClient) (any, error) {
	if a.AccountID == "" || isRSSAccountID(a.AccountID) {
		return nil, errors.New("a mail account is required")
	}
	id, expires, err := s.uploads.create(c.TokenHash, a.Filename)
	if err != nil {
		return nil, err
	}
	s.mu.RLock()
	address := s.address()
	s.mu.RUnlock()
	return map[string]any{
		"upload_id": id, "upload_url": "http://" + address + mcpUploadPrefix + id, "method": http.MethodPut,
		"max_bytes": mcpUploadMaxBytes, "expires_at": expires.UTC().Format(time.RFC3339),
	}, nil
}

// serveUpload takes the file for a create_upload URL as the raw request body.
// The caller checked the Host and Origin.
func (s *mcpService) serveUpload(w http.ResponseWriter, r *http.Request) {
	id := strings.TrimPrefix(r.URL.Path, mcpUploadPrefix)
	client, ok := s.uploads.client(id)
	if ok {
		// Its client may have lost access since.
		s.mu.RLock()
		ok = false
		for _, c := range s.config.Clients {
			ok = ok || s.config.Enabled && c.TokenHash == client && c.Drafts
		}
		s.mu.RUnlock()
	}
	if !ok {
		http.Error(w, "Unknown or expired upload URL", http.StatusNotFound)
		return
	}
	if r.Method != http.MethodPut && r.Method != http.MethodPost {
		w.Header().Set("Allow", "PUT, POST")
		http.Error(w, "Send the file with PUT", http.StatusMethodNotAllowed)
		return
	}
	if strings.HasPrefix(strings.ToLower(r.Header.Get("Content-Type")), "multipart/") {
		http.Error(w, "Send the file's bytes as the request body, not as a form: curl -T <file> <upload_url>", http.StatusUnsupportedMediaType)
		return
	}
	// The server's own deadlines are for tool calls.
	deadline := http.NewResponseController(w)
	_ = deadline.SetReadDeadline(time.Now().Add(mcpUploadTimeout))
	_ = deadline.SetWriteDeadline(time.Now().Add(mcpUploadTimeout + time.Minute))
	size, err := s.uploads.receive(id, r.ContentLength, r.Body)
	var refused *mcpUploadError
	switch {
	case errors.As(err, &refused):
		http.Error(w, refused.message, refused.status)
	case err != nil:
		http.Error(w, "The file could not be received; send it again", http.StatusBadRequest)
	default:
		w.Header().Set("Content-Type", "application/json")
		_, _ = fmt.Fprintf(w, "{\"ok\":true,\"upload_id\":%q,\"size\":%d}\n", id, size)
	}
}

// saveDraft saves the draft a describes as draftID, with the uploaded files it
// names. With keep, those of the saved draft it replaces stay before them.
func (s *mcpService) saveDraft(a mcpDraftArgs, c mcpClient, draftID string, keep bool) (any, error) {
	payload, err := s.mcpDraftPayload(a, draftID)
	if err != nil {
		return nil, err
	}
	files, done, err := s.uploads.take(c.TokenHash, a.Attachments)
	if err != nil {
		return nil, err
	}
	saved := false
	defer func() { done(saved) }()
	if len(files) > 0 {
		images, _ := payload["attachments"].([]any)
		payload["attachments"] = append(files, images...)
	}
	if keep {
		payload["keep_attachments"] = true
	}
	// Not the page's mail.saveDraft: that one takes files by key, and never a
	// path.
	if _, err := s.coreCall("mail.saveDraft", payload); err != nil {
		return nil, err
	}
	saved = true
	return map[string]any{"ok": true, "draft_id": draftID, "account_id": a.AccountID}, nil
}
