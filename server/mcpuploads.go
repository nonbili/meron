package main

import (
	"errors"
	"io/fs"
	"log"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// Files MCP clients attach to drafts, as on desktop (desktop/mcp_uploads.go):
// create_upload hands out a one-time URL, the client sends the file's bytes
// there, and create_draft or update_draft names the upload. The files wait
// among the user's composer uploads (composer.go), within the same bounds.

const (
	mcpMaxUploads = 32
	mcpUploadTTL  = time.Hour
)

type mcpUpload struct {
	user, name string
	// session is that of the client it is for: replacing its credential ends
	// its uploads too.
	session string
	// key names the file among the user's uploads, once it is there.
	key     string
	expires time.Time
	// busy while the file arrives or a draft is saved with it.
	busy bool
}

// idle starts the time the upload has left with nothing using it. It starts
// anew after each use, so a file that arrived late can still be attached.
// Called with mcp.mu held.
func (u *mcpUpload) idle() {
	u.busy = false
	u.expires = time.Now().Add(mcpUploadTTL)
}

var errNoUpload = &userError{"unknown or expired upload URL"}

func (s *Server) releaseUpload(user, key string) {
	if key == "" {
		return
	}
	err := inCacheFolder(cacheDir(s.cfg.Cache, user), outgoingFolder, func(folder *os.Root) error {
		return folder.Remove(strings.TrimPrefix(key, outgoingMediaPrefix))
	})
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		log.Printf("mcp upload of %s: %v", shortUser(user), err)
	}
}

// expireUploads forgets uploads no draft used in time, and their files.
// Called with mcp.mu held.
func (s *Server) expireUploads() {
	for id, upload := range s.mcp.uploads {
		if !upload.busy && time.Now().After(upload.expires) {
			delete(s.mcp.uploads, id)
			s.releaseUpload(upload.user, upload.key)
		}
	}
}

// sweepUploads makes room for the user's other uploads once a client left
// its own unused.
func (s *Server) sweepUploads() {
	s.mcp.mu.Lock()
	defer s.mcp.mu.Unlock()
	s.expireUploads()
}

func (c *mcpCall) createUpload() (any, error) {
	name := c.args.Filename
	if strings.TrimSpace(name) == "" || len(name) > 255 || strings.ContainsAny(name, "\r\n\x00") {
		return nil, userErrorf("filename must be 1–255 bytes, without line breaks")
	}
	m := c.s.mcp
	m.mu.Lock()
	defer m.mu.Unlock()
	c.s.expireUploads()
	waiting := 0
	for _, upload := range m.uploads {
		if upload.user == c.session.User && upload.session == c.client.Session {
			waiting++
		}
	}
	if waiting >= mcpMaxUploads {
		return nil, userErrorf("too many uploads are waiting: use them in a draft first, or wait for them to expire")
	}
	id, upload := randomID(), &mcpUpload{user: c.session.User, session: c.client.Session, name: downloadName(name)}
	upload.idle()
	m.uploads[id] = upload
	return map[string]any{
		"upload_id": id, "upload_url": c.url + "/mcp/uploads/" + id, "method": http.MethodPut,
		"max_bytes": min(int64(maxComposerUpload), maxOutgoing), "expires_at": upload.expires.UTC().Format(time.RFC3339),
	}, nil
}

// beginUpload claims the upload id for a file about to arrive.
func (s *Server) beginUpload(id string) (*mcpUpload, int, error) {
	m := s.mcp
	m.mu.Lock()
	defer m.mu.Unlock()
	s.expireUploads()
	upload := m.uploads[id]
	if upload == nil {
		return nil, http.StatusNotFound, errNoUpload
	}
	// Its client may have lost access since.
	clients, err := m.clients(upload.user)
	if err != nil {
		log.Printf("mcp of %s: %v", shortUser(upload.user), err)
	}
	allowed := false
	for _, client := range clients {
		allowed = allowed || client.Session == upload.session && client.Drafts && m.sessions.stored(client.Session)
	}
	if !allowed {
		return nil, http.StatusNotFound, errNoUpload
	}
	if upload.busy || upload.key != "" {
		return nil, http.StatusConflict, userErrorf("this upload URL was already used: get another with create_upload")
	}
	upload.busy = true
	return upload, 0, nil
}

// mcpUploadEndpoint takes the file for a create_upload URL as the raw request
// body. The URL is all it asks for: the client's credential need not reach a
// shell. A file that fails to arrive leaves the URL good for another try.
func (s *Server) mcpUploadEndpoint(w http.ResponseWriter, r *http.Request) {
	if s.mcp == nil {
		http.NotFound(w, r)
		return
	}
	w.Header().Set("Cache-Control", "no-store")
	if len(r.Header.Values("Origin")) != 0 {
		apiError(w, http.StatusForbidden, "web pages aren't served here")
		return
	}
	if strings.HasPrefix(strings.ToLower(r.Header.Get("Content-Type")), "multipart/") {
		apiError(w, http.StatusUnsupportedMediaType, "send the file's bytes as the request body, not as a form: curl -T <file> <upload_url>")
		return
	}
	id := r.PathValue("id")
	upload, status, err := s.beginUpload(id)
	if err != nil {
		apiError(w, status, err.Error())
		return
	}
	key := ""
	defer func() {
		s.mcp.mu.Lock()
		upload.key = key
		upload.idle()
		s.mcp.mu.Unlock()
	}()
	done, ok := s.uploads.take(upload.user)
	if !ok {
		apiError(w, http.StatusTooManyRequests, "too many files arriving at once: wait for some to finish")
		return
	}
	defer done()
	limit := min(int64(maxComposerUpload), maxOutgoing)
	size := r.ContentLength
	if size < 0 {
		size = limit
	}
	tooLarge := func() {
		apiError(w, http.StatusRequestEntityTooLarge, userErrorf("the file is larger than %d MB", max(limit>>20, 1)).Error())
	}
	if size > limit {
		tooLarge()
		return
	}
	readBodyBefore(w, uploadTimeout)
	staged, err := stageOutgoing(cacheDir(s.cfg.Cache, upload.user), upload.name, "", size, http.MaxBytesReader(w, r.Body, limit))
	var over *http.MaxBytesError
	var refused *userError
	switch {
	case errors.As(err, &over):
		tooLarge()
	case errors.As(err, &refused):
		apiError(w, http.StatusRequestEntityTooLarge, refused.Error())
	case err != nil:
		log.Printf("mcp upload: %v", err)
		apiError(w, http.StatusBadRequest, "the file could not be received: send it again")
	default:
		key = staged.Key
		writeJSON(w, http.StatusOK, map[string]any{"ok": true, "upload_id": id, "size": staged.Size})
	}
}

// takeUploads gives a draft being saved the files the call names, by key. done
// says whether it was saved: then the uploads are used up, else they can be
// used again.
func (c *mcpCall) takeUploads() (attachments []any, done func(saved bool), err error) {
	m := c.s.mcp
	m.mu.Lock()
	defer m.mu.Unlock()
	c.s.expireUploads()
	taken := map[string]*mcpUpload{}
	release := func(saved bool) {
		for id, upload := range taken {
			upload.idle()
			if saved {
				delete(m.uploads, id)
				c.s.releaseUpload(upload.user, upload.key)
			}
		}
	}
	for _, id := range c.args.Attachments {
		upload := m.uploads[id]
		switch {
		case upload == nil || upload.user != c.session.User || upload.session != c.client.Session:
			err = userErrorf("unknown, used or expired upload %q: get another with create_upload", id)
		case upload.busy:
			err = userErrorf("upload %q is still arriving, in use, or listed twice", id)
		case upload.key == "":
			err = userErrorf("no file was sent to the upload_url of %q yet", id)
		}
		if err != nil {
			release(false)
			return nil, nil, err
		}
		upload.busy = true
		taken[id] = upload
		// Left empty, the type is told from the content (withAttachmentData).
		kind, _, _ := mime.ParseMediaType(mime.TypeByExtension(strings.ToLower(filepath.Ext(upload.name))))
		attachments = append(attachments, map[string]any{"filename": upload.name, "mime": kind, "key": upload.key})
	}
	return attachments, func(saved bool) {
		m.mu.Lock()
		defer m.mu.Unlock()
		release(saved)
	}, nil
}
