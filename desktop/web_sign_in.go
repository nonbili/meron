package meron

import (
	"bufio"
	"crypto/hmac"
	"crypto/pbkdf2"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"html/template"
	"io"
	"log"
	"net"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
	"path"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/wailsapp/wails/v3/pkg/application"
	"golang.org/x/term"
)

// The web version asks for a password before it lets anyone in. Wails's web
// server can't check every request itself (its WebSockets skip the asset
// middleware), so Meron listens on the public address and passes signed-in
// requests on to Wails, which listens on a private one.

const (
	signInPath        = "/sign-in"
	signOutPath       = "/sign-out"
	sessionCookieName = "meron_session"
	sessionLifetime   = 30 * 24 * time.Hour
	// OWASP's 2023 recommendation for PBKDF2 with SHA-256.
	passwordIterations = 600_000
	// Checks allow a few guesses a second, so a password needs some length.
	minPasswordLength = 12
)

var errNoWebPassword = errors.New("no password set: run meron-web --set-password first")

// webSignIn is what the profile keeps for signing in: the password's hash and
// the key that signs session cookies. A new password brings a new key, which
// signs everyone out.
type webSignIn struct {
	Salt       []byte `json:"salt"`
	Iterations int    `json:"iterations"`
	Hash       []byte `json:"hash"`
	SessionKey []byte `json:"session_key"`
}

func webSignInPath() string { return filepath.Join(appConfigDir(), "web-sign-in.json") }

func signedOutSessionsPath() string { return filepath.Join(appConfigDir(), "web-signed-out.json") }

func newWebSignIn(password string) (*webSignIn, error) {
	if len([]rune(password)) < minPasswordLength {
		return nil, fmt.Errorf("the password needs at least %d characters", minPasswordLength)
	}
	s := &webSignIn{Salt: randomBytes(16), Iterations: passwordIterations, SessionKey: randomBytes(32)}
	hash, err := pbkdf2.Key(sha256.New, password, s.Salt, s.Iterations, 32)
	if err != nil {
		return nil, err
	}
	s.Hash = hash
	return s, nil
}

func loadWebSignIn(path string) (*webSignIn, error) {
	data, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return nil, errNoWebPassword
	}
	if err != nil {
		return nil, err
	}
	var s webSignIn
	if err := json.Unmarshal(data, &s); err != nil {
		return nil, fmt.Errorf("read %s: %w", path, err)
	}
	if len(s.Hash) == 0 || len(s.SessionKey) == 0 || s.Iterations <= 0 {
		return nil, fmt.Errorf("%s is incomplete: set the password again", path)
	}
	return &s, nil
}

func (s *webSignIn) save(path string) error {
	data, err := json.Marshal(s)
	if err != nil {
		return err
	}
	return writeFileAtomic(path, data, 0o600, 0o700)
}

func (s *webSignIn) passwordMatches(password string) bool {
	hash, err := pbkdf2.Key(sha256.New, password, s.Salt, s.Iterations, len(s.Hash))
	return err == nil && subtle.ConstantTimeCompare(hash, s.Hash) == 1
}

// newSession returns a cookie value: a random id and when it was signed in
// with, both signed.
func (s *webSignIn) newSession(now time.Time) string {
	id := base64.RawURLEncoding.EncodeToString(randomBytes(18)) + "." + strconv.FormatInt(now.Unix(), 10)
	return id + "." + s.sign(id)
}

// session returns the id of the session in value, if this server signed it
// no longer than sessionLifetime ago.
func (s *webSignIn) session(value string, now time.Time) (id string, ok bool) {
	cut := strings.LastIndexByte(value, '.')
	if cut < 0 {
		return "", false
	}
	id, signature := value[:cut], value[cut+1:]
	if !hmac.Equal([]byte(signature), []byte(s.sign(id))) {
		return "", false
	}
	issued, ok := sessionSignedIn(id)
	if !ok {
		return "", false
	}
	age := now.Sub(issued)
	return id, age >= -time.Minute && age < sessionLifetime
}

// sessionSignedIn reads when a session was signed in with from its id.
func sessionSignedIn(id string) (time.Time, bool) {
	_, issued, _ := strings.Cut(id, ".")
	seconds, err := strconv.ParseInt(issued, 10, 64)
	return time.Unix(seconds, 0), err == nil
}

// signedOutSessions lists the sessions ended by signing out, so their cookie
// no longer lets anyone in, even a copy of it. Each stays on the list until it
// would have run out anyway. The list is kept in the profile, so a restart
// doesn't let them back in.
type signedOutSessions struct {
	path string // where the list is kept; none keeps it in memory only
	mu   sync.Mutex
	ids  map[string]bool
}

func loadSignedOutSessions(path string) (*signedOutSessions, error) {
	l := &signedOutSessions{path: path, ids: map[string]bool{}}
	data, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return l, nil
	}
	if err != nil {
		return nil, err
	}
	var ids []string
	if err := json.Unmarshal(data, &ids); err != nil {
		return nil, fmt.Errorf("read %s: %w", path, err)
	}
	for _, id := range ids {
		l.ids[id] = true
	}
	return l, nil
}

func (l *signedOutSessions) has(id string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.ids[id]
}

// add puts a session on the list and drops those that have run out since.
func (l *signedOutSessions) add(id string, now time.Time) error {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.ids[id] = true
	ids := make([]string, 0, len(l.ids))
	for id := range l.ids {
		if issued, ok := sessionSignedIn(id); !ok || now.Sub(issued) >= sessionLifetime {
			delete(l.ids, id)
			continue
		}
		ids = append(ids, id)
	}
	if l.path == "" {
		return nil
	}
	data, err := json.Marshal(ids)
	if err != nil {
		return err
	}
	return writeFileAtomic(l.path, data, 0o600, 0o700)
}

func (s *webSignIn) sign(id string) string {
	mac := hmac.New(sha256.New, s.SessionKey)
	mac.Write([]byte(id))
	return base64.RawURLEncoding.EncodeToString(mac.Sum(nil))
}

func randomBytes(n int) []byte {
	b := make([]byte, n)
	_, _ = rand.Read(b) // never fails, per crypto/rand
	return b
}

// setWebPassword asks for the password on the terminal, or reads it from the
// first line of input when that isn't one, and saves it to the profile.
func setWebPassword(in *os.File, out io.Writer) error {
	password, err := readNewPassword(in, out)
	if err != nil {
		return err
	}
	s, err := newWebSignIn(password)
	if err != nil {
		return err
	}
	if err := s.save(webSignInPath()); err != nil {
		return err
	}
	_, _ = fmt.Fprintln(out, "Password set. Restart meron-web if it's running.")
	return nil
}

func readNewPassword(in *os.File, out io.Writer) (string, error) {
	fd := int(in.Fd())
	if !term.IsTerminal(fd) {
		line, err := bufio.NewReader(in).ReadString('\n')
		if err != nil && line == "" {
			return "", fmt.Errorf("read password: %w", err)
		}
		return strings.TrimRight(line, "\r\n"), nil
	}
	_, _ = fmt.Fprint(out, "New password: ")
	first, err := term.ReadPassword(fd)
	_, _ = fmt.Fprintln(out)
	if err != nil {
		return "", err
	}
	_, _ = fmt.Fprint(out, "Once more: ")
	second, err := term.ReadPassword(fd)
	_, _ = fmt.Fprintln(out)
	if err != nil {
		return "", err
	}
	if string(first) != string(second) {
		return "", errors.New("the passwords don't match")
	}
	return string(first), nil
}

// signInGate lets signed-in requests through to next and shows everyone else
// the sign-in page.
type signInGate struct {
	signIn    *webSignIn
	signedOut *signedOutSessions
	next      http.Handler
	// A demo's password, shown on the sign-in page.
	demoPassword string
	// Checks run one at a time: each takes a noticeable moment by design,
	// which keeps password guessing slow. One that comes in meanwhile is
	// turned away rather than queued.
	checking sync.Mutex
	// The connections each session keeps open (Wails's events), closed when
	// it signs out.
	connsMu sync.Mutex
	conns   map[string]map[net.Conn]bool
}

func (g *signInGate) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	switch r.URL.Path {
	case "/health":
		g.next.ServeHTTP(w, r)
		return
	case signInPath:
		g.serveSignIn(w, r)
		return
	case signOutPath:
		g.serveSignOut(w, r)
		return
	}
	if r.Method == http.MethodGet && isMailFrameScript(r.URL.Path) {
		g.next.ServeHTTP(w, r)
		return
	}
	if id, ok := g.signedIn(r); ok {
		g.pass(w, r, id)
	} else if r.Method == http.MethodGet && strings.Contains(r.Header.Get("Accept"), "text/html") {
		http.Redirect(w, r, signInPath, http.StatusSeeOther)
	} else {
		http.Error(w, http.StatusText(http.StatusUnauthorized), http.StatusUnauthorized)
	}
}

// isMailFrameScript tells the script inside each mail's frame, which the frame
// asks for without the session: its origin isn't the app's (vite.config.js). It
// is the same for everyone.
func isMailFrameScript(name string) bool {
	return strings.HasPrefix(name, "/assets/mail-frame-") && path.Clean(name) == name && path.Dir(name) == "/assets" && path.Ext(name) == ".js"
}

func (g *signInGate) signedIn(r *http.Request) (id string, ok bool) {
	cookie, err := r.Cookie(sessionCookieName)
	if err != nil {
		return "", false
	}
	id, ok = g.signIn.session(cookie.Value, time.Now())
	return id, ok && !g.signedOut.has(id)
}

// pass hands a request on, noting a connection it keeps open.
func (g *signInGate) pass(w http.ResponseWriter, r *http.Request, id string) {
	if r.Header.Get("Upgrade") == "" {
		g.next.ServeHTTP(w, r)
		return
	}
	tracked := &hijackTracker{ResponseWriter: w, hijacked: func(conn net.Conn) { g.keep(id, conn) }}
	g.next.ServeHTTP(tracked, r)
	if tracked.conn != nil {
		g.forget(id, tracked.conn)
	}
}

func (g *signInGate) keep(id string, conn net.Conn) {
	g.connsMu.Lock()
	defer g.connsMu.Unlock()
	// Signed out while it was being opened.
	if g.signedOut.has(id) {
		_ = conn.Close()
		return
	}
	if g.conns == nil {
		g.conns = map[string]map[net.Conn]bool{}
	}
	if g.conns[id] == nil {
		g.conns[id] = map[net.Conn]bool{}
	}
	g.conns[id][conn] = true
}

func (g *signInGate) forget(id string, conn net.Conn) {
	g.connsMu.Lock()
	defer g.connsMu.Unlock()
	delete(g.conns[id], conn)
	if len(g.conns[id]) == 0 {
		delete(g.conns, id)
	}
}

func (g *signInGate) closeConnections(id string) {
	g.connsMu.Lock()
	defer g.connsMu.Unlock()
	for conn := range g.conns[id] {
		_ = conn.Close()
	}
	delete(g.conns, id)
}

// hijackTracker tells when the proxy takes over a connection.
type hijackTracker struct {
	http.ResponseWriter
	hijacked func(net.Conn)
	conn     net.Conn
}

func (t *hijackTracker) Hijack() (net.Conn, *bufio.ReadWriter, error) {
	conn, rw, err := http.NewResponseController(t.ResponseWriter).Hijack()
	if err == nil {
		t.conn = conn
		t.hijacked(conn)
	}
	return conn, rw, err
}

func (t *hijackTracker) Unwrap() http.ResponseWriter { return t.ResponseWriter }

// serveSignOut ends the session for good: its cookie is dropped and put on the
// signed-out list, and its open connections are closed.
func (g *signInGate) serveSignOut(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		w.Header().Set("Allow", "POST")
		http.Error(w, http.StatusText(http.StatusMethodNotAllowed), http.StatusMethodNotAllowed)
		return
	}
	// Another site can't sign people out either.
	if site := r.Header.Get("Sec-Fetch-Site"); site != "" && site != "same-origin" {
		http.Error(w, http.StatusText(http.StatusForbidden), http.StatusForbidden)
		return
	}
	if id, ok := g.signedIn(r); ok {
		if err := g.signedOut.add(id, time.Now()); err != nil {
			// Signed out until the next restart all the same.
			log.Printf("web version: keep signed-out session: %v", err)
		}
		g.closeConnections(id)
	}
	http.SetCookie(w, sessionCookie(r, "", -1))
	// Pictures and attachments the browser kept. Browsers heed this over HTTPS
	// and on localhost only. The page clears its own storage (webSignOut.ts).
	w.Header().Set("Clear-Site-Data", `"cache"`)
	http.Redirect(w, r, signInPath, http.StatusSeeOther)
}

func sessionCookie(r *http.Request, value string, maxAge int) *http.Cookie {
	return &http.Cookie{
		Name:     sessionCookieName,
		Value:    value,
		Path:     "/",
		MaxAge:   maxAge,
		HttpOnly: true,
		Secure:   r.TLS != nil || r.Header.Get("X-Forwarded-Proto") == "https",
		SameSite: http.SameSiteStrictMode,
	}
}

func (g *signInGate) serveSignIn(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		renderSignInPage(w, http.StatusOK, signInPageData{DemoPassword: g.demoPassword})
	case http.MethodPost:
		// Only this page's own form signs in, not one on another site.
		if site := r.Header.Get("Sec-Fetch-Site"); site != "" && site != "same-origin" {
			http.Error(w, http.StatusText(http.StatusForbidden), http.StatusForbidden)
			return
		}
		if !g.checking.TryLock() {
			http.Error(w, http.StatusText(http.StatusTooManyRequests), http.StatusTooManyRequests)
			return
		}
		matches := g.signIn.passwordMatches(r.PostFormValue("password"))
		g.checking.Unlock()
		if !matches {
			renderSignInPage(w, http.StatusUnauthorized, signInPageData{WrongPassword: true, DemoPassword: g.demoPassword})
			return
		}
		http.SetCookie(w, sessionCookie(r, g.signIn.newSession(time.Now()), int(sessionLifetime/time.Second)))
		http.Redirect(w, r, "/", http.StatusSeeOther)
	default:
		w.Header().Set("Allow", "GET, POST")
		http.Error(w, http.StatusText(http.StatusMethodNotAllowed), http.StatusMethodNotAllowed)
	}
}

var signInPage = template.Must(template.New("sign-in").Parse(`<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Sign in – Meron</title>
<style>
  :root { color-scheme: light dark; font-family: system-ui, sans-serif; }
  body { display: grid; place-items: center; min-height: 100vh; margin: 0; }
  form { display: grid; gap: 0.75rem; width: min(20rem, 90vw); }
  h1 { font-size: 1.5rem; margin: 0 0 0.5rem; }
  input, button { font: inherit; padding: 0.5rem 0.75rem; border-radius: 0.5rem; }
  p { margin: 0; }
  p[role=alert] { color: #c01c28; }
  code { user-select: all; }
</style>
<form method="post" action="/sign-in">
  <h1>Meron</h1>
  {{with .DemoPassword}}<p>This demo is shared by everyone who visits. Its password is <code>{{.}}</code>.</p>{{end}}
  <input type="password" name="password" placeholder="Password" aria-label="Password" autocomplete="current-password" {{with .DemoPassword}}value="{{.}}" {{end}}autofocus required>
  {{if .WrongPassword}}<p role="alert">Wrong password.</p>{{end}}
  <button type="submit">Sign in</button>
</form>
</html>
`))

type signInPageData struct {
	WrongPassword bool
	DemoPassword  string
}

func renderSignInPage(w http.ResponseWriter, status int, data signInPageData) {
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = signInPage.Execute(w, data)
}

// startWebFront listens where the web version is served (WAILS_SERVER_HOST and
// WAILS_SERVER_PORT, localhost:8080 by default) and moves Wails to a private
// port behind it.
func startWebFront(options *application.ServerOptions) error {
	signIn, err := webFrontSignIn()
	if err != nil {
		return err
	}
	signedOut, err := loadSignedOutSessions(signedOutSessionsPath())
	if err != nil {
		return err
	}
	public, err := net.Listen("tcp", publicWebAddress(os.Getenv))
	if err != nil {
		return err
	}
	private, err := freeLoopbackPort()
	if err != nil {
		_ = public.Close()
		return err
	}
	// Wails now always listens on loopback, so it checks the Host header of
	// every request. A host name it was told to listen on is trusted too.
	if host := os.Getenv("WAILS_SERVER_HOST"); boundToName(host) {
		options.WebSocketOriginPatterns = append(options.WebSocketOriginPatterns, host)
	}
	options.Host, options.Port = "127.0.0.1", private
	_ = os.Unsetenv("WAILS_SERVER_HOST")
	_ = os.Unsetenv("WAILS_SERVER_PORT")

	server := &http.Server{
		Handler: &signInGate{
			signIn: signIn, signedOut: signedOut, demoPassword: webDemoPassword,
			next: webFrontProxy(fmt.Sprintf("127.0.0.1:%d", private)),
		},
		ReadHeaderTimeout: 10 * time.Second,
		IdleTimeout:       120 * time.Second,
	}
	log.Printf("web version listening on http://%s", public.Addr())
	go func() {
		if err := server.Serve(public); err != nil {
			log.Fatalf("web version: %v", err)
		}
	}()
	return nil
}

// webFrontSignIn is the password set with --set-password, or a demo's, which
// is kept only while it runs: each start signs everyone out.
func webFrontSignIn() (*webSignIn, error) {
	if webDemoPassword != "" {
		return newWebSignIn(webDemoPassword)
	}
	return loadWebSignIn(webSignInPath())
}

func publicWebAddress(getenv func(string) string) string {
	host, port := getenv("WAILS_SERVER_HOST"), getenv("WAILS_SERVER_PORT")
	if host == "" {
		host = "localhost"
	}
	if port == "" {
		port = "8080"
	}
	return net.JoinHostPort(host, port)
}

// boundToName tells whether host is a name, rather than localhost or an
// IP address, which Wails trusts anyway.
func boundToName(host string) bool {
	host = strings.Trim(host, "[]")
	return host != "" && !strings.EqualFold(host, "localhost") && net.ParseIP(host) == nil
}

// freeLoopbackPort finds a port for Wails, which opens its listener itself.
func freeLoopbackPort() (int, error) {
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return 0, err
	}
	port := l.Addr().(*net.TCPAddr).Port
	return port, l.Close()
}

// webFrontProxy passes requests on to Wails as they came, Host header included,
// so Wails still checks where they come from (MERON_WEB_ORIGINS).
func webFrontProxy(address string) http.Handler {
	target := &url.URL{Scheme: "http", Host: address}
	return &httputil.ReverseProxy{
		Rewrite: func(r *httputil.ProxyRequest) {
			r.SetURL(target)
			r.Out.Host = r.In.Host
		},
		FlushInterval: -1,
	}
}
