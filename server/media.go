package main

import (
	"io/fs"
	"mime"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"strings"
	"syscall"
	"unicode"
)

// mediaContentSecurityPolicy goes on every /media/ response, as on desktop
// (desktop/media_handler.go): the files come from mail strangers sent, and a
// cached .html opened as a page must not run scripts on the app's origin.
const mediaContentSecurityPolicy = "sandbox; default-src 'none'; img-src 'self' data:; " +
	"media-src 'self'; style-src 'unsafe-inline'"

// Key prefixes of files outside the worker's mail cache, as the frontend
// spells them (desktop/paths.go).
const (
	secureMediaPrefix   = "e2ee/"
	outgoingMediaPrefix = "outgoing/"
)

// mediaPath is where the signed-in user's file key lives: decrypted mail's
// in the worker's secure folder, the composer's in the gateway's outgoing
// folder, the rest in the worker's mail cache. It returns the user's cache
// folder and the key's path inside it, its folder first, to be opened in the
// cache folder only (os.OpenInRoot), so neither ".." nor a link leads out of
// it. The root is the cache folder, the gateway's, not the folder the key is
// in: the worker writes those, and could make one a link elsewhere.
func mediaPath(profile, key string) (root, rel string, ok bool) {
	if key == "" || strings.HasSuffix(key, "/") || strings.ContainsRune(key, 0) {
		return "", "", false
	}
	folder := workerFolder + "/media"
	if rest, found := strings.CutPrefix(key, secureMediaPrefix); found {
		folder, key = workerFolder+"/secure-media", rest
	} else if rest, found := strings.CutPrefix(key, outgoingMediaPrefix); found {
		folder, key = "outgoing", rest
	}
	rel = strings.TrimPrefix(filepath.Clean("/"+key), "/")
	if rel == "" {
		return "", "", false
	}
	return profile, folder + "/" + rel, true
}

// inCacheFolder runs f on an os.Root at folder, one of the user's cache
// folder profile's own. Inside that folder only: the worker may make links,
// but none leads from one folder into another (the mail cache into the
// decrypted files, say), nor may the folder itself be a link.
func inCacheFolder(profile, folder string, f func(*os.Root) error) error {
	return inCache(profile, func(root *os.Root) error {
		// "/." makes the folder a step on the way, which os.Root opens as a
		// folder only (O_DIRECTORY): not a FIFO, which would wait.
		sub, err := root.OpenRoot(folder + "/.")
		if err != nil {
			return err
		}
		defer func() { _ = sub.Close() }()
		// What was opened is the folder itself, not where a link led.
		opened, err := sub.Stat(".")
		if err != nil {
			return err
		}
		entry, err := root.Lstat(folder)
		if err != nil {
			return err
		}
		if !entry.IsDir() || !os.SameFile(opened, entry) {
			return fs.ErrNotExist
		}
		return f(sub)
	})
}

// openInCache opens rel, a folder of the user's cache folder profile and a
// path in it (mediaPath), for reading, in that folder only (inCacheFolder).
// Without waiting: a FIFO the worker left there opens at once, and is then
// refused as not a file.
func openInCache(profile, rel string) (f *os.File, err error) {
	folder, path, ok := strings.Cut(rel, "/")
	if folder == workerFolder {
		var kind string
		kind, path, ok = strings.Cut(path, "/")
		folder += "/" + kind
	}
	if !ok {
		return nil, fs.ErrNotExist
	}
	err = inCacheFolder(profile, folder, func(sub *os.Root) (err error) {
		f, err = sub.OpenFile(path, os.O_RDONLY|syscall.O_NONBLOCK, 0)
		return err
	})
	return f, err
}

// media serves the signed-in user's files at /media/<key>: inline images and
// attachments in mail, and the composer's files. ?download=<name> has the
// browser save it under that name.
func (s *Server) media(w http.ResponseWriter, r *http.Request) {
	// The app's own pages and a typed address only: another site linking
	// here would have the user's cookie send them their mail's files, under
	// a download name it chose.
	if site := r.Header.Get("Sec-Fetch-Site"); site == "cross-site" || site == "same-site" {
		http.Error(w, "cross-site request refused", http.StatusForbidden)
		return
	}
	session, ok := s.session(r)
	if !ok {
		http.Error(w, "signed out", http.StatusUnauthorized)
		return
	}
	key := strings.TrimPrefix(r.URL.Path, "/media/")
	f, err := s.openMedia(session.User, key)
	if err != nil {
		http.NotFound(w, r)
		return
	}
	defer func() { _ = f.Close() }()
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() {
		http.NotFound(w, r)
		return
	}
	header := w.Header()
	header.Set("Content-Security-Policy", mediaContentSecurityPolicy)
	header.Set("Content-Type", mediaContentType(key))
	// The user's mail: never kept by a shared cache, nor by the browser past
	// the session.
	header.Set("Cache-Control", "private, no-store")
	if name := r.URL.Query().Get("download"); name != "" {
		header.Set("Content-Disposition", mime.FormatMediaType("attachment", map[string]string{"filename": downloadName(name)}))
	}
	http.ServeContent(w, r, "", info.ModTime(), f)
}

// openMedia opens the user's file key names.
func (s *Server) openMedia(user, key string) (*os.File, error) {
	if s.chats != nil && chatFileKey.MatchString(key) {
		return openChatFile(s.cfg.Data, user, key)
	}
	root, rel, ok := mediaPath(cacheDir(s.cfg.Cache, user), key)
	if !ok {
		return nil, fs.ErrNotExist
	}
	return openInCache(root, rel)
}

// mediaContentType keeps the real type only for what the app shows inline
// (images, audio, video); anything else goes out as opaque bytes, so it can
// never act as a page or a script.
func mediaContentType(key string) string {
	contentType := mime.TypeByExtension(strings.ToLower(path.Ext(key)))
	mediaType, _, err := mime.ParseMediaType(contentType)
	if err == nil {
		for _, prefix := range []string{"image/", "audio/", "video/"} {
			if strings.HasPrefix(mediaType, prefix) {
				return contentType
			}
		}
	}
	return "application/octet-stream"
}

// downloadName is name fit for a Content-Disposition: no path, no control
// characters, not too long.
func downloadName(name string) string {
	name = path.Base(strings.ReplaceAll(name, "\\", "/"))
	name = strings.Map(func(r rune) rune {
		if unicode.IsControl(r) || r == '"' {
			return -1
		}
		return r
	}, name)
	if runes := []rune(name); len(runes) > 200 {
		name = string(runes[:200])
	}
	if name == "" || name == "." || name == ".." || name == "/" {
		return "attachment"
	}
	return name
}
