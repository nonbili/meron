package meron

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
)

// composerRunStarted tells this run's files from earlier ones: a file
// staged since may be on its way into a composer no draft holds yet.
var composerRunStarted = time.Now()

// The composer's files (composer_media.go) live exactly as long as the
// composing they are part of. A file belongs to the draft that saved it, and
// stays while that draft exists, also with no tab open on it: a draft is
// writing that isn't finished. It is deleted once the draft is gone, discarded
// by the user or after its message was sent, or straight away when it is
// taken out of a draft before it was ever saved. A message just sent keeps
// its files until the copy from the server replaces its preview in the
// conversation.
//
// Which files belong to which draft is kept on disk next to the files, so
// this holds across restarts. Nothing is deleted on a timer: what no draft
// holds is deleted when it is let go. A file can still miss that, staged for
// a composer that was gone before it landed, or by a run that ended before
// the first save: the main window sweeps those from earlier runs at start
// (sweep), keeping what its saved tabs still refer to.

// sentFilesOwner names the files a sent message's preview still shows.
const sentFilesOwner = "sent:"

type composerFileOwners struct {
	mu     sync.Mutex
	path   func() string
	loaded bool
	// owner (a draft's id, or sentFilesOwner + preview id) → key → digest,
	// the digest empty until it is needed.
	owners map[string]map[string]string
}

// The record lives next to the folder, not in it: /media/ serves the folder,
// and the page names files in it to let go of.
var composerFiles = &composerFileOwners{
	path: func() string { return filepath.Join(userMediaDir(), "outgoing-drafts.json") },
}

// isComposerFileKey tells a file the composer wrote (newComposerMediaKey: a
// UUID and an extension) from any other media.
func isComposerFileKey(key string) bool {
	for _, prefix := range []string{outgoingMediaPrefix, secureMediaPrefix} {
		if name, ok := strings.CutPrefix(key, prefix); ok {
			id, ext, _ := strings.Cut(name, ".")
			_, err := uuid.Parse(id)
			return err == nil && len(id) == 36 && (ext == "" || "."+ext == storedExtension("x."+ext))
		}
	}
	return false
}

// draftOwner spells a draft's id as the record keys it: a Message-ID with
// or without its angle brackets, in any case, is the same draft.
func draftOwner(id string) string {
	id = strings.TrimSpace(id)
	id = strings.TrimSuffix(strings.TrimPrefix(id, "<"), ">")
	return strings.ToLower(id)
}

func composerKeys(attachments []AttachmentInput) []string {
	var keys []string
	for _, att := range attachments {
		if isComposerFileKey(att.Key) {
			keys = append(keys, att.Key)
		}
	}
	return keys
}

// loadLocked reads the record once. A file it names that is gone (decrypted
// files don't outlive a run) is dropped, and so are the previews of messages
// sent in an earlier run, as no conversation shows them any more.
func (c *composerFileOwners) loadLocked() {
	if c.loaded {
		return
	}
	c.loaded = true
	c.owners = map[string]map[string]string{}
	if data, err := os.ReadFile(c.path()); err == nil {
		_ = json.Unmarshal(data, &c.owners)
	}
	var previews []string
	for owner, files := range c.owners {
		for key := range files {
			if path, err := mediaFilePath(key); err != nil || !isComposerFileKey(key) || !isRegularFile(path) {
				delete(files, key)
			}
		}
		if strings.HasPrefix(owner, sentFilesOwner) {
			previews = append(previews, owner)
		}
	}
	for _, owner := range previews {
		c.finishLocked(owner)
	}
	c.saveLocked()
}

func (c *composerFileOwners) saveLocked() {
	for owner, files := range c.owners {
		if len(files) == 0 {
			delete(c.owners, owner)
		}
	}
	path := c.path()
	if len(c.owners) == 0 {
		_ = os.Remove(path)
		return
	}
	data, err := json.Marshal(c.owners)
	if err != nil {
		return
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return
	}
	tmp := path + ".tmp"
	if err := os.WriteFile(tmp, data, 0o600); err != nil {
		return
	}
	_ = os.Rename(tmp, path)
}

func (c *composerFileOwners) heldLocked(key string) bool {
	for _, files := range c.owners {
		if _, ok := files[key]; ok {
			return true
		}
	}
	return false
}

// deleteUnheldLocked deletes the files no owner holds.
func (c *composerFileOwners) deleteUnheldLocked(keys []string) {
	for _, key := range keys {
		if !isComposerFileKey(key) || c.heldLocked(key) {
			continue
		}
		if path, err := mediaFilePath(key); err == nil {
			_ = os.Remove(path)
		}
	}
}

func (c *composerFileOwners) addLocked(owner string, keys []string) {
	files := c.owners[owner]
	if files == nil {
		files = map[string]string{}
		c.owners[owner] = files
	}
	for _, key := range keys {
		if _, ok := files[key]; !ok && isComposerFileKey(key) {
			files[key] = ""
		}
	}
}

func (c *composerFileOwners) finishLocked(owner string) {
	files := c.owners[owner]
	delete(c.owners, owner)
	keys := make([]string, 0, len(files))
	for key := range files {
		keys = append(keys, key)
	}
	c.deleteUnheldLocked(keys)
}

// claim records that a draft holds these files. A draft that was saved under
// a provisional id until now (previous) hands over what it held. Files taken
// out of the draft stay with it until it is gone: an undo may bring them back.
func (c *composerFileOwners) claim(draftID, previous string, keys []string) {
	draftID, previous = draftOwner(draftID), draftOwner(previous)
	if draftID == "" {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.loadLocked()
	before := len(c.owners[draftID])
	if previous != "" && previous != draftID {
		if files := c.owners[previous]; files != nil {
			delete(c.owners, previous)
			c.addLocked(draftID, nil)
			for key, digest := range files {
				c.owners[draftID][key] = digest
			}
		}
	}
	c.addLocked(draftID, keys)
	if len(c.owners[draftID]) != before || previous != "" {
		c.saveLocked()
	}
}

// finish lets go of everything a draft held: it was discarded, or sent.
func (c *composerFileOwners) finish(owner string) {
	if !strings.HasPrefix(owner, sentFilesOwner) {
		owner = draftOwner(owner)
	}
	if owner == "" {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.loadLocked()
	if _, ok := c.owners[owner]; !ok {
		return
	}
	c.finishLocked(owner)
	c.saveLocked()
}

// sent hands the files of a message that went out to its preview, or lets
// go of them when there is none. The draft it was written in still holds its
// own until it is discarded.
func (c *composerFileOwners) sent(preview string, keys []string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.loadLocked()
	if preview == "" {
		c.deleteUnheldLocked(keys)
		return
	}
	c.addLocked(sentFilesOwner+preview, keys)
	c.saveLocked()
}

// release deletes files taken out of a composer, or of one thrown away, that
// no saved draft holds.
func (c *composerFileOwners) release(keys []string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.loadLocked()
	c.deleteUnheldLocked(keys)
}

// reuse finds a file the draft already holds with the given content, so that
// reopening a draft doesn't copy its attachments once more.
func (c *composerFileOwners) reuse(draftID, digest string) (string, int64, bool) {
	draftID = draftOwner(draftID)
	if draftID == "" || digest == "" {
		return "", 0, false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.loadLocked()
	files := c.owners[draftID]
	changed := false
	defer func() {
		if changed {
			c.saveLocked()
		}
	}()
	for key, known := range files {
		path, err := mediaFilePath(key)
		if err != nil {
			continue
		}
		info, err := os.Stat(path)
		if err != nil || !info.Mode().IsRegular() {
			continue
		}
		if known == "" {
			if known, err = fileDigest(path); err != nil {
				continue
			}
			files[key], changed = known, true
		}
		if known == digest {
			return key, info.Size(), true
		}
	}
	return "", 0, false
}

// sweep deletes the composer's files that an earlier run left behind with
// nothing holding them: no draft, and none of the keys the page's saved tabs
// refer to (keep). Decrypted files don't outlive a run, so only the outgoing
// folder is looked at.
func (c *composerFileOwners) sweep(keep []string, before time.Time) int {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.loadLocked()
	kept := make(map[string]bool, len(keep))
	for _, key := range keep {
		kept[key] = true
	}
	root := outgoingMediaDir()
	entries, err := os.ReadDir(root)
	if err != nil {
		return 0
	}
	removed := 0
	for _, entry := range entries {
		name := entry.Name()
		key := outgoingMediaPrefix + name
		if !entry.Type().IsRegular() || !isComposerFileKey(key) || kept[key] || c.heldLocked(key) {
			continue
		}
		if info, err := entry.Info(); err != nil || !info.ModTime().Before(before) {
			continue
		}
		if os.Remove(filepath.Join(root, name)) == nil {
			removed++
		}
	}
	return removed
}

func fileDigest(path string) (string, error) {
	file, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer file.Close()
	hash := sha256.New()
	if _, err := io.Copy(hash, file); err != nil {
		return "", err
	}
	return hex.EncodeToString(hash.Sum(nil)), nil
}

func isRegularFile(path string) bool {
	info, err := os.Stat(path)
	return err == nil && info.Mode().IsRegular()
}

// releaseComposerFiles (composer.releaseFiles) lets go of files the page no
// longer needs: `keys` taken out of a composer or thrown away with it,
// `sent`, the preview of a sent message the server's copy has replaced, and
// `draft`, a draft deleted other than by discarding it (mail.delete).
func (a *App) releaseComposerFiles(payload map[string]any) (any, error) {
	if preview, _ := payload["sent"].(string); preview != "" {
		composerFiles.finish(sentFilesOwner + preview)
	}
	if draft, _ := payload["draft"].(string); draft != "" {
		composerFiles.finish(draft)
	}
	composerFiles.release(stringList(payload["keys"]))
	return map[string]any{"ok": true}, nil
}

// claimComposerFiles (composer.claimFiles) gives files a draft that hasn't
// been saved yet, when they move to it from another one, which may be
// discarded first.
func (a *App) claimComposerFiles(payload map[string]any) (any, error) {
	draftID, _ := payload["draft_id"].(string)
	composerFiles.claim(draftID, "", stringList(payload["keys"]))
	return map[string]any{"ok": true}, nil
}

// sweepComposerFiles (composer.sweepFiles) is the main window's sweep at
// start, given the keys its saved tabs refer to (`keys`). A server serves
// browsers that each keep their own tabs, so none of them can tell.
func (a *App) sweepComposerFiles(payload map[string]any) (any, error) {
	if serverMode {
		return map[string]any{"removed": 0}, nil
	}
	removed := composerFiles.sweep(stringList(payload["keys"]), composerRunStarted)
	return map[string]any{"removed": removed}, nil
}

func stringList(value any) []string {
	raw, _ := value.([]any)
	list := make([]string, 0, len(raw))
	for _, item := range raw {
		if s, ok := item.(string); ok && s != "" {
			list = append(list, s)
		}
	}
	return list
}
