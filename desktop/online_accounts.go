package meron

import (
	"context"
	"errors"
	"net"
	"net/url"
	"strconv"
	"strings"
	"time"
)

// Accounts the desktop keeps for every app (GNOME Online Accounts). The page
// lists them to fill in its setup forms. Their passwords stay out of it: a
// form sends the account's id instead of a password, and the bridge reads
// the password as it connects.

// onlineAccount is one of the desktop's accounts, as onlineAccounts.list
// gives it to the page. It never holds a password.
type onlineAccount struct {
	ID string `json:"id"`
	// Name is what the desktop calls the account, Provider its kind.
	Name     string             `json:"name"`
	Provider string             `json:"provider"`
	Mail     *onlineMailAccount `json:"mail,omitempty"`
	Calendar *onlineDavAccount  `json:"calendar,omitempty"`
	Contacts *onlineDavAccount  `json:"contacts,omitempty"`
}

type onlineMailAccount struct {
	Email        string `json:"email"`
	SenderName   string `json:"sender_name"`
	Username     string `json:"username"`
	IMAPHost     string `json:"imap_host"`
	IMAPPort     uint16 `json:"imap_port"`
	IMAPSecurity string `json:"imap_security"`
	SMTPHost     string `json:"smtp_host"`
	SMTPPort     uint16 `json:"smtp_port"`
	SMTPSecurity string `json:"smtp_security"`
	// smtpUsername is empty when the server is sent to without signing in.
	smtpUsername string
}

type onlineDavAccount struct {
	Server   string `json:"server"`
	Username string `json:"username"`
}

const (
	onlineAccountsListTimeout = 10 * time.Second
	// The desktop may ask the user to unlock their keyring first.
	onlineAccountsPasswordTimeout = 2 * time.Minute
)

var (
	errOnlineAccountMissing = errors.New("this account is no longer in GNOME Online Accounts")
	// The password goes only where GNOME itself sends it.
	errOnlineAccountChanged = errors.New("these settings are not the ones in GNOME Online Accounts. Enter the password to connect with them")
	// The core signs in to both of an account's servers with one login.
	errOnlineAccountSMTPLogin = errors.New("GNOME uses a different login for this account's outgoing server, which Meron can't import. Enter a password that works for both servers instead")
)

// onlineAccountsAvailable says whether this computer's accounts are the
// user's to import: not in the web version, whose host they belong to.
func onlineAccountsAvailable() bool { return !serverMode }

func (a *App) onlineAccountsList(ctx context.Context) (any, error) {
	accounts := []onlineAccount{}
	if onlineAccountsAvailable() {
		ctx, cancel := context.WithTimeout(contextOrBackground(ctx), onlineAccountsListTimeout)
		defer cancel()
		found, err := readOnlineAccounts(ctx)
		if err != nil {
			// Most desktops have none, and a sandbox may not let us ask.
			a.logf("onlineAccounts.list: not available: %v", err)
		}
		accounts = append(accounts, found...)
	}
	return map[string]any{"accounts": accounts}, nil
}

// withOnlineAccountPassword is the payload of a setup command with the
// password of the desktop's account it names, if any. A typed password wins.
func withOnlineAccountPassword(ctx context.Context, command string, payload map[string]any) (map[string]any, error) {
	id, _ := payload["online_account_id"].(string)
	out := make(map[string]any, len(payload)+1)
	for key, value := range payload {
		if key != "online_account_id" {
			out[key] = value
		}
	}
	if password, _ := payload["password"].(string); id == "" || password != "" {
		return out, nil
	}
	if !onlineAccountsAvailable() {
		return nil, errOnlineAccountMissing
	}
	ctx, cancel := context.WithTimeout(contextOrBackground(ctx), onlineAccountsPasswordTimeout)
	defer cancel()
	password, err := readOnlineAccountPassword(ctx, id, command, out)
	if err != nil {
		return nil, err
	}
	if password == "" {
		return nil, errors.New("GNOME Online Accounts has no password for this account")
	}
	out["password"] = password
	return out, nil
}

// onlineAccountMatches says whether a setup command connects to the servers,
// as the user and with the encryption the desktop's account has: the forms
// can be edited after they are filled in.
func onlineAccountMatches(account onlineAccount, command string, payload map[string]any) bool {
	switch command {
	case "account.addPassword":
		var req AddPasswordAccountRequest
		if account.Mail == nil || decode(payload, &req) != nil {
			return false
		}
		m := account.Mail
		security := func(tls, startTLS *bool) string {
			switch {
			case tls == nil || startTLS == nil:
				return ""
			case *startTLS:
				return "starttls"
			case *tls:
				return "tls"
			}
			return "none"
		}
		return req.Username == m.Username &&
			req.IMAPHost == m.IMAPHost && req.IMAPPort == m.IMAPPort && security(req.TLS, req.StartTLS) == m.IMAPSecurity &&
			req.SMTPHost == m.SMTPHost && req.SMTPPort == m.SMTPPort && security(req.SMTPTLS, req.SMTPStartTLS) == m.SMTPSecurity
	case "caldav.add", "carddav.add":
		dav := account.Calendar
		if command == "carddav.add" {
			dav = account.Contacts
		}
		server, _ := payload["server_url"].(string)
		username, _ := payload["username"].(string)
		return dav != nil && server == dav.Server && username == dav.Username
	}
	return false
}

func contextOrBackground(ctx context.Context) context.Context {
	if ctx == nil {
		return context.Background()
	}
	return ctx
}

// onlineMailServer splits a "host" or "host:port", with the usual port of
// its security where none is given.
func onlineMailServer(address string, ssl, startTLS bool, tlsPort, startTLSPort, plainPort uint16) (host string, port uint16, security string) {
	security, port = "none", plainPort
	switch {
	case ssl:
		security, port = "tls", tlsPort
	case startTLS:
		security, port = "starttls", startTLSPort
	}
	host = strings.TrimSpace(address)
	if h, p, err := net.SplitHostPort(host); err == nil {
		if n, err := strconv.ParseUint(p, 10, 16); err == nil && n > 0 {
			return h, uint16(n), security
		}
	}
	return strings.Trim(host, "[]"), port, security
}

// onlineDavServer is a calendar or contacts address without the login GNOME
// puts in it, which the core refuses; "" when it is no web address, or has a
// query, which the core refuses too.
func onlineDavServer(address string) string {
	u, err := url.Parse(strings.TrimSpace(address))
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" || u.RawQuery != "" {
		return ""
	}
	u.User, u.ForceQuery, u.Fragment, u.RawFragment = nil, false, "", ""
	return u.String()
}
