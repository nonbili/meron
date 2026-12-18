package main

import (
	"mime"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"strings"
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
// folder, the rest in the worker's mail cache. It returns the folder and the
// key's path inside it, to be opened in that folder only (os.OpenInRoot),
// so neither ".." nor a symlink leads out of it.
func mediaPath(profile, key string) (root, rel string, ok bool) {
	if key == "" || strings.HasSuffix(key, "/") || strings.ContainsRune(key, 0) {
		return "", "", false
	}
	root = filepath.Join(profile, "media")
	if rest, found := strings.CutPrefix(key, secureMediaPrefix); found {
		root, key = filepath.Join(profile, "secure-media"), rest
	} else if rest, found := strings.CutPrefix(key, outgoingMediaPrefix); found {
		root, key = filepath.Join(profile, "outgoing"), rest
	}
	rel = strings.TrimPrefix(filepath.Clean("/"+key), "/")
	if rel == "" {
		return "", "", false
	}
	return root, rel, true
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
	root, rel, ok := mediaPath(profileDir(s.cfg.Data, session.User), key)
	if !ok {
		http.NotFound(w, r)
		return
	}
	f, err := os.OpenInRoot(root, rel)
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
