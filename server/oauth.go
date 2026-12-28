package main

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"math/big"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"time"
)

// A mailbox at Gmail or Outlook.com signs in through its provider's OAuth,
// not with a password. The gateway runs the sign-in with Meron's own OAuth
// client, as the desktop app does, its steps in the user's worker (the core
// builds the address of the provider's page and swaps the code it gives for
// tokens; it reaches the provider's endpoints only):
//
//   - oauth.gmailBegin or oauth.outlookBegin gives the address of the
//     provider's page, for the app to open. Once the user allows Meron there,
//     the provider sends the browser on to a loopback address,
//     http://127.0.0.1:<port>/?state=..&code=.. . The browser is rarely on
//     the gateway's machine, so nothing listens there: an app that can listen
//     on its own device names its address (redirect_uri) and catches the
//     browser there; a web page asks the user for the address the browser
//     ended up on.
//   - oauth.completeRedirect takes that address and finishes the sign-in:
//     the gateway exchanges the code, then adds the mailbox (or reconnects
//     the one the sign-in began for), its tokens kept in the user's vault as
//     a password is. They never go to the app.
//   - oauth.cancelRedirect ends a sign-in the user gave up on.
//
// The core renews the access token as it expires and reports the tokens it
// renewed (worker.secrets), which the gateway keeps (keepRenewed). Offered
// where mailboxes may be on any server (MERON_SERVER_MAILBOX_HOSTS=any).

// oauthCommands are the OAuth sign-in commands the gateway answers itself.
var oauthCommands = map[string]bool{
	"oauth.gmailBegin":       true,
	"oauth.outlookBegin":     true,
	"oauth.completeRedirect": true,
	"oauth.cancelRedirect":   true,
}

// oauthProviders are the mailbox providers by begin command, and how their
// mailboxes sign in.
var oauthProviders = map[string]struct{ provider, auth string }{
	"oauth.gmailBegin":   {"gmail", authGmail},
	"oauth.outlookBegin": {"outlook", authOutlook},
}

// oauthAttemptLife is how long a sign-in waits for its address: time to sign
// in at the provider and paste it.
const oauthAttemptLife = 30 * time.Minute

// oauthAttempt is a sign-in under way: one per user, a new one taking the
// place of the one before.
type oauthAttempt struct {
	provider    string
	auth        string
	state       string
	verifier    string
	redirectURI string
	// account is the mailbox to reconnect; empty adds one.
	account string
	started time.Time
}

type oauthAttempts struct {
	mu     sync.Mutex
	byUser map[string]*oauthAttempt
}

// begin records user's sign-in, ending the one before.
func (a *oauthAttempts) begin(user string, at *oauthAttempt) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.byUser == nil {
		a.byUser = map[string]*oauthAttempt{}
	}
	now := time.Now()
	for other, old := range a.byUser {
		if now.Sub(old.started) > oauthAttemptLife {
			delete(a.byUser, other)
		}
	}
	a.byUser[user] = at
}

// find is user's sign-in under way with state, if any.
func (a *oauthAttempts) find(user, state string) *oauthAttempt {
	a.mu.Lock()
	defer a.mu.Unlock()
	at := a.byUser[user]
	if at == nil || at.state != state || time.Since(at.started) > oauthAttemptLife {
		return nil
	}
	return at
}

// claim ends at, reporting whether it was still under way: only one
// completion uses up a sign-in.
func (a *oauthAttempts) claim(user string, at *oauthAttempt) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.byUser[user] != at {
		return false
	}
	delete(a.byUser, user)
	return true
}

// cancel ends user's sign-in with state, if under way.
func (a *oauthAttempts) cancel(user, state string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if at := a.byUser[user]; at != nil && at.state == state {
		delete(a.byUser, user)
	}
}

var (
	errOAuthAddress  = &userError{"Paste the whole address from the browser's address bar."}
	errOAuthUnknown  = &userError{"That address belongs to no sign-in in progress. Start the sign-in again."}
	errOAuthDeclined = &userError{"Sign-in was declined."}
	errOAuthRedirect = &userError{"The sign-in's return address must be http://127.0.0.1 with a port."}
)

func (s *Server) oauthCommand(r *http.Request, session *Session, creds *userCredentials, method string, params json.RawMessage) (any, error) {
	switch method {
	case "oauth.completeRedirect":
		var request struct {
			URL         string `json:"url"`
			DisplayName string `json:"display_name"`
			SenderName  string `json:"sender_name"`
		}
		if err := json.Unmarshal(params, &request); err != nil {
			return nil, &userError{"bad request"}
		}
		return s.completeOAuth(r.Context(), session, creds, request.URL, request.DisplayName, request.SenderName)
	case "oauth.cancelRedirect":
		var request struct {
			State string `json:"state"`
		}
		if err := json.Unmarshal(params, &request); err != nil {
			return nil, &userError{"bad request"}
		}
		s.oauth.cancel(session.User, request.State)
		return map[string]bool{"ok": true}, nil
	}
	var request struct {
		// ID names a mailbox to reconnect; empty adds one.
		ID          string `json:"id"`
		RedirectURI string `json:"redirect_uri"`
		LoginHint   string `json:"login_hint"`
	}
	if err := json.Unmarshal(params, &request); err != nil {
		return nil, &userError{"bad request"}
	}
	return s.beginOAuth(r.Context(), session, oauthProviders[method].provider, oauthProviders[method].auth, request.ID, request.RedirectURI, request.LoginHint)
}

// beginOAuth starts a sign-in at provider, for the mailbox id to reconnect
// or for a new one, and answers with the address of the provider's page.
func (s *Server) beginOAuth(ctx context.Context, session *Session, provider, auth, id, redirectURI, loginHint string) (any, error) {
	if id != "" {
		account, err := s.users.account(session.User, id)
		if err != nil {
			return nil, refusal(err)
		}
		if account.ID == mailAccount {
			return nil, refusal(errSignInAccount)
		}
		if account.ofAnother() {
			return nil, refusal(errOwnerOnly)
		}
		if loginHint == "" {
			loginHint = account.Email
		}
	}
	if redirectURI == "" {
		// Nothing listens there: the user brings the address back.
		port, err := rand.Int(rand.Reader, big.NewInt(40000))
		if err != nil {
			return nil, err
		}
		redirectURI = "http://127.0.0.1:" + strconv.Itoa(20000+int(port.Int64()))
	} else if !loopbackRedirect(redirectURI) {
		return nil, errOAuthRedirect
	}
	if len(loginHint) > 320 {
		loginHint = ""
	}
	at := &oauthAttempt{
		provider:    provider,
		auth:        auth,
		state:       randomURLToken(),
		verifier:    randomURLToken(),
		redirectURI: redirectURI,
		account:     id,
		started:     time.Now(),
	}
	challenge := sha256.Sum256([]byte(at.verifier))
	ctx, cancel := context.WithTimeout(ctx, time.Minute)
	defer cancel()
	params, _ := json.Marshal(map[string]string{
		"provider":       provider,
		"redirect_uri":   redirectURI,
		"state":          at.state,
		"code_challenge": base64.RawURLEncoding.EncodeToString(challenge[:]),
		"login_hint":     loginHint,
	})
	raw, err := s.pool.Call(ctx, session, "oauth.authorizeUrl", params)
	if err != nil {
		return nil, err
	}
	var result struct {
		URL string `json:"url"`
	}
	if err := json.Unmarshal(raw, &result); err != nil || result.URL == "" {
		return nil, fmt.Errorf("oauth.authorizeUrl: no address")
	}
	s.oauth.begin(session.User, at)
	return map[string]string{"url": result.URL, "state": at.state, "redirect_uri": redirectURI}, nil
}

// loopbackRedirect reports whether an app's return address is one on its
// own device, as Meron's OAuth clients take them: http://127.0.0.1, a port,
// and nothing else.
func loopbackRedirect(raw string) bool {
	address, err := url.Parse(raw)
	if err != nil || address.Scheme != "http" || address.User != nil || address.RawQuery != "" || address.Fragment != "" {
		return false
	}
	if address.Path != "" && address.Path != "/" {
		return false
	}
	host, port, err := net.SplitHostPort(address.Host)
	if err != nil || host != "127.0.0.1" {
		return false
	}
	n, err := strconv.Atoi(port)
	return err == nil && n > 0 && n < 65536
}

// completeOAuth finishes the user's sign-in from the address the provider
// sent the browser on to, and adds or reconnects its mailbox.
func (s *Server) completeOAuth(ctx context.Context, session *Session, creds *userCredentials, raw, displayName, senderName string) (any, error) {
	address, err := url.Parse(strings.TrimSpace(raw))
	if err != nil {
		return nil, errOAuthAddress
	}
	query := address.Query()
	if query.Get("state") == "" {
		return nil, errOAuthAddress
	}
	at := s.oauth.find(session.User, query.Get("state"))
	if at == nil {
		return nil, errOAuthUnknown
	}
	// The provider's own page carries the state too: an address copied from
	// it, or cut short, must not use up the sign-in.
	redirect, _ := url.Parse(at.redirectURI)
	if redirect == nil || address.Host != redirect.Host || (query.Get("code") == "" && query.Get("error") == "") {
		return nil, errOAuthAddress
	}
	if !s.oauth.claim(session.User, at) {
		return nil, errOAuthUnknown
	}
	if query.Get("error") != "" {
		return nil, errOAuthDeclined
	}
	ctx, cancel := context.WithTimeout(ctx, time.Minute)
	defer cancel()
	params, _ := json.Marshal(map[string]string{
		"provider":      at.provider,
		"code":          query.Get("code"),
		"code_verifier": at.verifier,
		"redirect_uri":  at.redirectURI,
	})
	exchanged, err := s.pool.Call(ctx, session, "oauth.exchangeCode", params)
	var coreErr *CoreError
	if errors.As(err, &coreErr) {
		// The provider's answer, or what the sign-in left out (Gmail's
		// permission unticked): the user's to try again.
		return nil, &userError{coreErr.Message}
	}
	if err != nil {
		return nil, err
	}
	var profile struct {
		Email        string `json:"email"`
		DisplayName  string `json:"display_name"`
		AvatarURL    string `json:"avatar_url"`
		AccessToken  string `json:"access_token"`
		RefreshToken string `json:"refresh_token"`
		ExpiresIn    int64  `json:"expires_in"`
	}
	if err := json.Unmarshal(exchanged, &profile); err != nil {
		return nil, fmt.Errorf("oauth.exchangeCode: %w", err)
	}
	email := strings.TrimSpace(profile.Email)
	if !strings.Contains(email, "@") || len(email) > 320 || profile.AccessToken == "" || profile.RefreshToken == "" {
		return nil, &userError{"The sign-in gave no mailbox: sign in again."}
	}
	servers, err := s.oauthServers(ctx, session, at.provider)
	if err != nil {
		return nil, err
	}
	servers.Email, servers.Auth = email, at.auth
	secret, err := json.Marshal(map[string]any{
		"access_token":     profile.AccessToken,
		"refresh_token":    profile.RefreshToken,
		"token_expires_at": time.Now().Unix() + profile.ExpiresIn,
		"grant_id":         randomURLToken(),
		"renewed_at":       time.Now().UnixNano(),
	})
	if err != nil {
		return nil, err
	}
	key, err := creds.vaultKey()
	if err != nil {
		return nil, err
	}
	var id, name string
	var reconnected *MailAccount
	if at.account != "" {
		have, err := s.users.account(session.User, at.account)
		if err != nil {
			return nil, refusal(err)
		}
		if mailboxIdentity(have.Email) != mailboxIdentity(email) {
			return nil, &userError{fmt.Sprintf("Sign in as %s to reconnect this mailbox.", have.Email)}
		}
		id, name, email = have.ID, have.Name, have.Email
		servers.Email, servers.Name = have.Email, have.Name
		err = s.users.reconnectAccount(session.User, key, id, secret, &servers)
		if err != nil {
			return nil, refusal(err)
		}
		reconnected = &have
	} else {
		name = strings.TrimSpace(displayName)
		if name == "" || len(name) > 320 {
			name = email
		}
		servers.Name = name
		account, err := s.users.addAccount(session.User, key, servers, secret)
		if err != nil {
			return nil, refusal(err)
		}
		id = account.ID
	}
	s.accountsChanged(session)
	s.reconnected(session.User, reconnected)
	defer s.announceAccount(session.User, id)
	sender := strings.TrimSpace(senderName)
	if sender == "" {
		sender = strings.TrimSpace(profile.DisplayName)
	}
	if at.account == "" && sender != "" && sender != name && len(sender) <= 320 {
		ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
		defer cancel()
		params, _ := json.Marshal(map[string]string{"id": id, "name": sender})
		if _, err := s.pool.Call(ctx, session, "account.setSenderName", params); err != nil {
			log.Printf("oauth of %s: sender name: %v", shortUser(session.User), err)
		}
	}
	s.setOAuthAvatar(session, id, profile.AvatarURL)
	return answer(id, email, name), nil
}

// setOAuthAvatar gives mailbox id the provider's picture (Google's, an https
// address the apps load as they would on their own), unless it has one
// already: one the user chose, or an earlier sign-in's.
func (s *Server) setOAuthAvatar(session *Session, id, picture string) {
	picture = strings.TrimSpace(picture)
	if !strings.HasPrefix(picture, "https://") || len(picture) > 2048 {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
	defer cancel()
	raw, err := s.pool.Call(ctx, session, "account.list", nil)
	if err != nil {
		log.Printf("oauth of %s: avatar: %v", shortUser(session.User), err)
		return
	}
	var list struct {
		Accounts []struct {
			ID        string `json:"id"`
			AvatarURL string `json:"avatar_url"`
		} `json:"accounts"`
	}
	if err := json.Unmarshal(raw, &list); err != nil {
		log.Printf("oauth of %s: avatar: account.list: %v", shortUser(session.User), err)
		return
	}
	for _, account := range list.Accounts {
		if account.ID != id {
			continue
		}
		if account.AvatarURL != "" {
			return
		}
		params, _ := json.Marshal(map[string]string{"id": id, "avatar_url": picture})
		if _, err := s.pool.Call(ctx, session, "account.setAvatar", params); err != nil {
			log.Printf("oauth of %s: avatar: %v", shortUser(session.User), err)
		}
		return
	}
}

// oauthServers is where provider's mailboxes are, as the core knows it.
func (s *Server) oauthServers(ctx context.Context, session *Session, provider string) (MailAccount, error) {
	params, _ := json.Marshal(map[string]string{"provider": provider})
	raw, err := s.pool.Call(ctx, session, "oauth.mailbox", params)
	if err != nil {
		return MailAccount{}, err
	}
	var box struct {
		Host         string `json:"host"`
		Port         int    `json:"port"`
		SMTPHost     string `json:"smtp_host"`
		SMTPPort     int    `json:"smtp_port"`
		SMTPTLS      bool   `json:"smtp_tls"`
		SMTPStartTLS bool   `json:"smtp_starttls"`
	}
	if err := json.Unmarshal(raw, &box); err != nil || box.Host == "" || box.Port == 0 || box.SMTPHost == "" || box.SMTPPort == 0 {
		return MailAccount{}, fmt.Errorf("oauth.mailbox: no servers for %s", provider)
	}
	smtp := "tls"
	if !box.SMTPTLS {
		smtp = "starttls"
	}
	return MailAccount{
		IMAP: Endpoint{Host: box.Host, Port: box.Port, Security: "tls"},
		SMTP: Endpoint{Host: box.SMTPHost, Port: box.SMTPPort, Security: smtp},
	}, nil
}

func randomURLToken() string {
	b := make([]byte, 32)
	_, _ = rand.Read(b)
	return base64.RawURLEncoding.EncodeToString(b)
}

// keepRenewed keeps the tokens a worker of session's renewed for an OAuth
// mailbox (worker.secrets) from grant, the refresh token it had, with when
// the access token expires, so the next worker starts with them: in the
// user's vault, when session opens it, and with the secrets kept for
// background work, when kept. Either keeps them only while it holds grant:
// a mailbox reconnected meanwhile keeps its new sign-in.
func (s *Server) keepRenewed(session *Session, detail json.RawMessage, grant string) {
	var report struct {
		Account        string                     `json:"account"`
		Secrets        map[string]json.RawMessage `json:"secrets"`
		TokenExpiresAt int64                      `json:"token_expires_at"`
	}
	if err := json.Unmarshal(detail, &report); err != nil || report.Account == "" {
		return
	}
	// A password the core never changes; a removed secret the gateway
	// removed itself.
	var access string
	if err := json.Unmarshal(report.Secrets["access_token"], &access); err != nil || access == "" {
		return
	}
	secret := map[string]json.RawMessage{
		"access_token":  report.Secrets["access_token"],
		"refresh_token": report.Secrets["refresh_token"],
	}
	secret["token_expires_at"], _ = json.Marshal(report.TokenExpiresAt)
	secret["renewed_at"], _ = json.Marshal(time.Now().UnixNano())
	raw, err := json.Marshal(secret)
	if err != nil {
		return
	}
	// A shared mailbox's are with the mailbox. With another refresh token,
	// the one the others' workers have may no longer do: they start anew.
	replaced, err := s.users.renewShared(session.User, report.Account, raw, grant)
	if !errors.Is(err, errNotShared) {
		if err != nil {
			log.Printf("shared mailbox %s: %v", report.Account, err)
		}
		if replaced {
			for _, other := range s.users.sharedPeople(session.User, report.Account) {
				if other != session.User {
					s.pool.Stop(other)
				}
			}
		}
		return
	}
	if creds := vaultCredentials(session.Credentials); creds != nil {
		if key, err := creds.vaultKey(); err == nil {
			if err := s.users.renewSecret(session.User, key, report.Account, raw, grant); err != nil {
				log.Printf("vault of %s: %v", shortUser(session.User), err)
			}
		}
	}
	if s.background != nil {
		if err := s.background.renew(session.User, report.Account, raw, grant); err != nil {
			log.Printf("background of %s: %v", shortUser(session.User), err)
		}
	}
}

// vaultCredentials are the session credentials that open the user's vault,
// if creds has them.
func vaultCredentials(creds Credentials) *userCredentials {
	switch c := creds.(type) {
	case *userCredentials:
		return c
	case fallbackCredentials:
		return vaultCredentials(c.first)
	}
	return nil
}

// accessToken is a fresh access token for user's OAuth mailbox account, and
// who it signs in as, for the gateway's own IMAP connection (the new-mail
// watch): from the user's worker, which, if it must be started, starts with
// creds, what the watch signs in with, ending with session, if any. The
// worker renews the token if it is about to expire, and reports the renewed
// one, which is kept.
func (s *Server) accessToken(ctx context.Context, user string, session *Session, creds Credentials, account string) (login, token string, err error) {
	ended := s.neverEnded
	if session != nil {
		ended = session.ended
	}
	session = &Session{User: user, Credentials: creds, ended: ended}
	params, _ := json.Marshal(map[string]string{"account": account})
	raw, err := s.pool.Call(ctx, session, "worker.accessToken", params)
	var coreErr *CoreError
	if errors.As(err, &coreErr) {
		// A grant the provider refused (the user revoked Meron's access, or
		// changed their password): theirs to reconnect.
		if strings.Contains(coreErr.Message, "needs reconnect") {
			return "", "", fmt.Errorf("%w: %s", errBadCredentials, coreErr.Message)
		}
		return "", "", fmt.Errorf("access token: %s", coreErr.Message)
	}
	if err != nil {
		return "", "", err
	}
	var answer struct {
		User        string `json:"user"`
		AccessToken string `json:"access_token"`
	}
	if err := json.Unmarshal(raw, &answer); err != nil || answer.AccessToken == "" || answer.User == "" {
		return "", "", errors.New("access token: none given")
	}
	return answer.User, answer.AccessToken, nil
}

// vaultNewerTokens keeps in session's vault the tokens of OAuth mailboxes a
// worker started for background work renewed since the vault's were, so the
// session's next worker starts with them: the refresh token may have been
// replaced, the one in the vault given up.
func (s *Server) vaultNewerTokens(ctx context.Context, session *Session, accounts []MailAccount) {
	creds := vaultCredentials(session.Credentials)
	if creds == nil {
		return
	}
	key, err := creds.vaultKey()
	if err != nil {
		return
	}
	for _, account := range accounts {
		if account.Auth == "" {
			continue
		}
		vaulted, err := creds.Secrets(ctx, account.ID)
		if err != nil {
			continue
		}
		kept, err := s.background.secret(session.User, account.ID)
		if err != nil || !renewedLater(kept, vaulted) {
			continue
		}
		var grant struct {
			RefreshToken string `json:"refresh_token"`
		}
		_ = json.Unmarshal(vaulted, &grant)
		if err := s.users.renewSecret(session.User, key, account.ID, kept, grant.RefreshToken); err != nil {
			log.Printf("vault of %s: %v", shortUser(session.User), err)
		}
	}
}

// latestSecret is the copy of user's account's secret a worker starts with:
// secret, or the one kept for background work, if a worker renewed that
// sign-in's tokens there since (one started for background work, which can't
// open the vault).
func (s *Server) latestSecret(user, account string, secret json.RawMessage) json.RawMessage {
	if s.background == nil {
		return secret
	}
	kept, err := s.background.secret(user, account)
	if err != nil || !renewedLater(kept, secret) {
		return secret
	}
	return kept
}
