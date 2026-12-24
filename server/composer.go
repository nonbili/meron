package main

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"
)

// The composer's files: what a web user attaches is uploaded into their
// outgoing folder (users/<id>/outgoing) and from then on goes by key, as on
// desktop (desktop/composer_media.go). Sending hands the core the bytes: a
// worker reads no files by path for a browser.
const (
	// maxComposerUpload bounds one attached file.
	maxComposerUpload = 50 << 20
	// maxSendAttachments bounds the files one message or draft carries.
	maxSendAttachments = 64 << 20
	// maxOutgoingFiles bounds how many files the folder holds, and each file
	// counts as at least outgoingBlock bytes, so empty ones can't pile up.
	maxOutgoingFiles = 500
	outgoingBlock    = 4 << 10
	// outgoingTTL is how long an attached file is kept: a composer left open
	// longer attaches it again. Kept in the cache, which may be memory.
	outgoingTTL = 24 * time.Hour
	// uploadTimeout bounds the time an upload may take to arrive.
	uploadTimeout = 10 * time.Minute
)

// maxOutgoing bounds a user's outgoing folder: MERON_SERVER_MEDIA_CAP, as
// main sets it, since the folder is in the cache, which may be memory.
var maxOutgoing int64 = 100 << 20

// userError is an error whose message is the user's to read; any other is
// logged and reported without its details, which may name server paths.
type userError struct{ message string }

func (e *userError) Error() string { return e.message }

func userErrorf(format string, args ...any) error {
	return &userError{fmt.Sprintf(format, args...)}
}

// outgoingQuota counts, per user folder, the bytes and files uploads in
// progress have reserved, so concurrent ones can't each find room that only
// one has.
var outgoingQuota = struct {
	sync.Mutex
	reserved map[string]outgoingReservation
	// writing has the paths of the files being written: their reservation
	// counts them, and they aren't removed to make room (makeOutgoingRoom).
	writing map[string]bool
}{reserved: map[string]outgoingReservation{}, writing: map[string]bool{}}

type outgoingReservation struct {
	bytes int64
	files int
}

// reserveOutgoing makes room for one more file of size bytes in the outgoing
// folder of the user's cache folder dir, or fails if the folder is full;
// release gives the room back once the file is written (and counted on
// disk) or given up.
func reserveOutgoing(dir string, size int64) (release func(), err error) {
	size = max(size, outgoingBlock)
	outgoingQuota.Lock()
	defer outgoingQuota.Unlock()
	used, files := pruneOutgoing(dir, time.Now().Add(-outgoingTTL))
	held := outgoingQuota.reserved[dir]
	if files+held.files >= maxOutgoingFiles || used+held.bytes+size > maxOutgoing {
		return nil, errOutgoingFull
	}
	if !makeOutgoingRoom(dir, used+held.bytes, size) {
		return nil, errAllOutgoingFull
	}
	outgoingQuota.reserved[dir] = outgoingReservation{held.bytes + size, held.files + 1}
	return func() {
		outgoingQuota.Lock()
		defer outgoingQuota.Unlock()
		unreserveOutgoing(dir, size)
	}, nil
}

// unreserveOutgoing gives back the room reserveOutgoing made for a file of
// size bytes. Called with outgoingQuota held.
func unreserveOutgoing(dir string, size int64) {
	held := outgoingQuota.reserved[dir]
	held.bytes -= max(size, outgoingBlock)
	held.files--
	if held.files <= 0 {
		delete(outgoingQuota.reserved, dir)
	} else {
		outgoingQuota.reserved[dir] = held
	}
}

var errOutgoingFull = &userError{"too many attached files: remove some, or send what is attached"}

var errAllOutgoingFull = &userError{"the server has no room for more attached files right now: try again later"}

// outgoingFolder is the composer's folder, in the user's cache folder:
// reached through an os.Root at the cache folder, as the worker's is.
const outgoingFolder = "outgoing"

// inCache runs f on an os.Root at the user's cache folder profile, which
// only the gateway may replace: the worker's sandbox lets it write in
// workerFolder inside, not the folder itself.
func inCache(profile string, f func(*os.Root) error) error {
	root, err := os.OpenRoot(profile)
	if err != nil {
		return err
	}
	defer func() { _ = root.Close() }()
	return f(root)
}

// stagedFile is what the page knows a staged file by (StagedFile in
// composerMedia.ts).
type stagedFile struct {
	Key    string `json:"key"`
	Name   string `json:"name"`
	Mime   string `json:"mime"`
	Size   int64  `json:"size"`
	Digest string `json:"digest"`
}

// composerUpload takes a file the page holds as the raw request body and
// stages it in the user's outgoing folder.
func (s *Server) composerUpload(w http.ResponseWriter, r *http.Request) {
	if !fromApp(r) && (r.Header.Get("X-Meron-Upload") == "" || !sameOrigin(r)) {
		http.Error(w, "cross-site request refused", http.StatusForbidden)
		return
	}
	session, ok := s.session(r)
	if !ok {
		http.Error(w, "signed out", http.StatusUnauthorized)
		return
	}
	name := r.URL.Query().Get("name")
	contentType := r.Header.Get("Content-Type")
	if _, _, err := mime.ParseMediaType(contentType); err != nil {
		contentType = "application/octet-stream"
	}
	done, ok := s.uploads.take(session.User)
	if !ok {
		http.Error(w, "too many files arriving at once: wait for some to finish", http.StatusTooManyRequests)
		return
	}
	defer done()
	// No file is larger than the user's whole outgoing folder may be.
	limit := min(int64(maxComposerUpload), maxOutgoing)
	tooLargeMessage := fmt.Sprintf("%s is larger than %d MB", downloadName(name), max(limit>>20, 1))
	if r.ContentLength > limit {
		http.Error(w, tooLargeMessage, http.StatusRequestEntityTooLarge)
		return
	}
	// A stalled upload holds its reservation and a connection: not for long.
	_ = http.NewResponseController(w).SetReadDeadline(time.Now().Add(uploadTimeout))
	size := r.ContentLength
	if size < 0 {
		// Length unknown (chunked): room for the largest it may be.
		size = limit
	}
	profile := cacheDir(s.cfg.Cache, session.User)
	staged, err := stageOutgoing(profile, name, contentType, size, http.MaxBytesReader(w, r.Body, limit))
	var tooLarge *http.MaxBytesError
	var message *userError
	switch {
	case errors.As(err, &tooLarge):
		http.Error(w, tooLargeMessage, http.StatusRequestEntityTooLarge)
	case errors.As(err, &message):
		http.Error(w, message.Error(), http.StatusRequestEntityTooLarge)
	case err != nil:
		log.Printf("composer upload: %v", err)
		http.Error(w, "could not attach the file", http.StatusInternalServerError)
	default:
		writeJSON(w, http.StatusOK, staged)
	}
}

// stageOutgoing writes from, size bytes at most, into a new file of the
// outgoing folder, keeping the folder within its bounds.
// openOutgoing makes room for and creates a new file in the outgoing folder
// of the user's cache folder profile, while no cache sweep can remove the
// folder (cacheMu): once the file is there, the user is active and no sweep
// will.
func openOutgoing(profile, name string, size int64) (release func(), file string, out *os.File, err error) {
	cacheMu.RLock()
	defer cacheMu.RUnlock()
	if err := os.MkdirAll(profile, 0o700); err != nil {
		return nil, "", nil, err
	}
	if err := inCache(profile, func(root *os.Root) error { return root.MkdirAll(outgoingFolder, 0o700) }); err != nil {
		return nil, "", nil, err
	}
	release, err = reserveOutgoing(profile, size)
	if err != nil {
		return nil, "", nil, err
	}
	random := make([]byte, 16)
	if _, err := rand.Read(random); err != nil {
		release()
		return nil, "", nil, err
	}
	file = hex.EncodeToString(random) + storedExtension(name)
	path := filepath.Join(profile, outgoingFolder, file)
	outgoingQuota.Lock()
	outgoingQuota.writing[path] = true
	outgoingQuota.Unlock()
	// At once, so that the file is counted either as reserved or as there.
	release = func() {
		outgoingQuota.Lock()
		defer outgoingQuota.Unlock()
		delete(outgoingQuota.writing, path)
		unreserveOutgoing(profile, size)
	}
	err = inCacheFolder(profile, outgoingFolder, func(folder *os.Root) (err error) {
		out, err = folder.OpenFile(file, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
		return err
	})
	if err != nil {
		release()
		return nil, "", nil, err
	}
	return release, file, out, nil
}

func stageOutgoing(profile, name, contentType string, size int64, from io.Reader) (stagedFile, error) {
	release, file, out, err := openOutgoing(profile, name, size)
	if err != nil {
		return stagedFile{}, err
	}
	defer release()
	hash := sha256.New()
	written, err := io.Copy(io.MultiWriter(out, hash), io.LimitReader(from, size+1))
	if closeErr := out.Close(); err == nil {
		err = closeErr
	}
	if err == nil && written > size {
		// More than it said: the reservation doesn't cover it.
		err = errOutgoingFull
	}
	if err != nil {
		_ = inCacheFolder(profile, outgoingFolder, func(folder *os.Root) error { return folder.Remove(file) })
		return stagedFile{}, err
	}
	return stagedFile{
		Key:    outgoingMediaPrefix + file,
		Name:   downloadName(name),
		Mime:   contentType,
		Size:   written,
		Digest: hex.EncodeToString(hash.Sum(nil)),
	}, nil
}

// pruneOutgoing removes files staged before cutoff from the outgoing folder
// of the user's cache folder dir, and returns the room the rest take, each
// at least outgoingBlock, and how many there are; not those being written,
// which their reservation counts. Called with outgoingQuota held.
func pruneOutgoing(dir string, cutoff time.Time) (used int64, files int) {
	// A folder only (os.Root opens no FIFO, which would wait, holding
	// outgoingQuota for every user), and the outgoing folder itself.
	_ = inCacheFolder(dir, outgoingFolder, func(folder *os.Root) error {
		self, err := folder.Open(".")
		if err != nil {
			return err
		}
		names, err := self.Readdirnames(-1)
		_ = self.Close()
		if err != nil {
			return err
		}
		for _, name := range names {
			if outgoingQuota.writing[filepath.Join(dir, outgoingFolder, name)] {
				continue
			}
			info, err := folder.Lstat(name)
			if err != nil {
				continue
			}
			if info.Mode().IsRegular() && info.ModTime().Before(cutoff) {
				_ = folder.Remove(name)
				continue
			}
			used += max(info.Size(), outgoingBlock)
			files++
		}
		return nil
	})
	return used, files
}

// storedExtension is the extension a staged file keeps: lower-case letters
// and digits only, so its key goes into a /media/ URL as it is.
func storedExtension(name string) string {
	ext := strings.ToLower(filepath.Ext(downloadName(name)))
	if len(ext) < 2 || len(ext) > 16 {
		return ""
	}
	for _, r := range ext[1:] {
		if (r < 'a' || r > 'z') && (r < '0' || r > '9') {
			return ""
		}
	}
	return ext
}

// openMedia opens the user's file key, inside its folder only.
func openMedia(profile, key string) (*os.File, error) {
	root, rel, ok := mediaPath(profile, key)
	if !ok {
		return nil, fmt.Errorf("invalid file key")
	}
	f, err := openInCache(root, rel)
	if err != nil {
		return nil, err
	}
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() {
		_ = f.Close()
		return nil, fmt.Errorf("not a file")
	}
	return f, nil
}

// composerAnswers are the composer's file commands, which the gateway
// answers on the user's folder, as desktop's bridge does on its own.
var composerAnswers = map[string]func(profile string, params json.RawMessage) (any, error){
	// A received attachment (forwarded, or kept in a draft) staged under a
	// key of the composer's own, since the mail cache may drop it.
	"composer.stageAttachment": func(profile string, params json.RawMessage) (any, error) {
		var p struct{ Key, Filename string }
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, userErrorf("invalid request")
		}
		// A decrypted file lives only while the worker that decrypted it
		// runs: a staged copy would outlive it, in the clear.
		if strings.HasPrefix(p.Key, secureMediaPrefix) {
			return nil, userErrorf("an encrypted message's attachments can't be attached here")
		}
		f, err := openMedia(profile, p.Key)
		if err != nil {
			return nil, userErrorf("attachment is no longer available")
		}
		defer func() { _ = f.Close() }()
		info, err := f.Stat()
		if err != nil {
			return nil, err
		}
		if info.Size() > maxComposerUpload {
			return nil, userErrorf("attachment is larger than %d MB", maxComposerUpload>>20)
		}
		name := p.Filename
		if name == "" {
			name = filepath.Base(p.Key)
		}
		contentType := mime.TypeByExtension(strings.ToLower(filepath.Ext(name)))
		if contentType == "" {
			contentType = "application/octet-stream"
		}
		return stageOutgoing(profile, name, contentType, info.Size(), f)
	},
	"composer.attachmentDigest": func(profile string, params json.RawMessage) (any, error) {
		var p struct{ Key string }
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, userErrorf("invalid request")
		}
		f, err := openMedia(profile, p.Key)
		if err != nil {
			return nil, userErrorf("attachment is no longer available")
		}
		defer func() { _ = f.Close() }()
		hash := sha256.New()
		if _, err := io.Copy(hash, f); err != nil {
			return nil, err
		}
		return map[string]any{"digest": hex.EncodeToString(hash.Sum(nil))}, nil
	},
	// Files a composer let go of. Only staged ones go: the mail cache's are
	// the worker's.
	"composer.releaseFiles": func(profile string, params json.RawMessage) (any, error) {
		var p struct{ Keys []string }
		_ = json.Unmarshal(params, &p)
		for _, key := range p.Keys {
			if !strings.HasPrefix(key, outgoingMediaPrefix) {
				continue
			}
			if _, rel, ok := mediaPath(profile, key); ok && strings.Count(rel, "/") == 1 {
				folder, file, _ := strings.Cut(rel, "/")
				_ = inCacheFolder(profile, folder, func(folder *os.Root) error { return folder.Remove(file) })
			}
		}
		return map[string]any{"ok": true}, nil
	},
	// Each of the user's browsers keeps its own tabs, so none can tell what
	// the others still hold: files go by age instead (pruneOutgoing).
	"composer.claimFiles": func(string, json.RawMessage) (any, error) { return map[string]any{"ok": true}, nil },
	"composer.sweepFiles": func(string, json.RawMessage) (any, error) { return map[string]any{"removed": 0}, nil },
}

// withAttachmentData is a mail.send or mail.saveDraft request with each
// attachment the page names by key carrying its bytes instead, read from the
// user's folder. An image quoted from received mail whose cached copy went is
// left out, as on desktop; a file the user attached must not go missing
// unsaid. Paths are refused: the worker reads none for a browser.
//
// A request that names files reads them only once take has given it a turn
// (acquireAttachmentSend); the caller gives the turn back with release once
// the request is done with the bytes.
func withAttachmentData(profile string, params json.RawMessage, take func() (func(), error)) (_ json.RawMessage, release func(), err error) {
	release = func() {}
	var request map[string]json.RawMessage
	if err := json.Unmarshal(params, &request); err != nil {
		return nil, release, userErrorf("invalid request")
	}
	raw, ok := request["attachments"]
	if !ok || string(raw) == "null" {
		return params, release, nil
	}
	var attachments []map[string]any
	if err := json.Unmarshal(raw, &attachments); err != nil {
		return nil, release, userErrorf("attachments must be a list")
	}
	namesFiles := false
	for _, attachment := range attachments {
		filename, _ := attachment["filename"].(string)
		if path, present := attachment["path"]; present && path != nil && path != "" {
			return nil, release, userErrorf("attachment %q can't be read here", filename)
		}
		if key, _ := attachment["key"].(string); key != "" {
			namesFiles = true
		}
	}
	if !namesFiles {
		return params, release, nil
	}
	if release, err = take(); err != nil {
		return nil, func() {}, err
	}
	defer func() {
		if err != nil {
			release()
			release = func() {}
		}
	}()
	out := make([]map[string]any, 0, len(attachments))
	var total int64
	for _, attachment := range attachments {
		filename, _ := attachment["filename"].(string)
		key, _ := attachment["key"].(string)
		if key == "" {
			out = append(out, attachment)
			continue
		}
		data, readErr := readMedia(profile, key, maxSendAttachments-total)
		if errors.Is(readErr, errOutgoingFull) {
			return nil, release, userErrorf("attachments are larger than %d MB together", maxSendAttachments>>20)
		}
		if readErr != nil {
			inline, _ := attachment["inline_id"].(string)
			if inline != "" && !strings.HasPrefix(key, outgoingMediaPrefix) {
				continue
			}
			return nil, release, userErrorf("attachment %q is no longer available", filename)
		}
		total += int64(len(data))
		delete(attachment, "key")
		attachment["data"] = base64.StdEncoding.EncodeToString(data)
		if mime, _ := attachment["mime"].(string); mime == "" {
			attachment["mime"] = http.DetectContentType(data)
		}
		out = append(out, attachment)
	}
	encoded, err := json.Marshal(out)
	if err != nil {
		return nil, release, err
	}
	request["attachments"] = encoded
	params, err = json.Marshal(request)
	return params, release, err
}

// readMedia reads the user's file key, failing past limit bytes.
func readMedia(profile, key string, limit int64) ([]byte, error) {
	f, err := openMedia(profile, key)
	if err != nil {
		return nil, err
	}
	defer func() { _ = f.Close() }()
	data, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err != nil {
		return nil, err
	}
	if int64(len(data)) > limit {
		return nil, errOutgoingFull
	}
	return data, nil
}

// carriesAttachments are the commands whose attachments go by key.
var carriesAttachments = map[string]bool{
	"mail.send":        true,
	"mail.saveDraft":   true,
	"scheduled.create": true,
}

// attachmentSends bounds how many requests carrying files' bytes the gateway
// holds at once, each up to maxSendAttachments several times over (raw,
// base64, the worker's line): one per user, a few in all.
var attachmentSends = struct {
	all  chan struct{}
	mu   sync.Mutex
	busy map[string]bool
}{all: make(chan struct{}, 4), busy: map[string]bool{}}

var errSendBusy = &userError{"another message with attachments is still being sent: try again once it has gone"}

// acquireAttachmentSend takes a turn for user's request, waiting for one of
// the gateway's while ctx lasts; release gives it back.
func acquireAttachmentSend(ctx context.Context, user string) (release func(), err error) {
	attachmentSends.mu.Lock()
	if attachmentSends.busy[user] {
		attachmentSends.mu.Unlock()
		return nil, errSendBusy
	}
	attachmentSends.busy[user] = true
	attachmentSends.mu.Unlock()
	unbusy := func() {
		attachmentSends.mu.Lock()
		delete(attachmentSends.busy, user)
		attachmentSends.mu.Unlock()
	}
	select {
	case attachmentSends.all <- struct{}{}:
	case <-ctx.Done():
		unbusy()
		return nil, errBusy
	}
	return func() {
		<-attachmentSends.all
		unbusy()
	}, nil
}
