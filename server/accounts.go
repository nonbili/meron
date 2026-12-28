package main

import (
	"context"
	"crypto/tls"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net/http"
	"net/netip"
	"regexp"
	"slices"
	"strings"
	"time"
)

// A user holds the mailbox they sign in with and any others they add from
// the app: account.addPassword adds one, or with its id reconnects it with a
// new password, and account.remove takes one away. The gateway runs these
// itself, as workers refuse to: it checks the password on the mail server,
// keeps it in the user's vault, and restarts the user's worker, which then
// stores the new list of accounts (removing a mailbox removes its mail).
// Where mailboxes may be is the administrator's to decide: on their servers
// only, or on any (MERON_SERVER_MAILBOX_HOSTS), but for servers on a private
// network, which the gateway reaches for no user unless allowed.

// accountCommands are the account commands the gateway answers itself.
var accountCommands = map[string]bool{
	"account.addPassword": true,
	"account.remove":      true,
}

// addPasswordRequest is account.addPassword's params, as the app's account
// dialog sends them.
type addPasswordRequest struct {
	// ID names a mailbox to reconnect; empty adds one.
	ID       string  `json:"id"`
	Email    string  `json:"email"`
	Password *string `json:"password"`
	// DisplayName names the account in the app; SenderName is the name mail
	// goes out under. Both are the user's to change later.
	DisplayName string `json:"display_name"`
	SenderName  string `json:"sender_name"`
	// The servers and user name. Where mailboxes are on the administrator's
	// servers only, any given must be theirs, and the user name the address.
	IMAPHost string `json:"imap_host"`
	IMAPPort int    `json:"imap_port"`
	SMTPHost string `json:"smtp_host"`
	SMTPPort int    `json:"smtp_port"`
	Username string `json:"username"`
	// How each server is secured, as the desktop app reads them: tls alone
	// (by default true) is implicit TLS, or STARTTLS on the usual ports.
	TLS          *bool `json:"tls"`
	StartTLS     *bool `json:"starttls"`
	SMTPTLS      *bool `json:"smtp_tls"`
	SMTPStartTLS *bool `json:"smtp_starttls"`
	// Certificates the user accepted for servers whose certificate can't be
	// checked as usual (account.probeCert shows them one).
	CertPin     string `json:"cert_pin"`
	SMTPCertPin string `json:"smtp_cert_pin"`
}

// accountAnswer is what account.addPassword answers with: the account, as
// the app reads the one it just added.
type accountAnswer struct {
	OK      bool `json:"ok"`
	Account struct {
		ID          string `json:"id"`
		Email       string `json:"email"`
		DisplayName string `json:"display_name"`
	} `json:"account"`
}

func (s *Server) accountCommand(w http.ResponseWriter, r *http.Request, session *Session, method string, params json.RawMessage) {
	creds, ok := session.Credentials.(*userCredentials)
	if !ok {
		apiError(w, http.StatusForbidden, "not available")
		return
	}
	done, ok := s.inflight.take(session.User)
	if !ok {
		apiError(w, http.StatusTooManyRequests, "too many requests at once")
		return
	}
	defer done()
	var result any
	var err error
	switch method {
	case "account.addPassword":
		var request addPasswordRequest
		if err := json.Unmarshal(params, &request); err != nil {
			apiError(w, http.StatusBadRequest, "bad request")
			return
		}
		result, err = s.addPassword(r, session, creds, request)
	case "account.remove":
		var request struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(params, &request); err != nil {
			apiError(w, http.StatusBadRequest, "bad request")
			return
		}
		result, err = s.removeAccount(r.Context(), session, creds, request.ID)
	default:
		if sharedCommands[method] {
			result, err = s.sharedCommand(r.Context(), session, creds, method, params)
			break
		}
		result, err = s.oauthCommand(r, session, creds, method, params)
	}
	var refused *userError
	switch {
	case err == nil:
		writeJSON(w, http.StatusOK, map[string]any{"result": result})
	case errors.As(err, &refused):
		apiError(w, http.StatusUnprocessableEntity, refused.Error())
	case errors.Is(err, errTooManyAttempts):
		apiError(w, http.StatusTooManyRequests, err.Error())
	case errors.Is(err, errMailServer):
		apiError(w, http.StatusBadGateway, err.Error())
	case errors.As(err, new(*CoreError)):
		// Not the user's to fix, nor theirs to read.
		log.Printf("%s of %s: %v", method, shortUser(session.User), err)
		apiError(w, http.StatusBadGateway, "something went wrong")
	default:
		log.Printf("%s of %s: %v", method, shortUser(session.User), err)
		apiError(w, http.StatusInternalServerError, "something went wrong")
	}
}

var (
	errTooManyAttempts = errors.New("too many attempts, try again later")
	errMailServer      = errors.New("the mail server can't be reached, try again later")
)

// refusal is err as the user is told it, when it is theirs to fix.
func refusal(err error) error {
	switch {
	case errors.Is(err, errBadCredentials):
		return &userError{"Wrong email or password."}
	case errors.Is(err, errDuplicateMailbox):
		return &userError{"This mailbox is added already."}
	case errors.Is(err, errTooManyMailboxes):
		return &userError{"You have as many mailboxes as this server allows: remove one first."}
	case errors.Is(err, errSignInAccount):
		return &userError{"This is the mailbox you sign in with: sign in again to change its password."}
	case errors.Is(err, errUnknownAccount):
		return &userError{"No such account."}
	case errors.Is(err, errOwnerOnly):
		return &userError{"Only the owner of this shared mailbox can do that."}
	case errors.Is(err, errStopSharingFirst):
		return &userError{"This mailbox is shared: stop sharing it first."}
	case errors.Is(err, errPrivateHost):
		return &userError{"This server is on a private network, which this gateway doesn't connect to."}
	}
	var certificate *tls.CertificateVerificationError
	if errors.As(err, &certificate) {
		// With the marker the app's account dialog looks for, to offer the
		// certificate to trust (meron-core/src/tls.rs). Only the IMAP
		// server is tried here.
		return &userError{"untrusted-certificate: The server's certificate can't be verified."}
	}
	return err
}

func (s *Server) addPassword(r *http.Request, session *Session, creds *userCredentials, request addPasswordRequest) (any, error) {
	email := strings.TrimSpace(request.Email)
	if !strings.Contains(email, "@") || len(email) > 320 {
		return nil, &userError{"Enter the mailbox's email address."}
	}
	name := strings.TrimSpace(request.DisplayName)
	if name == "" {
		name = email
	}
	var have *MailAccount
	if request.ID != "" {
		account, err := s.users.account(session.User, request.ID)
		if err != nil {
			return nil, refusal(err)
		}
		if account.ID == mailAccount {
			return nil, refusal(errSignInAccount)
		}
		if account.ofAnother() {
			return nil, refusal(errOwnerOnly)
		}
		if mailboxIdentity(account.Email) != mailboxIdentity(email) {
			return nil, &userError{"A reconnected mailbox keeps its address: add the other one instead."}
		}
		email, name, have = account.Email, account.Name, &account
	}
	servers, err := s.mailboxServers(request, email, have)
	if err != nil {
		return nil, err
	}
	moved := have != nil && (servers.IMAP != have.IMAP || servers.SMTP != have.SMTP || servers.Username != have.Username)
	var password string
	switch {
	case request.Password != nil:
		password = *request.Password
		if password == "" || len(password) > 1024 {
			return nil, &userError{"Enter the mailbox's password."}
		}
	case have == nil:
		return nil, &userError{"Enter the mailbox's password."}
	case !moved:
		// Reconnected as it was, without a new password: nothing to change.
		return answer(have.ID, email, name), nil
	default:
		// Moved, keeping the password: tried on the new servers.
		if password, err = creds.passwordOf(r.Context(), have.ID); err != nil {
			return nil, &userError{"Enter the mailbox's password."}
		}
	}
	servers.Email, servers.Shared = email, nil
	// With a password, whatever way it signed in before.
	servers.Auth = ""
	if err := s.checkMailbox(r, servers, password); err != nil {
		return nil, err
	}
	key, err := creds.vaultKey()
	if err != nil {
		return nil, err
	}
	var id string
	if have != nil {
		id = have.ID
		err = s.users.reconnectAccount(session.User, key, id, passwordSecret(password), &servers)
	} else {
		servers.Name = name
		var account MailAccount
		account, err = s.users.addAccount(session.User, key, servers, passwordSecret(password))
		id = account.ID
	}
	if err != nil {
		return nil, refusal(err)
	}
	s.accountsChanged(session)
	s.reconnected(session.User, have)
	defer s.announceAccount(session.User, id)
	if sender := strings.TrimSpace(request.SenderName); have == nil && sender != "" && sender != name {
		ctx, cancel := context.WithTimeout(r.Context(), time.Minute)
		defer cancel()
		params, _ := json.Marshal(map[string]string{"id": id, "name": sender})
		if _, err := s.pool.Call(ctx, session, "account.setSenderName", params); err != nil {
			log.Printf("account.addPassword of %s: sender name: %v", shortUser(session.User), err)
		}
	}
	return answer(id, email, name), nil
}

// mailboxServers is where the mailbox request adds (or have, reconnected,
// is) is, and who it signs in as: the administrator's servers, or where
// mailboxes may be on any, the ones request names (have's, if it names
// none).
func (s *Server) mailboxServers(request addPasswordRequest, email string, have *MailAccount) (MailAccount, error) {
	if s.cfg.MailboxHosts != mailboxHostsAny {
		if err := s.onOwnServers(request); err != nil {
			return MailAccount{}, err
		}
		if request.Username != "" && mailboxIdentity(request.Username) != mailboxIdentity(email) {
			return MailAccount{}, &userError{"Mailboxes here sign in with their email address."}
		}
		if have != nil {
			return *have, nil
		}
		return MailAccount{IMAP: s.cfg.IMAP, SMTP: s.cfg.SMTP}, nil
	}
	if have != nil && strings.TrimSpace(request.IMAPHost) == "" && strings.TrimSpace(request.SMTPHost) == "" {
		return *have, nil
	}
	legacyTLS := request.TLS == nil || *request.TLS
	var imapTLS *bool
	if request.StartTLS != nil {
		imapTLS = request.TLS
	}
	imap, err := endpointOf("IMAP", request.IMAPHost, request.IMAPPort, 993, securityOf(legacyTLS, imapTLS, request.StartTLS, request.IMAPPort), request.CertPin)
	if err != nil {
		return MailAccount{}, err
	}
	smtp, err := endpointOf("SMTP", request.SMTPHost, request.SMTPPort, 465, securityOf(legacyTLS, request.SMTPTLS, request.SMTPStartTLS, request.SMTPPort), request.SMTPCertPin)
	if err != nil {
		return MailAccount{}, err
	}
	username := strings.TrimSpace(request.Username)
	if len(username) > 320 || strings.ContainsAny(username, "\r\n\x00") {
		return MailAccount{}, &userError{"Enter the mailbox's user name."}
	}
	if username == email {
		username = ""
	}
	return MailAccount{IMAP: imap, SMTP: smtp, Username: username}, nil
}

// validHost is a server's name, or an IP address.
var validHost = regexp.MustCompile(`^[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?(\.[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?)*\.?$`)

// endpointOf is a server a user named, checked: a name or address, a port
// (fallback by default), and a pin, if any, that can be one.
func endpointOf(what, host string, port, fallback int, security, pin string) (Endpoint, error) {
	host = strings.TrimSuffix(strings.TrimPrefix(strings.TrimSpace(host), "["), "]")
	if _, err := netip.ParseAddr(host); err != nil && (len(host) > 253 || !validHost.MatchString(host)) {
		return Endpoint{}, &userError{fmt.Sprintf("Enter the %s server.", what)}
	}
	if port == 0 {
		port = fallback
	}
	if port < 1 || port > 65535 {
		return Endpoint{}, &userError{fmt.Sprintf("The %s port is 1 to 65535.", what)}
	}
	pin = strings.ToLower(strings.TrimSpace(pin))
	if _, err := hex.DecodeString(pin); err != nil || (pin != "" && len(pin) != 64) {
		return Endpoint{}, &userError{fmt.Sprintf("The %s certificate pin isn't one.", what)}
	}
	return Endpoint{Host: strings.ToLower(host), Port: port, Security: security, CertPin: pin}, nil
}

// securityOf reads the app's TLS flags as the desktop app does: STARTTLS
// asked for, or TLS set apart from it, says which; tls alone (legacyTLS) is
// implicit TLS but on the ports where STARTTLS or nothing is the usual.
func securityOf(legacyTLS bool, explicitTLS, explicitStartTLS *bool, port int) string {
	if explicitTLS == nil && (explicitStartTLS == nil || !*explicitStartTLS) {
		if !legacyTLS {
			return "none"
		}
		switch port {
		case 3143, 3587:
			return "none"
		case 143, 25, 587:
			return "starttls"
		}
		return "tls"
	}
	switch {
	case explicitStartTLS != nil && *explicitStartTLS:
		return "starttls"
	case explicitTLS != nil && !*explicitTLS:
		return "none"
	case explicitTLS == nil && !legacyTLS:
		return "none"
	}
	return "tls"
}

func answer(id, email, name string) accountAnswer {
	var out accountAnswer
	out.OK = true
	out.Account.ID, out.Account.Email, out.Account.DisplayName = id, email, name
	return out
}

// onOwnServers refuses servers other than the administrator's: the account
// dialog may send what it guessed from the address.
func (s *Server) onOwnServers(request addPasswordRequest) error {
	same := func(host string, port int, server Endpoint) bool {
		return (host == "" || strings.EqualFold(strings.TrimSpace(host), server.Host)) &&
			(port == 0 || port == server.Port)
	}
	if !same(request.IMAPHost, request.IMAPPort, s.cfg.IMAP) || !same(request.SMTPHost, request.SMTPPort, s.cfg.SMTP) {
		return &userError{fmt.Sprintf("Mailboxes here are on %s only.", s.cfg.IMAP.Host)}
	}
	return nil
}

// checkMailbox tries password on account's mail server, under the limits
// sign-in has: adding mailboxes is no way around them to guess a password.
// They count who it signs in as, whatever address it is added under: together
// with sign-ins where it is the same mailbox they sign in with, and else
// apart, or failures on a server of someone's own would count against a
// user's sign-in name. Those apart count by name alone, whatever the server:
// one mailbox's server may go by many names.
func (s *Server) checkMailbox(r *http.Request, account MailAccount, password string) error {
	name := normalizeEmail(account.user())
	if s.cfg.withoutMailbox() || endpointKey(account.IMAP) != endpointKey(s.cfg.IMAP) {
		name = "mailbox\x00" + name
	}
	notFailed, ok := s.admitAttempt(r, name, false)
	if !ok {
		return errTooManyAttempts
	}
	ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
	defer cancel()
	err := s.checkAccount(ctx, account, password)
	if !errors.Is(err, errBadCredentials) {
		notFailed()
	}
	switch {
	case errors.Is(err, errBadCredentials):
		// Where, and the server's reply, but not who.
		log.Printf("account check on %s: %v", account.IMAP.Addr(), err)
		return refusal(err)
	case errors.Is(err, errPrivateHost):
		return refusal(err)
	case errors.As(err, new(*tls.CertificateVerificationError)):
		return refusal(err)
	case err != nil:
		log.Printf("account check: %v", err)
		return errMailServer
	}
	return nil
}

func (s *Server) removeAccount(ctx context.Context, session *Session, creds *userCredentials, id string) (any, error) {
	if id == "" {
		return nil, refusal(errUnknownAccount)
	}
	if account, err := s.users.account(session.User, id); err == nil && account.ofAnother() {
		return s.leaveShared(ctx, session, id)
	}
	key, err := creds.vaultKey()
	if err != nil {
		return nil, err
	}
	if err := s.users.removeAccount(session.User, key, id); err != nil {
		return nil, refusal(err)
	}
	s.accountsChanged(session)
	defer s.announceAccount(session.User, id)
	s.dropStoredMail(ctx, session)
	return map[string]bool{"ok": true}, nil
}

// reconnected has the others in the mailbox user reconnected, if it is a
// shared one, sign in anew.
func (s *Server) reconnected(user string, account *MailAccount) {
	if account == nil || account.Shared == nil {
		return
	}
	people := s.users.sharedPeople(user, account.ID)
	s.sharedChanged(slices.DeleteFunc(people, func(other string) bool { return other == user }), account.ID)
}

// accountsChanged has the user's worker and watch take up their accounts as
// they are now: the running worker was started with the old list.
func (s *Server) accountsChanged(session *Session) {
	s.pool.Stop(session.User)
	// The secrets kept for background work too, before the watch takes them
	// up: an added mailbox is watched, a removed one's password goes.
	s.refreshBackground(session)
	if s.watchers != nil {
		s.watchers.reload(session.User)
	}
}

// accountChangedEvent tells the user's pages and devices that one of their
// mailboxes was added, reconnected or removed, from any of them: each reads
// its list of accounts again.
const accountChangedEvent = "gateway.accountChanged"

// announceAccount sends accountChangedEvent for account id to the user's
// event streams. Sent once the change is done (a new mailbox's sender name
// and picture set), as what the pages read then is what they keep.
func (s *Server) announceAccount(user, id string) {
	line, _ := json.Marshal(map[string]any{
		"event":  accountChangedEvent,
		"detail": map[string]string{"account_id": id},
	})
	s.events.publish(user, line)
}
