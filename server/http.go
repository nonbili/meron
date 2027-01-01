package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"html/template"
	"io"
	"log"
	"net"
	"net/http"
	"net/netip"
	"net/url"
	"os"
	"path"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"
)

const sessionCookie = "meron_session"

// allowedMethod reports whether a client may have the user's worker run
// method: a ping, one of the core's commands its manifest offers
// (workerCommands, generated from meron-core/src/commands/manifest.rs), or
// where mailboxes may be on any server, one of anyHostCommands; feedCommands
// too. Everything else is refused, but what the gateway answers itself: account management
// above all (accountCommands).
func (s *Server) allowedMethod(method string) bool {
	return method == "ping" || workerCommands[method] || feedCommands[method] ||
		(s.cfg.MailboxHosts == mailboxHostsAny && anyHostCommands[method])
}

// anyHostCommands are the core commands the manifest refuses that a worker
// runs where mailboxes may be on servers of the user's choosing, which it
// reaches as its guard allows: showing a server's certificate, to pin, and
// the servers an address suggests, its HTTP lookups guarded too.
var anyHostCommands = map[string]bool{
	"account.probeCert":    true,
	"account.autodiscover": true,
}

// fileError reports a failure with the user's files: the message of one
// meant for them, a generic one for the rest, which may name server paths.
func fileError(w http.ResponseWriter, method string, err error) {
	var message *userError
	switch {
	case errors.As(err, &message):
		apiError(w, http.StatusUnprocessableEntity, message.Error())
	case errors.Is(err, errBusy):
		apiError(w, http.StatusServiceUnavailable, err.Error())
	default:
		log.Printf("call %s: %v", method, err)
		apiError(w, http.StatusInternalServerError, "could not handle the file")
	}
}

// callTimeout is how long the gateway waits for a worker's answer. A send
// gets as long as the core may take: SMTP can't take a message back, so
// giving up early would only report as failed (and invite a resend of) a
// message the core goes on to deliver. The core bounds each SMTP step
// itself (60s per command, 300s for DATA), and an encrypted send makes one
// delivery per Bcc. An invitation reply is mailed the same way.
func callTimeout(method string) time.Duration {
	if delivers[method] {
		return 30 * time.Minute
	}
	return 2 * time.Minute
}

// delivers are the commands that hand a message to SMTP, which can't take it
// back once it starts.
var delivers = map[string]bool{
	"mail.send":      true,
	"mail.react":     true,
	"invite.respond": true,
	outboxRun:        true,
}

// gatewayAnswers are the frontend commands the gateway answers itself: what
// the desktop app learns from its own machine.
var gatewayAnswers = map[string]func(cfg Config) any{
	// Mailboxes are the only accounts a page adds, removes or reconnects
	// (accounts.go), and there is no local database, log or core binary to
	// show.
	"system.check": func(cfg Config) any {
		anyHost := cfg.MailboxHosts == mailboxHostsAny
		return map[string]any{
			"platform":    "web",
			"mail_engine": "meron_mail",
			"meron_mail": map[string]any{
				"configured":  true,
				"available":   true,
				"server_path": "",
			},
			"gmail_oauth_configured":   anyHost,
			"outlook_oauth_configured": anyHost,
			"database_path":            "",
			"accounts_locked":          true,
			"mailboxes_addable":        true,
			"mailbox_hosts":            cfg.MailboxHosts,
			// Feed accounts are the worker's own (feeds.go).
			"feeds": true,
			// They are fetched as they fall due, with no app asking.
			"feeds_scheduled": cfg.Background,
			// Mail to send later goes while its user is away (outbox.go).
			"send_later": cfg.Background,
			// AI assistants are given access here (mcp.go).
			"mcp": !cfg.NoMCP,
		}
	},
}

type Server struct {
	cfg      Config
	sessions *Sessions
	// devices are the sessions of devices apps signed in on, by bearer
	// token (/api/sign-in); nil takes none.
	devices *Sessions
	users   *Users
	pool    *Pool
	events  *Hub
	// watchers watches the mail of sessions with a page open; nil watches
	// nothing.
	watchers *Watchers
	// byClient counts a client's sign-ins, bySite those of an IPv6 site's
	// clients together, byClientEmail a client's sign-ins as one address, and
	// failedByEmail an address's failed sign-ins from anywhere, past many of
	// which wary counts each client's (signinlimits.go).
	byClient      *limiter
	bySite        *limiter
	byClientEmail *limiter
	failedByEmail *limiter
	wary          *limiter
	// inflight bounds each user's API calls at once; uploads, their uploads.
	inflight, uploads *perUser
	// login checks a sign-in against the mail server.
	login func(ctx context.Context, email, password string) error
	// guard is where the gateway connects for users' mailboxes.
	guard *netGuard
	// checkMailbox signs in to an account's mail server as it is added.
	checkAccount func(ctx context.Context, account MailAccount, password string) error
	// background keeps users' secrets for background work, pushes their
	// devices to push new mail to, and pusher pushes it; all nil while
	// background work is off.
	background *Background
	// oauth are the OAuth sign-ins under way (oauth.go).
	oauth  oauthAttempts
	pushes *Pushes
	pusher *pusher
	// outbox keeps when users' mail to send later is due (outbox.go).
	outbox *Outbox
	// syncs are the background syncs under way; polled, when each mailbox
	// no watch covers was last polled (pollUncovered).
	syncs  coalesce
	pollMu sync.Mutex
	polled map[string]time.Time
	// mcp has users' MCP clients; nil while they may have none.
	mcp *MCP
	// chats runs users' chat accounts; nil where chat isn't offered.
	chats *Chats
	// chatPushes keeps each device's pushes of chat messages in order.
	chatPushes queues
	// reminders has whose tasks and events are reminded of, and when.
	reminders *Reminders
	// feeds has when users' feeds are due (feeds.go).
	feeds *Feeds
	// neverEnded is the end of the sessions background work runs as.
	neverEnded chan struct{}
	// syncEnds hands the end of an INBOX's sync to a background sync waiting
	// for it; lifecycles order each user's background work's changes.
	syncEnds   waits
	lifecycles [64]sync.Mutex
}

func newServer(cfg Config, sessions *Sessions, users *Users, pool *Pool, events *Hub) *Server {
	srv := &Server{
		cfg:           cfg,
		sessions:      sessions,
		users:         users,
		pool:          pool,
		events:        events,
		watchers:      newWatchers(cfg.MaxWatchers, events.publish),
		byClient:      newLimiter(maxClientSignIns, signInWindow),
		bySite:        newLimiter(maxSiteSignIns, signInWindow),
		byClientEmail: newLimiter(maxClientNameSignIns, signInWindow),
		failedByEmail: newLimiter(maxNameFailures, signInWindow),
		wary:          newLimiter(maxWaryNameSignIns, signInWindow),
		inflight:      newPerUser(32),
		uploads:       newPerUser(4),
		login: func(ctx context.Context, email, password string) error {
			return checkIMAPLogin(ctx, nil, cfg.IMAP, email, password)
		},
		guard:      newNetGuard(cfg),
		neverEnded: make(chan struct{}),
		reminders:  newReminders(),
	}
	srv.checkAccount = func(ctx context.Context, account MailAccount, password string) error {
		return checkIMAPLogin(ctx, srv.guard, account.IMAP, account.user(), password)
	}
	srv.watchers.dial = func(ctx context.Context, server Endpoint, user string, secret imapSecret) (imapConn, error) {
		return dialIMAP(ctx, srv.guard, server, user, secret)
	}
	srv.watchers.accessToken = srv.accessToken
	if cfg.Chat {
		srv.chats = newChats(cfg, pool.keys, users, events)
		srv.chats.onEvent = srv.chatEvent
	}
	pool.onSecrets = srv.keepRenewed
	pool.onEvent = srv.workerEvent
	pool.timeZone = users.timeZone
	pool.latest = srv.latestSecret
	srv.watchers.rejected = srv.passwordRefused
	srv.watchers.changed = srv.mailChanged
	return srv
}

// recheckEvery is how often a session's password is tried on the mail
// server again: one changed there, or a mailbox closed, signs it out.
const recheckEvery = 24 * time.Hour

// recheckRetry is how soon a check the mail server couldn't answer is tried
// again.
const recheckRetry = 5 * time.Minute

// recheck tries session's password on the mail server, in the background,
// if it is due.
func (s *Server) recheck(session *Session) {
	session.checkMu.Lock()
	due := !session.checking && time.Since(session.checked) >= recheckEvery
	if due {
		session.checking = true
	}
	session.checkMu.Unlock()
	// A user of the gateway's own signs in with no mailbox to try.
	if !due || session.Credentials == nil || s.cfg.SignIn == signInLocal {
		return
	}
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
		defer cancel()
		err := errBadCredentials
		raw, secretErr := session.Credentials.Secrets(ctx, mailAccount)
		var secret struct {
			Password string `json:"password"`
		}
		if secretErr == nil && json.Unmarshal(raw, &secret) == nil && secret.Password != "" {
			err = s.login(ctx, session.Email, secret.Password)
		}
		session.checkMu.Lock()
		session.checking = false
		session.checked = time.Now()
		if err != nil && !errors.Is(err, errBadCredentials) {
			// A server that can't be reached, or can't sign in now, is
			// asked again in a while, not at every request.
			session.checked = session.checked.Add(-recheckEvery + recheckRetry)
		}
		session.checkMu.Unlock()
		if errors.Is(err, errBadCredentials) {
			s.passwordRefused(session)
		}
	}()
}

// passwordRefused signs out a session whose password the mail server no
// longer takes, and stops the worker it may have started with it.
func (s *Server) passwordRefused(session *Session) {
	log.Printf("session of %s: the mail server refused its password; signed out", shortUser(session.User))
	s.sessions.endSession(session)
	if s.devices != nil {
		s.devices.endSession(session)
	}
	if s.mcp != nil {
		s.mcp.sessions.endSession(session)
	}
	if device, ok := s.pushDevice(session); ok && s.pushes != nil {
		_ = s.unregisterPush(session.User, device, "")
	}
	s.pool.Stop(session.User)
}

func (s *Server) routes() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET "+healthPath, health)
	mux.HandleFunc("GET /sign-in", s.signInPage)
	mux.HandleFunc("POST /sign-in", s.signIn)
	mux.HandleFunc("POST /sign-out", s.signOut)
	mux.HandleFunc("GET /api/info", s.info)
	mux.HandleFunc("POST /api/sign-in", s.deviceSignIn)
	mux.HandleFunc("POST /api/sign-out", s.deviceSignOut)
	mux.HandleFunc("POST /api/call", s.call)
	mux.HandleFunc("GET /api/events", s.eventStream)
	for _, method := range []string{http.MethodPost, http.MethodGet, http.MethodDelete} {
		mux.HandleFunc(method+" /mcp", s.mcpEndpoint)
	}
	mux.HandleFunc("PUT /mcp/uploads/{id}", s.mcpUploadEndpoint)
	mux.HandleFunc("POST /mcp/uploads/{id}", s.mcpUploadEndpoint)
	mux.HandleFunc("GET /media/", s.media)
	mux.HandleFunc("POST /composer/upload", s.composerUpload)
	mux.HandleFunc("GET /", s.app)
	return headers(mux)
}

// headers keeps every gateway page out of other sites' frames and sniffing.
func headers(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		h := w.Header()
		h.Set("X-Content-Type-Options", "nosniff")
		// same-origin, not no-referrer: that makes a form post's Origin "null".
		h.Set("Referrer-Policy", "same-origin")
		h.Set("X-Frame-Options", "DENY")
		if r.TLS != nil {
			// Served over HTTPS by the gateway itself, never over plain HTTP
			// from now on. Behind a proxy, the proxy says so.
			h.Set("Strict-Transport-Security", "max-age=63072000")
		}
		next.ServeHTTP(w, r)
	})
}

// session is the session a request comes from: a device's, when it carries a
// bearer token, whatever cookie it also has, or else a browser's.
func (s *Server) session(r *http.Request) (*Session, bool) {
	if token, ok := bearerToken(r); ok {
		if s.devices == nil || token == "" {
			return nil, false
		}
		session, ok := s.devices.get(token)
		if ok {
			s.recheck(session)
		}
		return session, ok
	}
	cookie, err := r.Cookie(sessionCookie)
	if err != nil {
		return nil, false
	}
	session, ok := s.sessions.get(cookie.Value)
	if ok {
		s.recheck(session)
	}
	return session, ok
}

// sameOrigin refuses a request another site's page sent: a browser names the
// page's origin on every POST, and it has to be this gateway.
func sameOrigin(r *http.Request) bool {
	origin := r.Header.Get("Origin")
	if origin == "" {
		// Browsers that leave it out of a same-origin request still send
		// Sec-Fetch-Site; anything else isn't a browser carrying a cookie.
		site := r.Header.Get("Sec-Fetch-Site")
		return site == "" || site == "same-origin"
	}
	// A browser that also says where the request came from must say the
	// same site: http://host:port isn't the same origin as https://host:port.
	if site := r.Header.Get("Sec-Fetch-Site"); site != "" && site != "same-origin" {
		return false
	}
	u, err := url.Parse(origin)
	if err != nil || u.Host != r.Host {
		return false
	}
	// Served over HTTPS here, a page served over plain HTTP at the same
	// address is another origin. Behind a proxy, the proxy terminates TLS.
	return r.TLS == nil || u.Scheme == "https"
}

// bodyTimeout bounds how long a small request body may take to arrive, so a
// client that sends headers and then nothing doesn't hold its handler.
const bodyTimeout = 15 * time.Second

func readBodyBefore(w http.ResponseWriter, timeout time.Duration) {
	_ = http.NewResponseController(w).SetReadDeadline(time.Now().Add(timeout))
}

var signInTemplate = template.Must(template.New("sign-in").Parse(`<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Sign in · Meron</title>
<style>
body{font:15px system-ui,sans-serif;display:grid;place-items:center;min-height:100vh;margin:0;background:#f6f6f4;color:#222}
form{display:grid;gap:12px;width:min(320px,90vw);padding:28px;background:#fff;border-radius:12px;box-shadow:0 1px 4px #0002}
h1{font-size:20px;margin:0 0 4px}
input,button{font:inherit;padding:9px 10px;border-radius:8px;border:1px solid #ccc}
button{background:#222;color:#fff;border:0;cursor:pointer}
p{margin:0;color:#b00020}
</style>
</head>
<body>
<form method="post" action="/sign-in">
<h1>Sign in to Meron</h1>
{{if .Error}}<p role="alert">{{.Error}}</p>{{end}}
{{if .Local}}<input name="email" type="text" autocomplete="username" autocapitalize="none" placeholder="User name" value="{{.Email}}" required autofocus>{{else}}<input name="email" type="email" autocomplete="username" placeholder="Email" value="{{.Email}}" required autofocus>{{end}}
<input name="password" type="password" autocomplete="current-password" placeholder="Password" required>
<button type="submit">Sign in</button>
</form>
</body>
</html>
`))

func (s *Server) signInPage(w http.ResponseWriter, r *http.Request) {
	s.renderSignIn(w, http.StatusOK, "", "")
}

func (s *Server) renderSignIn(w http.ResponseWriter, status int, email, message string) {
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = signInTemplate.Execute(w, struct {
		Email, Error string
		Local        bool
	}{email, message, s.cfg.SignIn == signInLocal})
}

func (s *Server) signIn(w http.ResponseWriter, r *http.Request) {
	if !sameOrigin(r) {
		http.Error(w, "cross-site request refused", http.StatusForbidden)
		return
	}
	readBodyBefore(w, bodyTimeout)
	r.Body = http.MaxBytesReader(w, r.Body, 8<<10)
	email := strings.TrimSpace(r.PostFormValue("email"))
	password := r.PostFormValue("password")
	user, name, status, message := s.checkSignIn(r, email, password)
	if user == nil {
		s.renderSignIn(w, status, email, message)
		return
	}
	id := s.sessions.createFor(user, name, "", password)
	s.signedIn(s.sessions, id)
	s.setSessionCookie(w, id, time.Time{})
	s.markKnown(w, name)
	http.Redirect(w, r, "/", http.StatusSeeOther)
}

// setSessionCookie gives a browser its session's cookie: kept until expires,
// or, when that is zero, until the browser closes.
func (s *Server) setSessionCookie(w http.ResponseWriter, id string, expires time.Time) {
	http.SetCookie(w, &http.Cookie{
		Name:     sessionCookie,
		Value:    id,
		Path:     "/",
		Expires:  expires,
		HttpOnly: true,
		Secure:   !s.cfg.InsecureCookies,
		SameSite: http.SameSiteLaxMode,
	})
}

// checkSignIn tries a sign-in as name with password, under the sign-in rate
// limits, and returns the user and name as their sessions keep it, or the
// status and message to answer with.
func (s *Server) checkSignIn(r *http.Request, name, password string) (user *User, as string, status int, message string) {
	if name == "" || password == "" || len(name) > 320 || len(password) > 1024 {
		return nil, "", http.StatusBadRequest, s.signInPrompt()
	}
	client, address := s.clientIP(r), normalizeEmail(name)
	notFailed, ok := s.admitAttempt(r, address, s.knownBrowser(r, name))
	if !ok {
		return nil, "", http.StatusTooManyRequests, "Too many attempts. Try again later."
	}
	user, err := s.authenticate(r.Context(), name, password)
	if !errors.Is(err, errBadCredentials) {
		notFailed()
	}
	switch {
	case errors.Is(err, errBadCredentials):
		// For the administrator, and fail2ban: who tried, and a tag for the
		// name tried, never the name, which may be a password typed in the
		// wrong field.
		log.Printf("sign-in failed from %s as %s", client, s.users.keys.logTag(address))
		if s.cfg.SignIn == signInLocal {
			return nil, "", http.StatusUnauthorized, "Wrong user name or password."
		}
		return nil, "", http.StatusUnauthorized, "Wrong email or password."
	case errors.Is(err, errMailServer):
		return nil, "", http.StatusBadGateway, "The mail server can't be reached. Try again later."
	case err != nil:
		log.Printf("sign-in: %v", err)
		return nil, "", http.StatusInternalServerError, "Something went wrong. Try again later."
	}
	if s.cfg.SignIn == signInLocal {
		// Kept as the index has it: a stored session finds its user by it.
		name = normalizeUserName(name)
	}
	return user, name, http.StatusOK, ""
}

func (s *Server) signInPrompt() string {
	if s.cfg.SignIn == signInLocal {
		return "Enter your user name and password."
	}
	return "Enter your email and password."
}

// authenticate returns the user who signs in as name with password: a user
// of the gateway's own, or the one a mailbox on the mail server leads to,
// created on its first sign-in. errBadCredentials is a wrong name or
// password; errMailServer, a mail server that can't say.
func (s *Server) authenticate(ctx context.Context, name, password string) (*User, error) {
	if s.cfg.SignIn == signInLocal {
		return s.users.signInLocal(name, password)
	}
	ctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	if err := s.login(ctx, name, password); err != nil {
		if errors.Is(err, errBadCredentials) {
			return nil, err
		}
		log.Printf("sign-in: %v", err)
		return nil, errMailServer
	}
	user, err := s.users.signIn(s.cfg, name)
	if err != nil {
		return nil, fmt.Errorf("user record: %w", err)
	}
	return user, nil
}

func (s *Server) signOut(w http.ResponseWriter, r *http.Request) {
	if !sameOrigin(r) {
		http.Error(w, "cross-site request refused", http.StatusForbidden)
		return
	}
	if cookie, err := r.Cookie(sessionCookie); err == nil {
		device := browserPush + s.sessions.fileID(cookie.Value)
		if user := s.sessions.remove(cookie.Value); user != "" {
			s.pool.Stop(user)
			if s.pushes != nil {
				_ = s.unregisterPush(user, device, "")
			}
		}
	}
	http.SetCookie(w, &http.Cookie{
		Name:     sessionCookie,
		Value:    "",
		Path:     "/",
		MaxAge:   -1,
		HttpOnly: true,
		Secure:   !s.cfg.InsecureCookies,
		SameSite: http.SameSiteLaxMode,
	})
	http.Redirect(w, r, "/sign-in", http.StatusSeeOther)
}

// clientIP is the address a request came from, for rate limits: behind a
// trusted proxy, the last address in X-Forwarded-For no trusted proxy added.
func (s *Server) clientIP(r *http.Request) string {
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		host = r.RemoteAddr
	}
	if !s.trusted(host) {
		return host
	}
	hops := strings.Split(strings.Join(r.Header.Values("X-Forwarded-For"), ","), ",")
	for i := len(hops) - 1; i >= 0; i-- {
		hop := strings.TrimSpace(hops[i])
		if hop == "" {
			continue
		}
		addr, ok := forwardedAddr(hop)
		if !ok {
			// Unreadable: count it against the last proxy that vouched for it.
			return host
		}
		if !s.trusted(addr) {
			return addr
		}
		host = addr
	}
	return host
}

// forwardedAddr reads an X-Forwarded-For entry, with or without a port, as a
// canonical IP address.
func forwardedAddr(hop string) (string, bool) {
	if addrPort, err := netip.ParseAddrPort(hop); err == nil {
		return addrPort.Addr().Unmap().String(), true
	}
	if inner, ok := strings.CutPrefix(hop, "["); ok {
		if hop, ok = strings.CutSuffix(inner, "]"); !ok {
			return "", false
		}
	}
	addr, err := netip.ParseAddr(hop)
	if err != nil {
		return "", false
	}
	return addr.Unmap().String(), true
}

func (s *Server) trusted(host string) bool {
	addr, err := netip.ParseAddr(host)
	if err != nil {
		return false
	}
	addr = addr.Unmap()
	for _, prefix := range s.cfg.TrustedProxies {
		if prefix.Contains(addr) {
			return true
		}
	}
	return false
}

func writeJSON(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(value)
}

func apiError(w http.ResponseWriter, status int, message string) {
	writeJSON(w, status, map[string]string{"error": message})
}

// call runs one core method for the signed-in user. It takes a custom header
// a cross-site form can't send, and that a cross-site script can't send
// without a CORS preflight this gateway never grants.
func (s *Server) call(w http.ResponseWriter, r *http.Request) {
	if !fromApp(r) && (r.Header.Get("X-Meron-Request") != "1" || !sameOrigin(r)) {
		apiError(w, http.StatusForbidden, "cross-site request refused")
		return
	}
	session, ok := s.session(r)
	if !ok {
		apiError(w, http.StatusUnauthorized, "signed out")
		return
	}
	var request struct {
		Method string          `json:"method"`
		Params json.RawMessage `json:"params"`
	}
	readBodyBefore(w, bodyTimeout)
	r.Body = http.MaxBytesReader(w, r.Body, 1<<20)
	if err := json.NewDecoder(r.Body).Decode(&request); err != nil {
		apiError(w, http.StatusBadRequest, "bad request")
		return
	}
	if answer, ok := gatewayAnswers[request.Method]; ok {
		cfg := s.cfg
		// As it is for this user: theirs may be off alone.
		if allowed, err := s.users.backgroundAllowed(session.User, cfg.Background); err != nil {
			log.Printf("%s of %s: %v", request.Method, shortUser(session.User), err)
		} else {
			cfg.Background = allowed
		}
		writeJSON(w, http.StatusOK, map[string]any{"result": answer(cfg)})
		return
	}
	if len(request.Params) > 0 && request.Params[0] != '{' {
		apiError(w, http.StatusBadRequest, "params must be an object")
		return
	}
	if len(request.Params) == 0 {
		request.Params = json.RawMessage("{}")
	}
	removesFeeds := request.Method == "account.remove" && namesFeedAccount(request.Params)
	if (accountCommands[request.Method] && !removesFeeds) || (s.cfg.MailboxHosts == mailboxHostsAny && oauthCommands[request.Method]) {
		s.accountCommand(w, r, session, request.Method, request.Params)
		return
	}
	if pushCommands[request.Method] {
		s.pushCommand(w, r, session, request.Method, request.Params)
		return
	}
	if userCommands[request.Method] {
		s.userCommand(w, session, request.Params)
		return
	}
	if mcpCommands[request.Method] && s.mcp != nil {
		s.mcpCommand(w, r, session, request.Method, request.Params)
		return
	}
	if chatCommands[request.Method] && s.chats != nil {
		s.chatCommand(w, r, session, request.Method, request.Params)
		return
	}
	// The user's cache: where their mail's files and uploads are.
	profile := cacheDir(s.cfg.Cache, session.User)
	if answer, ok := composerAnswers[request.Method]; ok {
		result, err := answer(profile, request.Params)
		if err != nil {
			fileError(w, request.Method, err)
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"result": result})
		return
	}
	if !removesFeeds && !s.allowedMethod(request.Method) {
		apiError(w, http.StatusForbidden, "not available")
		return
	}
	done, ok := s.inflight.take(session.User)
	if !ok {
		apiError(w, http.StatusTooManyRequests, "too many requests at once")
		return
	}
	defer done()
	if delivers[request.Method] {
		// Before its files are read: a wait here holds none in memory.
		delivered, err := s.pool.takeDelivery(r.Context(), session.User)
		if err != nil {
			apiError(w, http.StatusServiceUnavailable, errBusy.Error())
			return
		}
		defer delivered()
	}
	// unanswered is set once the worker was given up on, still at work maybe.
	unanswered := false
	// guestMail is set once the gateway is ready to mail an event's guests.
	guestMail := false
	if schedules[request.Method] {
		if err := s.beginSchedule(r.Context(), session, request.Params); err != nil {
			scheduleError(w, session.User, err)
			return
		}
		defer func() { s.endSchedule(session.User, unanswered) }()
	} else if changesOutbox(request.Method) && s.outbox != nil {
		defer s.tendOutbox(session.User)
	} else if mailsGuests[request.Method] && s.invitesByMail(r.Context(), session, request.Params) {
		if err := s.beginGuestMail(r.Context(), session); err != nil {
			scheduleError(w, session.User, err)
			return
		}
		guestMail = true
		defer func() { s.endSchedule(session.User, unanswered) }()
	}
	if carriesAttachments[request.Method] {
		// Every such request is checked (no paths); one naming files reads
		// them in a turn of its own. The core refuses paths from a browser
		// too.
		params, release, err := withAttachmentData(profile, request.Params, func() (func(), error) {
			return acquireAttachmentSend(r.Context(), session.User)
		})
		if err != nil {
			fileError(w, request.Method, err)
			return
		}
		// The turn bounds the files read into memory at once: it ends once
		// they are handed to the worker, not when the mail server is done.
		var once sync.Once
		release = func(release func()) func() { return func() { once.Do(release) } }(release)
		defer release()
		r = r.WithContext(withSent(r.Context(), release))
		request.Params = params
	}
	parent := r.Context()
	readsFeed := readsFeedSettings(request.Method, request.Params)
	feeds := removesFeeds || changesFeeds[request.Method] && !readsFeed
	if delivers[request.Method] || changesOutbox(request.Method) || mailsGuests[request.Method] || feeds {
		// A closed tab must not cut the wait short either: the worker would go
		// idle and stop in the middle of the delivery, or be asked when the
		// outbox is due before it has the message; or its feeds, before it has
		// the one it is adding.
		parent = context.WithoutCancel(parent)
	}
	ctx, cancel := context.WithTimeout(parent, callTimeout(request.Method))
	defer cancel()
	// Handed over, not kept: the worker call drops it once sent.
	params := request.Params
	request.Params = nil
	var pref prefWrite
	if request.Method == "app.prefsSet" {
		_ = json.Unmarshal(params, &pref)
	}
	// The feed account this adds, removes or sets up, for the user's other pages.
	feedAccount := ""
	if removesFeeds || request.Method == "account.setRSSSyncInterval" || request.Method == "account.setRSSRetention" {
		feedAccount = feedAccountParam(params)
	}
	var edited []string
	if editsFeeds[request.Method] && !readsFeed {
		edited = editedFeedAccounts(params)
	}
	result, err := s.pool.Call(ctx, session, request.Method, params)
	unanswered = ctx.Err() != nil && err != nil
	if mailsGuests[request.Method] && !guestMail {
		s.mailGuests(parent, session, result, unanswered)
	}
	var coreErr *CoreError
	if feeds && !errors.As(err, &coreErr) {
		// Unanswered, it may have been done all the same.
		s.feeds.changed(session.User)
	}
	if err == nil {
		s.announceFeeds(session.User, edited)
	}
	switch {
	case err == nil:
		// Where a page is (session_account, session_folder, ...) is its own,
		// written as it moves: not a setting for the others to read.
		if pref.Key != "" && !strings.HasPrefix(pref.Key, "session_") {
			if written, ok := writtenPrefs(pref.Key, result); ok {
				s.announcePref(session.User, written, pref.Session)
			}
			if reminderPrefs[pref.Key] {
				s.remindersChanged(session.User)
			}
		}
		if request.Method == "account.addRSS" {
			feedAccount = addedFeedAccount(result)
		}
		if feedAccount != "" {
			s.announceAccount(session.User, feedAccount)
		}
		writeJSON(w, http.StatusOK, map[string]json.RawMessage{"result": result})
	case errors.As(err, &coreErr):
		apiError(w, http.StatusUnprocessableEntity, coreErr.Message)
	case errors.Is(err, errBusy):
		apiError(w, http.StatusServiceUnavailable, err.Error())
	case errors.Is(err, errSignedOut):
		apiError(w, http.StatusUnauthorized, "signed out")
	case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
		apiError(w, http.StatusGatewayTimeout, "timed out")
	default:
		log.Printf("call %s: %v", request.Method, err)
		apiError(w, http.StatusBadGateway, "worker failed")
	}
}

// prefChangedEvent tells the user's pages and devices that a setting of
// theirs was written, from any of them: each reads it again, but the one that
// wrote it (its session), which has it already.
const prefChangedEvent = "gateway.prefsChanged"

// prefWrite is what app.prefsSet's params say of the setting written.
type prefWrite struct {
	Key     string `json:"key"`
	Session string `json:"session"`
}

// writtenPrefs is the settings app.prefsSet's answer says it wrote: key,
// and the other app's spelling of it where the two apps share it ("paired");
// none where the core dropped the write, an older one of its session's than
// one it has.
func writtenPrefs(key string, result json.RawMessage) ([]string, bool) {
	var answer struct {
		Stale  bool   `json:"stale"`
		Paired string `json:"paired"`
	}
	if json.Unmarshal(result, &answer) != nil || answer.Stale {
		return nil, false
	}
	if answer.Paired != "" {
		return []string{key, answer.Paired}, true
	}
	return []string{key}, true
}

// announcePref sends prefChangedEvent for written settings to the user's
// devices, with the session that wrote them, for it to skip.
func (s *Server) announcePref(user string, keys []string, writer string) {
	line, _ := json.Marshal(map[string]any{
		"event":  prefChangedEvent,
		"detail": map[string]any{"keys": keys, "session": writer},
	})
	s.events.publish(user, line)
}

// streamOpenedEvent starts each event stream.
const streamOpenedEvent = "gateway.streamOpened"

var streamOpenedLine = `{"event":"` + streamOpenedEvent + `","detail":{}}`

// eventStream relays the user's worker events (sync progress, new mail) as
// server-sent events while the page is open.
func (s *Server) eventStream(w http.ResponseWriter, r *http.Request) {
	session, ok := s.session(r)
	if !ok {
		apiError(w, http.StatusUnauthorized, "signed out")
		return
	}
	flusher, ok := w.(http.Flusher)
	if !ok {
		apiError(w, http.StatusInternalServerError, "streaming unsupported")
		return
	}
	var ch chan []byte
	subscribe := func() { ch, ok = s.events.subscribe(session.User) }
	opened := "data: " + streamOpenedLine + "\n\n"
	// again brings what the app's last stream was sent but never brought it.
	var again chan []sentReminder
	reminds := r.URL.Query().Get("reminders") == "1"
	if reminds {
		last, _ := strconv.ParseInt(r.Header.Get("Last-Event-ID"), 10, 64)
		at, missed := s.reminders.missed(session.User, last, subscribe)
		opened = "data: " + streamOpenedLine + "\nid: " + strconv.FormatInt(at, 10) + "\n\n"
		if len(missed) > 0 {
			again = make(chan []sentReminder, 1)
			go func() { again <- s.stillDue(session, missed) }()
		}
	} else {
		subscribe()
	}
	if !ok {
		apiError(w, http.StatusTooManyRequests, "too many open pages")
		return
	}
	defer s.events.unsubscribe(session.User, ch)
	if s.cfg.MaxWatchers > 0 {
		defer s.watchers.attach(session)()
	}
	defer s.feeds.attach(session)()
	if reminds {
		// The app shows reminders: those due while none did come now.
		defer s.reminders.attach(session)()
	}
	w.Header().Set("Content-Type", "text/event-stream")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(http.StatusOK)
	// Opened, or opened again after a drop: what was sent meanwhile is
	// lost, so the page reads again what it must not miss (its accounts).
	if _, err := io.WriteString(w, opened); err != nil {
		return
	}
	flusher.Flush()
	heartbeat := time.NewTicker(25 * time.Second)
	defer heartbeat.Stop()
	for {
		live := ch
		if again != nil {
			// Those missed first: the app names the last it got.
			live = nil
		}
		select {
		case <-r.Context().Done():
			return
		case <-s.events.closed:
			return
		case <-session.Ended():
			return
		case line := <-live:
			if _, err := io.WriteString(w, "data: "+string(line)+"\n\n"); err != nil {
				return
			}
		case missed := <-again:
			again = nil
			for _, sent := range missed {
				if _, err := io.WriteString(w, "data: "+string(sent.line)+"\n\n"); err != nil {
					return
				}
			}
		case <-heartbeat.C:
			if _, err := io.WriteString(w, ": keep-alive\n\n"); err != nil {
				return
			}
		}
		flusher.Flush()
	}
}

var signedInTemplate = template.Must(template.New("signed-in").Parse(`<!DOCTYPE html>
<html lang="en">
<head><meta charset="utf-8"><title>Meron</title></head>
<body>
<p>Signed in as {{.}}. The web app isn't installed on this server.</p>
<form method="post" action="/sign-out"><button type="submit">Sign out</button></form>
</body>
</html>
`))

// appContentSecurityPolicy is desktop's production policy (desktop/csp_prod.go):
// the app's own scripts only, so mail that gets past the frontend's
// sanitising runs nothing on the app's origin. Images and media may come from
// anywhere, as remote content the user lets a message load.
const appContentSecurityPolicy = "default-src 'self'; " +
	"script-src 'self'; " +
	"style-src 'self' 'unsafe-inline'; " +
	"font-src 'self'; " +
	"img-src 'self' data: blob: http: https:; " +
	"media-src 'self' data: blob: http: https:; " +
	"connect-src 'self'; " +
	"object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'"

// pageSecurityPolicy also lets in the script the app writes into each mail's
// frame, which is under the page's policy, by the hash left beside the frontend
// when it was built (desktop/frontend/vite.config.js).
func pageSecurityPolicy(static string) string {
	hash, err := os.ReadFile(filepath.Join(static, "mail-frame.sha256"))
	if err != nil {
		return appContentSecurityPolicy
	}
	return strings.Replace(appContentSecurityPolicy, "script-src 'self'", "script-src 'self' '"+strings.TrimSpace(string(hash))+"'", 1)
}

// app serves the built frontend to signed-in users, and sends everyone else
// to sign in.
func (s *Server) app(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Content-Security-Policy", appContentSecurityPolicy)
	session, ok := s.session(r)
	if !ok {
		// A page load goes to sign in; the app asking whether it is still
		// signed in (lib/webSignOut.ts) gets its answer.
		if r.Method == http.MethodGet && strings.Contains(r.Header.Get("Accept"), "text/html") {
			http.Redirect(w, r, "/sign-in", http.StatusSeeOther)
		} else {
			w.Header().Set("Cache-Control", "no-store")
			http.Error(w, "signed out", http.StatusUnauthorized)
		}
		return
	}
	if s.cfg.Static == "" {
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		w.Header().Set("Cache-Control", "no-store")
		_ = signedInTemplate.Execute(w, session.Email)
		return
	}
	name := path.Clean("/" + r.URL.Path)
	file := filepath.Join(s.cfg.Static, filepath.FromSlash(name))
	if info, err := os.Stat(file); err == nil && !info.IsDir() && name != "/index.html" {
		http.ServeFile(w, r, file)
		return
	}
	// A route of the app, not a file: the app itself, marked as the
	// gateway's so it talks to /api rather than to a desktop app.
	page, err := os.ReadFile(filepath.Join(s.cfg.Static, "index.html"))
	if err != nil {
		http.Error(w, "the web app isn't installed", http.StatusNotFound)
		return
	}
	// It names the user, so the page clears what another left in the browser.
	marker := fmt.Sprintf(`<head><meta name="meron-gateway" content="%s">`, session.User)
	page = bytes.Replace(page, []byte("<head>"), []byte(marker), 1)
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Content-Security-Policy", pageSecurityPolicy(s.cfg.Static))
	w.Header().Set("Cache-Control", "no-store")
	_, _ = w.Write(page)
}
