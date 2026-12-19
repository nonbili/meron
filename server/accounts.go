package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net/http"
	"strings"
	"time"
)

// A user holds the mailbox they sign in with and any others they add from
// the app: account.addPassword adds one, or with its id reconnects it with a
// new password, and account.remove takes one away. The gateway runs these
// itself, as workers refuse to: it checks the password on the mail server,
// keeps it in the user's vault, and restarts the user's worker, which then
// stores the new list of accounts (removing a mailbox removes its mail). A
// mailbox is added on the administrator's servers only: where the gateway
// connects is theirs to decide, never the user's.

// accountCommands are the account commands the gateway answers itself.
var accountCommands = map[string]bool{
	"account.addPassword": true,
	"account.remove":      true,
}

// addPasswordRequest is account.addPassword's params, as the app's account
// dialog sends them; the security choices it sends are the server's here.
type addPasswordRequest struct {
	// ID names a mailbox to reconnect; empty adds one.
	ID       string  `json:"id"`
	Email    string  `json:"email"`
	Password *string `json:"password"`
	// DisplayName names the account in the app; SenderName is the name mail
	// goes out under. Both are the user's to change later.
	DisplayName string `json:"display_name"`
	SenderName  string `json:"sender_name"`
	// The servers and user name, which must be the administrator's servers
	// and the mailbox's address, when given.
	IMAPHost string `json:"imap_host"`
	IMAPPort int    `json:"imap_port"`
	SMTPHost string `json:"smtp_host"`
	SMTPPort int    `json:"smtp_port"`
	Username string `json:"username"`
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
	case errors.Is(err, errSignInAccount):
		return &userError{"This is the mailbox you sign in with: sign in again to change its password."}
	case errors.Is(err, errUnknownAccount):
		return &userError{"No such account."}
	}
	return err
}

func (s *Server) addPassword(r *http.Request, session *Session, creds *userCredentials, request addPasswordRequest) (any, error) {
	email := strings.TrimSpace(request.Email)
	if !strings.Contains(email, "@") || len(email) > 320 {
		return nil, &userError{"Enter the mailbox's email address."}
	}
	if err := s.onOwnServers(request); err != nil {
		return nil, err
	}
	if request.Username != "" && mailboxIdentity(request.Username) != mailboxIdentity(email) {
		return nil, &userError{"Mailboxes here sign in with their email address."}
	}
	name := strings.TrimSpace(request.DisplayName)
	if name == "" {
		name = email
	}
	if request.ID != "" {
		account, err := s.users.account(session.User, request.ID)
		if err != nil {
			return nil, refusal(err)
		}
		if account.ID == mailAccount {
			return nil, refusal(errSignInAccount)
		}
		if mailboxIdentity(account.Email) != mailboxIdentity(email) {
			return nil, &userError{"A reconnected mailbox keeps its address: add the other one instead."}
		}
		email, name = account.Email, account.Name
	}
	if request.Password == nil {
		if request.ID == "" {
			return nil, &userError{"Enter the mailbox's password."}
		}
		// Reconnected without a new password: nothing to change.
		return answer(request.ID, email, name), nil
	}
	password := *request.Password
	if password == "" || len(password) > 1024 {
		return nil, &userError{"Enter the mailbox's password."}
	}
	if err := s.checkMailbox(r, email, password); err != nil {
		return nil, err
	}
	key, err := creds.vaultKey()
	if err != nil {
		return nil, err
	}
	id := request.ID
	if id != "" {
		err = s.users.reconnectAccount(session.User, key, id, password)
	} else {
		var account MailAccount
		account, err = s.users.addAccount(session.User, key, MailAccount{Email: email, Name: name, IMAP: s.cfg.IMAP, SMTP: s.cfg.SMTP}, password)
		id = account.ID
	}
	if err != nil {
		return nil, refusal(err)
	}
	s.accountsChanged(session.User)
	if sender := strings.TrimSpace(request.SenderName); request.ID == "" && sender != "" && sender != name {
		ctx, cancel := context.WithTimeout(r.Context(), time.Minute)
		defer cancel()
		params, _ := json.Marshal(map[string]string{"id": id, "name": sender})
		if _, err := s.pool.Call(ctx, session, "account.setSenderName", params); err != nil {
			log.Printf("account.addPassword of %s: sender name: %v", shortUser(session.User), err)
		}
	}
	return answer(id, email, name), nil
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

// checkMailbox tries password on the mail server, under the limits sign-in
// has: adding mailboxes is no way around them to guess a password.
func (s *Server) checkMailbox(r *http.Request, email, password string) error {
	client, address := s.clientIP(r), normalizeEmail(email)
	if !s.byClient.allow(client) || !s.byClientEmail.allow(client+"\x00"+address) {
		return errTooManyAttempts
	}
	notFailed, ok := s.failedByEmail.take(address)
	if !ok {
		return errTooManyAttempts
	}
	ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
	defer cancel()
	err := s.login(ctx, email, password)
	if !errors.Is(err, errBadCredentials) {
		notFailed()
	}
	switch {
	case errors.Is(err, errBadCredentials):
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
	key, err := creds.vaultKey()
	if err != nil {
		return nil, err
	}
	if err := s.users.removeAccount(session.User, key, id); err != nil {
		return nil, refusal(err)
	}
	s.accountsChanged(session.User)
	// The next worker removes its mail from the store: start it now, so
	// that doesn't wait for the user's next request.
	ctx, cancel := context.WithTimeout(ctx, time.Minute)
	defer cancel()
	if _, err := s.pool.Call(ctx, session, "ping", nil); err != nil {
		log.Printf("account.remove of %s: %v", shortUser(session.User), err)
	}
	return map[string]bool{"ok": true}, nil
}

// accountsChanged has the user's worker and watch take up their accounts as
// they are now: the running worker was started with the old list.
func (s *Server) accountsChanged(user string) {
	s.pool.Stop(user)
	if s.watchers != nil {
		s.watchers.reload(user)
	}
}
