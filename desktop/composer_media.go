package meron

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"strings"

	"github.com/google/uuid"
)

// A file attached in the composer is copied into the composer's own folder
// once, and from then on only its key travels: the page shows it from
// /media/<key>, a draft kept in the browser's storage refers to it by key, and
// on sending Go hands meron-core the file's path. It never crosses the bridge
// as base64. Copying it right away also means it doesn't matter where the
// file came from, a Flatpak document portal path included.
//
// The folder (outgoingMediaDir) is not part of the cache "Clear cache"
// empties: the user's own files can't be fetched again. A file stays as long
// as the draft it belongs to (composer_files.go).
//
// Files from decrypted mail are copied within the secure folder instead, so
// their content never sits on disk unencrypted after Meron quits. A draft
// holding them is saved encrypted to Drafts, and comes back from there.

const (
	composerUploadPath = "/composer/upload"
	// Plain HTML forms can't set headers, so a form in a message can't post here.
	composerUploadHeader   = "X-Meron-Upload"
	maxComposerUploadBytes = 2 << 30
)

// stagedFile is what the page gets back for a staged file. The digest tells
// the page whether two staged files hold the same content.
func stagedFile(key, name, contentType string, written stagedContent) map[string]any {
	return map[string]any{"key": key, "name": name, "mime": contentType, "size": written.size, "digest": written.digest}
}

type stagedContent struct {
	size   int64
	digest string
}

// newComposerMediaKey names a file for the composer's folder, keeping its
// extension. Decrypted mail stays in the secure folder.
func newComposerMediaKey(name string, secure bool) (key, path string, err error) {
	root, prefix := outgoingMediaDir(), outgoingMediaPrefix
	if secure {
		root, prefix = secureMediaDir(), secureMediaPrefix
	}
	if err := os.MkdirAll(root, 0o700); err != nil {
		return "", "", fmt.Errorf("create media dir: %w", err)
	}
	name = uuid.New().String() + storedExtension(name)
	return prefix + name, filepath.Join(root, name), nil
}

// storedExtension is the extension a staged file keeps: lower case letters
// and digits only, so its key goes into a /media/ URL as it is. The name the
// user sees is kept apart.
func storedExtension(name string) string {
	ext := strings.ToLower(filepath.Ext(safeFilename(name)))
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

// stageComposerFile copies a file into the media folder. Its type is sniffed
// from the content, or with byExtension taken from its name where that tells.
func stageComposerFile(src, name string, byExtension bool) (map[string]any, error) {
	return stageComposerFileTo(src, name, byExtension, false)
}

func stageComposerFileTo(src, name string, byExtension, secure bool) (map[string]any, error) {
	in, err := os.Open(src)
	if err != nil {
		return nil, fmt.Errorf("read file: %w", err)
	}
	defer in.Close()
	info, err := in.Stat()
	if err != nil {
		return nil, fmt.Errorf("read file: %w", err)
	}
	if !info.Mode().IsRegular() {
		return nil, fmt.Errorf("read file: %s is not a regular file", filepath.Base(src))
	}
	head := make([]byte, 512)
	n, _ := io.ReadFull(in, head)
	contentType := http.DetectContentType(head[:n])
	if byExtension {
		if named, _, err := mime.ParseMediaType(mime.TypeByExtension(filepath.Ext(name))); err == nil {
			contentType = named
		}
	}
	if _, err := in.Seek(0, io.SeekStart); err != nil {
		return nil, fmt.Errorf("read file: %w", err)
	}
	key, dest, err := newComposerMediaKey(name, secure)
	if err != nil {
		return nil, err
	}
	written, err := writeComposerMedia(dest, in)
	if err != nil {
		return nil, err
	}
	return stagedFile(key, name, contentType, written), nil
}

func writeComposerMedia(dest string, from io.Reader) (stagedContent, error) {
	out, err := os.OpenFile(dest, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return stagedContent{}, fmt.Errorf("write media file: %w", err)
	}
	hash := sha256.New()
	size, err := io.Copy(io.MultiWriter(out, hash), from)
	if closeErr := out.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		_ = os.Remove(dest)
		return stagedContent{}, fmt.Errorf("write media file: %w", err)
	}
	return stagedContent{size: size, digest: hex.EncodeToString(hash.Sum(nil))}, nil
}

// sniffContentType tells a file's type from its first bytes.
func sniffContentType(path string) string {
	file, err := os.Open(path)
	if err != nil {
		return "application/octet-stream"
	}
	defer file.Close()
	head := make([]byte, 512)
	n, _ := io.ReadFull(file, head)
	return http.DetectContentType(head[:n])
}

// removeStagedFiles deletes files staged for a request that failed, before
// any draft could hold them.
func removeStagedFiles(files []any) {
	for _, file := range files {
		key, _ := file.(map[string]any)["key"].(string)
		if !isComposerFileKey(key) {
			continue
		}
		if path, err := mediaFilePath(key); err == nil {
			_ = os.Remove(path)
		}
	}
}

// stageAttachment (composer.stageAttachment) gives a received attachment,
// forwarded or kept in a draft, a key of the composer's own: the original
// belongs to the mail cache, which may replace or drop it. Reopening a draft
// that still holds the same file (`draft_id`) uses that one again.
func (a *App) stageAttachment(payload map[string]any) (any, error) {
	key, _ := payload["key"].(string)
	name, _ := payload["filename"].(string)
	draftID, _ := payload["draft_id"].(string)
	src, err := mediaFilePath(key)
	if err != nil {
		return nil, err
	}
	if name == "" {
		name = filepath.Base(src)
	}
	secure := strings.HasPrefix(key, secureMediaPrefix)
	if draftID != "" {
		if digest, err := fileDigest(src); err == nil {
			if held, size, ok := composerFiles.reuse(draftID, digest); ok && strings.HasPrefix(held, secureMediaPrefix) == secure {
				return stagedFile(held, name, sniffContentType(src), stagedContent{size: size, digest: digest}), nil
			}
		}
	}
	return stageComposerFileTo(src, name, false, secure)
}

// attachmentDigest (composer.attachmentDigest) tells the page what a received
// attachment holds, to compare with a staged file, without copying it.
func (a *App) attachmentDigest(payload map[string]any) (any, error) {
	key, _ := payload["key"].(string)
	src, err := mediaFilePath(key)
	if err != nil {
		return nil, err
	}
	digest, err := fileDigest(src)
	if err != nil {
		return nil, fmt.Errorf("read attachment: %w", err)
	}
	return map[string]any{"digest": digest}, nil
}

// composerUploadHandler takes a file the page holds (pasted, or dropped on
// macOS and Windows, or picked in a web browser) as the raw request body, and
// streams it into the media folder.
func composerUploadHandler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost || r.Header.Get(composerUploadHeader) == "" {
			http.Error(w, http.StatusText(http.StatusForbidden), http.StatusForbidden)
			return
		}
		name := r.URL.Query().Get("name")
		contentType := r.Header.Get("Content-Type")
		if _, _, err := mime.ParseMediaType(contentType); err != nil {
			contentType = "application/octet-stream"
		}
		key, dest, err := newComposerMediaKey(name, false)
		if err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)
			return
		}
		written, err := writeComposerMedia(dest, http.MaxBytesReader(w, r.Body, maxComposerUploadBytes))
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(stagedFile(key, name, contentType, written))
	})
}

// sidecarAttachments turns the page's attachments into meron-core's: a key
// becomes the path of the file it names. A path never comes from the page.
func sidecarAttachments(in []AttachmentInput) ([]map[string]any, error) {
	if len(in) == 0 {
		return nil, nil
	}
	out := make([]map[string]any, 0, len(in))
	for _, att := range in {
		item := map[string]any{"filename": att.Filename, "mime": att.Mime, "inline_id": att.InlineID}
		if att.Key == "" {
			item["data"] = att.Data
		} else {
			path, err := mediaFilePath(att.Key)
			if err != nil {
				return nil, fmt.Errorf("attachment %q: %w", att.Filename, err)
			}
			if info, err := os.Stat(path); err != nil || !info.Mode().IsRegular() {
				// An image quoted from a received message whose cached copy
				// went (Clear cache) is left out, as it was before files went
				// by key. One the user attached must not go missing unsaid.
				if att.InlineID != "" && !isComposerFileKey(att.Key) {
					continue
				}
				return nil, fmt.Errorf("attachment %q is no longer available", att.Filename)
			}
			item["path"] = path
			if att.Mime == "" {
				// The page couldn't tell, say for an image quoted from a
				// received message: the file's content does.
				item["mime"] = sniffContentType(path)
			}
		}
		out = append(out, item)
	}
	return out, nil
}
