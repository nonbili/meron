package meron

import (
	"bytes"
	"encoding/json"
	"errors"
	"html"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"regexp"
	"strings"
)

// The page and its profile. Go names the profile the page opens on in the
// page itself (a meron-profile meta), so the page knows it before anything
// runs (lib/profileStorage.ts); and it keeps each profile's localStorage
// while another's is open, since the app's window has one for all of them.
// Neither is in the web version, which has only this computer's mail.

const (
	profilePagePath    = "/_meron/profile"
	profileStoragePath = "/_meron/profile-storage"
	// maxProfileStorage bounds one profile's storage: a webview keeps
	// about 5 MB of it.
	maxProfileStorage = 32 << 20
)

var profileIDPattern = regexp.MustCompile(`^(local|server-[0-9a-f]{16})$`)

// openProfileID is the profile the page opens on.
func openProfileID() string {
	s := currentServerSession()
	if s == nil {
		return localProfileID
	}
	if !s.ended.Load() {
		return s.profile.ID
	}
	// Ended: the main page that opens next opens the profile chosen now.
	if s.app != nil && s.app.servers != nil && !s.toLocal.Load() {
		if p := s.app.servers.activeProfile(); p != nil {
			return p.ID
		}
	}
	return localProfileID
}

// isPagePath says whether r asks for the page itself, which any window
// opens on (the main one, or a thread's, with its query).
func isPagePath(r *http.Request) bool {
	// WebKitGTK reloads the page at an empty path.
	return r.Method == http.MethodGet && (r.URL.Path == "" || r.URL.Path == "/" || r.URL.Path == "/index.html")
}

// withProfileMeta serves the page from next with the open profile named in
// its head.
func withProfileMeta(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if serverMode || !isPagePath(r) {
			next.ServeHTTP(w, r)
			return
		}
		// The page as it is, to be read.
		r = r.Clone(r.Context())
		r.Header.Del("Accept-Encoding")
		r.Header.Del("Range")
		rec := httptest.NewRecorder()
		next.ServeHTTP(rec, r)
		body := rec.Body.Bytes()
		header := rec.Header()
		if rec.Code == http.StatusOK && strings.HasPrefix(header.Get("Content-Type"), "text/html") {
			body = withMeta(body, openProfileID())
			header.Del("Content-Length")
			header.Del("ETag")
			header.Del("Last-Modified")
			// Another profile's is another page.
			header.Set("Cache-Control", "no-store")
		}
		for key, values := range header {
			w.Header()[key] = values
		}
		w.WriteHeader(rec.Code)
		_, _ = w.Write(body)
	})
}

func withMeta(page []byte, profile string) []byte {
	meta := []byte(`<meta name="meron-profile" content="` + html.EscapeString(profile) + `">`)
	head := bytes.Index(bytes.ToLower(page[:min(len(page), 4096)]), []byte("<head>"))
	if head < 0 {
		return page
	}
	at := head + len("<head>")
	out := make([]byte, 0, len(page)+len(meta))
	out = append(out, page[:at]...)
	out = append(out, meta...)
	return append(out, page[at:]...)
}

// profileStorageFile is where profile's storage is kept while another's is
// open.
func profileStorageFile(profile string) (string, error) {
	if !profileIDPattern.MatchString(profile) {
		return "", errors.New("no such profile")
	}
	return filepath.Join(appConfigDir(), "profile-storage", profile+".json"), nil
}

type profileStorage struct {
	Items map[string]string `json:"items"`
}

// profileStorageHandler keeps a profile's storage (PUT) and gives it back
// (GET). Only the page asks: a form can't set the header, and mail is shown
// sandboxed, on no origin of the app's.
func profileStorageHandler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if serverMode || !fromThePage(r) {
			http.Error(w, http.StatusText(http.StatusForbidden), http.StatusForbidden)
			return
		}
		path, err := profileStorageFile(r.URL.Query().Get("profile"))
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		switch r.Method {
		case http.MethodGet:
			kept := profileStorage{Items: map[string]string{}}
			data, err := os.ReadFile(path)
			if err != nil && !os.IsNotExist(err) {
				http.Error(w, "the profile's storage can't be read", http.StatusInternalServerError)
				return
			}
			if err == nil && json.Unmarshal(data, &kept) != nil {
				// Kept aside as it is, not written over by the next swap.
				if err := os.Rename(path, path+".bad"); err != nil {
					http.Error(w, "the profile's storage can't be read", http.StatusInternalServerError)
					return
				}
				kept.Items = map[string]string{}
			}
			w.Header().Set("Content-Type", "application/json")
			w.Header().Set("Cache-Control", "no-store")
			_ = json.NewEncoder(w).Encode(kept)
		case http.MethodPut:
			var kept profileStorage
			if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, maxProfileStorage)).Decode(&kept); err != nil {
				http.Error(w, "unreadable storage", http.StatusBadRequest)
				return
			}
			if kept.Items == nil {
				kept.Items = map[string]string{}
			}
			// A profile removed while its page was open: the page swapping
			// it out leaves nothing of it behind.
			if id := r.URL.Query().Get("profile"); id != localProfileID && !keptServerProfiles().kept(id) {
				w.WriteHeader(http.StatusNoContent)
				return
			}
			data, _ := json.Marshal(kept)
			if err := writeFileAtomic(path, data, 0o600, 0o700); err != nil {
				http.Error(w, "the profile's storage can't be kept", http.StatusInternalServerError)
				return
			}
			w.WriteHeader(http.StatusNoContent)
		default:
			w.Header().Set("Allow", "GET, PUT")
			http.Error(w, http.StatusText(http.StatusMethodNotAllowed), http.StatusMethodNotAllowed)
		}
	})
}

// removeProfileStorage drops what a profile removed kept of the page.
// keptServerProfiles reads the profiles kept, as the app keeps them.
func keptServerProfiles() *serverProfiles {
	return newServerProfiles(filepath.Join(appConfigDir(), serverProfilesFileName), nil)
}

func removeProfileStorage(profile string) {
	if path, err := profileStorageFile(profile); err == nil {
		_ = os.Remove(path)
	}
}

// profilePageHandler is a page telling Go it opens (lib/profileStorage.ts),
// before anything else it does, with the profile its page names. The main
// window's (main=1) lets an ended session give way: the main page it ended
// under is gone then, its other windows closed. The page is told the
// profile it is on, and the main page naming it, once, what came of the
// last one.
func profilePageHandler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if serverMode || !fromThePage(r) {
			http.Error(w, http.StatusText(http.StatusForbidden), http.StatusForbidden)
			return
		}
		if r.Method != http.MethodGet {
			w.Header().Set("Allow", "GET")
			http.Error(w, http.StatusText(http.StatusMethodNotAllowed), http.StatusMethodNotAllowed)
			return
		}
		main := r.URL.Query().Get("main") == "1"
		if main {
			pageOpened()
		}
		answer := map[string]any{"id": localProfileID, "kind": "local"}
		if s := currentServerSession(); s != nil && !s.ended.Load() {
			answer = map[string]any{
				"id": s.profile.ID, "kind": "server", "name": profileDisplayName(s.profile),
				"signed_in_as": s.profile.SignedInAs,
			}
		}
		// A page about to load again, or a window with no place to show
		// it, leaves it for the main page that opens.
		if main && r.URL.Query().Get("profile") == answer["id"] {
			if notice := takePageNotice(); notice != nil {
				answer["notice"] = notice
			}
		}
		w.Header().Set("Content-Type", "application/json")
		w.Header().Set("Cache-Control", "no-store")
		_ = json.NewEncoder(w).Encode(answer)
	})
}

// fromThePage says whether r is the app's page's own: a form can't set
// the header, and mail is shown sandboxed, on no origin of the app's.
func fromThePage(r *http.Request) bool {
	site := r.Header.Get("Sec-Fetch-Site")
	return r.Header.Get("X-Meron-Request") != "" && (site == "" || site == "same-origin")
}
