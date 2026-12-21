package meron

import (
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"os"
	"strings"
	"sync"
)

// A server profile is a meron-server the app signed in to, which it can open
// instead of this computer's mail (docs/desktop-server-profiles.md), as the
// Android app's ServerProfiles keeps them. The list is in servers.json, with
// no secrets; each profile's device token, the way into the user's mail
// there, is in the core's keyring (sidecarServerTokens), under a key of each
// sign-in's own (TokenKey): a new sign-in's token is kept under a new key
// before the file names it, and the old one goes after, so the file never
// pairs a server's address with another server's token.

// localProfileID is this computer's own mail, always there.
const localProfileID = "local"

type serverProfile struct {
	ID  string `json:"id"`
	URL string `json:"url"`
	// SignedInAs is the name the server signed the app in as.
	SignedInAs string `json:"signed_in_as"`
	// Name is what the user named it; empty, it goes by ServerName, what
	// the server's administrator named it, or else by its address.
	Name       string `json:"name,omitempty"`
	ServerName string `json:"server_name,omitempty"`
	// TokenKey names the keyring entry of the token: empty when signed out.
	TokenKey string `json:"token_key,omitempty"`
}

type serverProfilesFile struct {
	Servers []serverProfile `json:"servers"`
	// Active is the profile the app opens: empty for this computer's.
	Active string `json:"active,omitempty"`
}

// serverTokenStore keeps the profiles' device tokens, each under its key:
// the core's keyring in the app, memory in tests.
type serverTokenStore interface {
	Get(key string) (string, error)
	Set(key, token string) error
	Delete(key string) error
}

type serverProfiles struct {
	mu     sync.Mutex
	path   string
	tokens serverTokenStore
}

// serverProfilesFileName is where the profiles are kept, in the app's
// config folder.
const serverProfilesFileName = "servers.json"

func newServerProfiles(path string, tokens serverTokenStore) *serverProfiles {
	return &serverProfiles{path: path, tokens: tokens}
}

// serverProfileState is a profile as the list shows it: signed out when its
// token is gone, refused by the server or never kept, to sign in to again.
type serverProfileState struct {
	serverProfile
	SignedOut bool `json:"signed_out"`
}

// addedServer is what keeping a sign-in changed: the profile, and the tokens
// it replaced (the profile's own before, and those of profiles it displaced),
// for the caller to give up on their servers.
type addedServer struct {
	Profile  serverProfile
	Replaced []replacedToken
	// Displaced are the profiles of the same server and user it took the
	// place of, gone from the list, signed in or not: what the app kept
	// of them is to go too.
	Displaced []string
}

type replacedToken struct {
	Profile serverProfile
	Token   string
}

// load reads the profiles: none when there is no file yet. A file that
// can't be read is an error, so nothing writes over the profiles in it; one
// that isn't JSON is set aside as servers.json.bad, and none are kept, as
// Android drops its own (their tokens stay in the keyring, unused).
func (s *serverProfiles) load() (serverProfilesFile, error) {
	var file serverProfilesFile
	data, err := os.ReadFile(s.path)
	if errors.Is(err, os.ErrNotExist) {
		return file, nil
	}
	if err != nil {
		return file, fmt.Errorf("read the server profiles: %w", err)
	}
	if json.Unmarshal(data, &file) != nil {
		if err := os.Rename(s.path, s.path+".bad"); err != nil {
			return serverProfilesFile{}, fmt.Errorf("set aside the unreadable server profiles: %w", err)
		}
		return serverProfilesFile{}, nil
	}
	return file, nil
}

func (s *serverProfiles) save(file serverProfilesFile) error {
	if file.Servers == nil {
		file.Servers = []serverProfile{}
	}
	data, err := json.MarshalIndent(file, "", "  ")
	if err != nil {
		return err
	}
	return writeFileAtomic(s.path, append(data, '\n'), 0o600, 0o700)
}

// token is p's token, or "" when it has none or the keyring can't say.
func (s *serverProfiles) token(p serverProfile) string {
	if p.TokenKey == "" {
		return ""
	}
	token, err := s.tokens.Get(p.TokenKey)
	if err != nil {
		return ""
	}
	return token
}

// list is every server profile, in the order they were added.
func (s *serverProfiles) list() []serverProfileState {
	s.mu.Lock()
	defer s.mu.Unlock()
	file, _ := s.load()
	out := make([]serverProfileState, 0, len(file.Servers))
	for _, profile := range file.Servers {
		out = append(out, serverProfileState{serverProfile: profile, SignedOut: s.token(profile) == ""})
	}
	return out
}

// active is the server profile the app opens, with its token, or nil for
// this computer's: also when the chosen one is gone or signed out.
func (s *serverProfiles) active() (*serverProfile, string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	file, _ := s.load()
	for _, profile := range file.Servers {
		if profile.ID == file.Active {
			if token := s.token(profile); token != "" {
				return &profile, token
			}
			return nil, ""
		}
	}
	return nil, ""
}

// activeProfile is the server profile the app opens, or nil for this
// computer's, without its token: the token is the core's, which may not
// answer yet as the app starts.
func (s *serverProfiles) activeProfile() *serverProfile {
	s.mu.Lock()
	defer s.mu.Unlock()
	file, _ := s.load()
	for _, profile := range file.Servers {
		if profile.ID == file.Active && profile.TokenKey != "" {
			return &profile
		}
	}
	return nil
}

// setActive chooses the profile the app opens next: localProfileID, or a
// server profile kept.
func (s *serverProfiles) setActive(id string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	file, err := s.load()
	if err != nil {
		return err
	}
	if id == localProfileID {
		file.Active = ""
		return s.save(file)
	}
	for _, profile := range file.Servers {
		if profile.ID == id {
			file.Active = id
			return s.save(file)
		}
	}
	return fmt.Errorf("no server profile %s", id)
}

// errProfileTaken is a profile edited to the server and user another
// profile already is.
var errProfileTaken = errors.New("another profile is signed in there as this user; sign out of it first")

// add keeps a server the app signed in to, as the user's profile there: one
// per server and user. Signing in again, to into (whose address may have
// changed, but not its user) or to a server and user already kept, updates
// that profile, so its id, and what the app keeps under it, stay; another
// left with the same server and user is displaced. Into, signed in to as
// another user (as the server names them: Ada@ and ada@ may be two), is
// left as it was, its name too: what the app keeps under it is its user's,
// not this one's.
func (s *serverProfiles) add(rawURL, signedInAs, token, name, serverName, into string) (addedServer, error) {
	if token == "" {
		return addedServer{}, errors.New("no token")
	}
	base, err := normalizeServerURL(rawURL)
	if err != nil {
		return addedServer{}, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	file, err := s.load()
	if err != nil {
		return addedServer{}, err
	}
	same := func(p serverProfile) bool { return p.URL == base && p.SignedInAs == signedInAs }
	target := -1
	for i, p := range file.Servers {
		if into != "" && p.ID == into {
			if p.SignedInAs == signedInAs {
				target = i
			} else {
				// The name was into's, given in its dialog.
				into, name = "", ""
			}
			break
		}
	}
	if target >= 0 {
		// Into, moved to the server and user another profile is: that one
		// would go, its drafts with it, unasked. Signed out of first.
		for i, p := range file.Servers {
			if i != target && same(p) {
				return addedServer{}, fmt.Errorf("%w: %s", errProfileTaken, profileDisplayName(p))
			}
		}
	}
	if target < 0 {
		for i, p := range file.Servers {
			if same(p) {
				target = i
				break
			}
		}
	}

	var profile, before serverProfile
	if target >= 0 {
		before = file.Servers[target]
		profile = before
		profile.URL, profile.SignedInAs, profile.ServerName = base, signedInAs, serverName
		// Named in this very dialog: as given. Otherwise a name left
		// empty keeps the one it had.
		if into != "" || name != "" {
			profile.Name = name
		}
	} else {
		id, err := newServerProfileID()
		if err != nil {
			return addedServer{}, err
		}
		profile = serverProfile{ID: id, URL: base, SignedInAs: signedInAs, Name: name, ServerName: serverName}
	}
	key, err := newServerTokenKey(profile.ID)
	if err != nil {
		return addedServer{}, err
	}
	profile.TokenKey = key

	var kept []serverProfile
	var displaced []serverProfile
	for i, p := range file.Servers {
		switch {
		case i == target:
			kept = append(kept, profile)
		case same(p):
			displaced = append(displaced, p)
		default:
			kept = append(kept, p)
		}
	}
	if target < 0 {
		kept = append(kept, profile)
	}
	// The tokens this replaces, each with the server it is for (the
	// profile's as it was, wherever it was, and the displaced profiles'),
	// read before anything changes: one the keyring can't read now would be
	// lost with its entry, and with it the way to sign out on its server.
	var replaced []replacedToken
	for _, p := range append([]serverProfile{before}, displaced...) {
		if p.TokenKey == "" {
			continue
		}
		old, err := s.tokens.Get(p.TokenKey)
		if err != nil {
			return addedServer{}, fmt.Errorf("read the token this replaces: %w", err)
		}
		replaced = append(replaced, replacedToken{Profile: p, Token: old})
	}

	// The token first, under its own key: a profile kept without it would
	// be signed out, and the one it replaces stays as it was until the file
	// names the new one.
	if err := s.tokens.Set(key, token); err != nil {
		return addedServer{}, fmt.Errorf("keep the server's token: %w", err)
	}
	next := file
	next.Servers = kept
	for _, p := range displaced {
		if next.Active == p.ID {
			// What replaced the open one opens in its place.
			next.Active = profile.ID
		}
	}
	if err := s.save(next); err != nil {
		_ = s.tokens.Delete(key)
		return addedServer{}, err
	}

	added := addedServer{Profile: profile}
	for _, p := range displaced {
		added.Displaced = append(added.Displaced, p.ID)
	}
	for _, r := range replaced {
		// Left in the keyring if it can't go: unused, and the caller still
		// signs out with it.
		_ = s.tokens.Delete(r.Profile.TokenKey)
		if r.Token != "" {
			added.Replaced = append(added.Replaced, r)
		}
	}
	return added, nil
}

// signedOut drops id's token, which its server refused: the profile stays,
// to sign in to again. False when id holds another token now, signed in
// again since, which stays.
func (s *serverProfiles) signedOut(id, token string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if token == "" {
		return false
	}
	file, err := s.load()
	if err != nil {
		return false
	}
	for i, p := range file.Servers {
		if p.ID != id || p.TokenKey == "" || s.token(p) != token {
			continue
		}
		file.Servers[i].TokenKey = ""
		if s.save(file) != nil {
			return false
		}
		_ = s.tokens.Delete(p.TokenKey)
		return true
	}
	return false
}

// rename names id; empty, it goes by the server's name again.
func (s *serverProfiles) rename(id, name string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	file, err := s.load()
	if err != nil {
		return err
	}
	for i := range file.Servers {
		if file.Servers[i].ID == id {
			file.Servers[i].Name = strings.TrimSpace(name)
			return s.save(file)
		}
	}
	return fmt.Errorf("no server profile %s", id)
}

// remove forgets id, and returns it with its token, to give up on the
// server. The app opens on this computer's mail if it was the open one. A
// token the keyring can't read removes nothing, to try again; the file is
// saved before the token goes, so a profile that can't be removed keeps it.
func (s *serverProfiles) remove(id string) (serverProfile, string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	file, err := s.load()
	if err != nil {
		return serverProfile{}, "", err
	}
	for i, profile := range file.Servers {
		if profile.ID != id {
			continue
		}
		var token string
		if profile.TokenKey != "" {
			if token, err = s.tokens.Get(profile.TokenKey); err != nil {
				return serverProfile{}, "", fmt.Errorf("read the server's token: %w", err)
			}
		}
		file.Servers = append(file.Servers[:i:i], file.Servers[i+1:]...)
		if file.Active == id {
			file.Active = ""
		}
		if err := s.save(file); err != nil {
			return serverProfile{}, "", err
		}
		if profile.TokenKey != "" {
			// Left in the keyring if it can't go: unused, and the caller
			// still signs out with it.
			_ = s.tokens.Delete(profile.TokenKey)
		}
		return profile, token, nil
	}
	return serverProfile{}, "", fmt.Errorf("no server profile %s", id)
}

// kept says whether id is a server profile kept, signed in or not.
func (s *serverProfiles) kept(id string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	file, err := s.load()
	if err != nil {
		// Unknown: kept, so nothing of it is dropped.
		return true
	}
	for _, profile := range file.Servers {
		if profile.ID == id {
			return true
		}
	}
	return false
}

// ofServerUser are the profiles of the server at base and user, the case
// of the user's name aside.
func (s *serverProfiles) ofServerUser(base, user string) []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	file, _ := s.load()
	var ids []string
	for _, profile := range file.Servers {
		if profile.URL == base && strings.EqualFold(profile.SignedInAs, user) {
			ids = append(ids, profile.ID)
		}
	}
	return ids
}

// newServerProfileID is a profile's id: what the core's keyring takes
// (lowercase letters, digits and dashes).
func newServerProfileID() (string, error) {
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return "server-" + hex.EncodeToString(b), nil
}

// newServerTokenKey names the keyring entry of one sign-in's token to id.
func newServerTokenKey(id string) (string, error) {
	b := make([]byte, 4)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return id + "-" + hex.EncodeToString(b), nil
}

// normalizeServerURL is a server's address as a profile keeps it, as the
// Android app has it: https unless another scheme is given, no trailing
// slash. Only http and https, with a host, and nothing a base can't have.
func normalizeServerURL(raw string) (string, error) {
	value := strings.TrimSpace(raw)
	if value == "" {
		return "", errors.New("no server address")
	}
	if !strings.Contains(value, "://") {
		value = "https://" + value
	}
	// None of the errors carries the address: it may hold a password.
	u, err := url.Parse(value)
	if err != nil {
		return "", errors.New("not a server address")
	}
	if u.Scheme != "https" && u.Scheme != "http" {
		return "", errors.New("server address: want https")
	}
	if u.Host == "" || u.Hostname() == "" {
		return "", errors.New("server address: no host")
	}
	if u.User != nil || u.RawQuery != "" || u.ForceQuery || u.Fragment != "" || u.Opaque != "" {
		return "", errors.New("server address: just the address, please")
	}
	// Escaped characters in the path: refused rather than decoded, which
	// would make it another path (%2F a slash).
	if u.RawPath != "" || strings.Contains(u.Path, "%") {
		return "", errors.New("server address: no escaped characters in its path")
	}
	u.Path = strings.TrimRight(u.Path, "/")
	// Host names are the same server whatever their case; the path isn't.
	u.Host = strings.ToLower(u.Host)
	return u.String(), nil
}

// sidecarServerTokens keeps the tokens in the core's keyring, as
// sidecarTokenStore keeps meronpan's: calls of the bridge's own, which the
// page can't make. Unlike meronpan's, a core that isn't running is an error,
// so a sign-in isn't kept as though its token were.
type sidecarServerTokens struct {
	app *App
}

func (s sidecarServerTokens) call(method string, params map[string]any) (map[string]any, error) {
	if s.app == nil || s.app.sidecar == nil || !s.app.sidecar.Started() {
		return nil, errors.New("mail engine unavailable")
	}
	res, err := s.app.sidecar.Call(method, params)
	if err != nil {
		return nil, err
	}
	m, _ := res.(map[string]any)
	return m, nil
}

func (s sidecarServerTokens) Get(key string) (string, error) {
	m, err := s.call("server.tokenGet", map[string]any{"profile": key})
	if err != nil {
		return "", err
	}
	return jsonString(m["token"]), nil
}

func (s sidecarServerTokens) Set(key, token string) error {
	_, err := s.call("server.tokenSet", map[string]any{"profile": key, "token": token})
	return err
}

func (s sidecarServerTokens) Delete(key string) error {
	_, err := s.call("server.tokenDelete", map[string]any{"profile": key})
	return err
}
