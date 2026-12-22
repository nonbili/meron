package main

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"strings"
	"testing"
	"time"
)

func TestPrivateAddr(t *testing.T) {
	for _, ip := range []string{
		"127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.11.111", "169.254.169.254",
		"100.64.0.1", "0.0.0.0", "255.255.255.255", "224.0.0.1",
		"::1", "::", "fd00::1", "fe80::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1",
	} {
		if !privateAddr(netip.MustParseAddr(ip)) {
			t.Errorf("%s reads as public", ip)
		}
	}
	for _, ip := range []string{"93.184.216.34", "1.1.1.1", "2606:4700::1111", "100.128.0.1"} {
		if privateAddr(netip.MustParseAddr(ip)) {
			t.Errorf("%s reads as private", ip)
		}
	}
}

// A server a user named is reached on a public address only, unless the
// administrator allows private ones; their own servers wherever they are.
func TestNetGuardRefusesPrivateAddressesOfUsersServers(t *testing.T) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = ln.Close() }()
	go func() {
		for {
			conn, err := ln.Accept()
			if err != nil {
				return
			}
			_ = conn.Close()
		}
	}()
	port := ln.Addr().(*net.TCPAddr).Port
	named := Endpoint{Host: "localhost", Port: port}
	dial := func(guard *netGuard, server Endpoint) error {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		conn, err := guard.dialer(server).DialContext(ctx, "tcp", server.Addr())
		if err == nil {
			_ = conn.Close()
		}
		return err
	}
	cfg := Config{IMAP: Endpoint{Host: "127.0.0.1", Port: port}, SMTP: Endpoint{Host: "127.0.0.1", Port: 9}}
	if err := dial(newNetGuard(cfg), named); !errors.Is(err, errPrivateHost) {
		t.Fatalf("a user's server on the loopback: %v", err)
	}
	if err := dial(newNetGuard(cfg), cfg.IMAP); err != nil {
		t.Fatalf("the configured server: %v", err)
	}
	cfg.AllowPrivateHosts = true
	if err := dial(newNetGuard(cfg), named); err != nil {
		t.Fatalf("private hosts allowed: %v", err)
	}
}

// A pinned certificate is accepted where the usual checks fail; another
// certificate still has to pass them.
func TestTLSConfigAcceptsThePinnedCertificate(t *testing.T) {
	srv := httptest.NewTLSServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) {}))
	defer srv.Close()
	host, port, _ := net.SplitHostPort(strings.TrimPrefix(srv.URL, "https://"))
	pin := certFingerprint(srv.Certificate().Raw)
	handshake := func(certPin string) error {
		server := Endpoint{Host: host, CertPin: certPin}
		conn, err := tls.Dial("tcp", net.JoinHostPort(host, port), tlsConfig(server))
		if err == nil {
			_ = conn.Close()
		}
		return err
	}
	if err := handshake(""); err == nil {
		t.Fatal("a self-signed certificate passed without a pin")
	}
	if err := handshake(strings.ToUpper(pin)); err != nil {
		t.Fatalf("pinned: %v", err)
	}
	// Reported as the usual checks report it, for the user to be told.
	if err := handshake(strings.Repeat("0", 64)); !errors.As(err, new(*tls.CertificateVerificationError)) {
		t.Fatalf("another pin: %v", err)
	}
}

func TestSecurityOfReadsTheAppsFlags(t *testing.T) {
	yes, no := true, false
	for _, c := range []struct {
		legacy             bool
		explicit, starttls *bool
		port               int
		want               string
	}{
		{true, nil, nil, 993, "tls"},
		{true, nil, nil, 143, "starttls"},
		{true, nil, nil, 3143, "none"},
		{false, nil, nil, 993, "none"},
		{true, &no, &yes, 143, "starttls"},
		{true, &no, &no, 993, "none"},
		{true, &yes, &no, 143, "tls"},
		{true, nil, &no, 587, "starttls"},
		{false, nil, &yes, 993, "starttls"},
	} {
		if got := securityOf(c.legacy, c.explicit, c.starttls, c.port); got != c.want {
			t.Errorf("%+v: %s", c, got)
		}
	}
}

// Where mailboxes may be anywhere, a user adds one on the servers they name,
// signing in as they say, with the certificates they accepted; and moves it
// later, its password kept.
func TestAddMailboxOnAnyServer(t *testing.T) {
	g := newGateway(t, "/nonexistent", func(cfg *Config) { cfg.MailboxHosts = mailboxHostsAny })
	var checked []MailAccount
	var passwords []string
	g.srv.checkAccount = func(_ context.Context, account MailAccount, password string) error {
		checked = append(checked, account)
		passwords = append(passwords, password)
		if password != "user1password" {
			return errBadCredentials
		}
		return nil
	}
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	user := g.userID("user1@mail.localhost")
	pin := strings.Repeat("ab", 32)
	status, out := g.callWith(client, "account.addPassword", map[string]any{
		"email": "ada@example.org", "password": "user1password",
		"imap_host": "IMAP.example.org", "imap_port": 143, "smtp_host": "smtp.example.org", "smtp_port": 587,
		"tls": true, "starttls": true, "smtp_tls": false, "smtp_starttls": false,
		"username": "ada", "cert_pin": pin,
	})
	if status != http.StatusOK {
		t.Fatalf("add: %d %s", status, out["error"])
	}
	id := addedAccount(t, out)
	accounts, _ := g.users.accountsOf(user)
	want := MailAccount{
		ID: id, Email: "ada@example.org", Name: "ada@example.org", Username: "ada",
		IMAP: Endpoint{Host: "imap.example.org", Port: 143, Security: "starttls", CertPin: pin},
		SMTP: Endpoint{Host: "smtp.example.org", Port: 587, Security: "none"},
	}
	if len(accounts) != 2 || accounts[1] != want {
		t.Fatalf("accounts: %+v", accounts)
	}
	if len(checked) != 1 || checked[0].IMAP != want.IMAP || checked[0].user() != "ada" {
		t.Fatalf("checked: %+v", checked)
	}

	for name, params := range map[string]map[string]any{
		"no server":   {"email": "x@example.org", "password": "user1password", "smtp_host": "smtp.example.org"},
		"a bad host":  {"email": "x@example.org", "password": "user1password", "imap_host": "imap.example.org/x", "smtp_host": "smtp.example.org"},
		"a bad port":  {"email": "x@example.org", "password": "user1password", "imap_host": "imap.example.org", "imap_port": 70000, "smtp_host": "smtp.example.org"},
		"a bad pin":   {"email": "x@example.org", "password": "user1password", "imap_host": "imap.example.org", "smtp_host": "smtp.example.org", "cert_pin": "abc"},
		"a bad login": {"email": "x@example.org", "password": "wrong", "imap_host": "imap.example.org", "smtp_host": "smtp.example.org"},
	} {
		if status, out := g.callWith(client, "account.addPassword", params); status != http.StatusUnprocessableEntity {
			t.Errorf("%s: %d %s", name, status, out["error"])
		}
	}

	// Guesses count against who they sign in as, whatever address they
	// are added under.
	for i := range 12 {
		g.callWith(client, "account.addPassword", map[string]any{
			"email": fmt.Sprintf("x%d@example.org", i), "password": "guess", "username": "victim",
			"imap_host": "imap.example.org", "smtp_host": "smtp.example.org",
		})
	}
	if status, _ := g.callWith(client, "account.addPassword", map[string]any{
		"email": "y@example.org", "password": "user1password", "username": "victim",
		"imap_host": "imap.example.org", "smtp_host": "smtp.example.org",
	}); status != http.StatusTooManyRequests {
		t.Fatalf("after 12 guesses as one user: %d", status)
	}

	// Moved without a new password: the kept one, tried on the new servers.
	checked, passwords = nil, nil
	status, out = g.callWith(client, "account.addPassword", map[string]any{
		"id": id, "email": "ada@example.org",
		"imap_host": "imap2.example.org", "imap_port": 993, "smtp_host": "smtp.example.org", "smtp_port": 465,
		"username": "ada@example.org",
	})
	if status != http.StatusOK || len(passwords) != 1 || passwords[0] != "user1password" {
		t.Fatalf("move: %d %s, checked with %v", status, out["error"], passwords)
	}
	accounts, _ = g.users.accountsOf(user)
	if moved := accounts[1]; moved.IMAP.Host != "imap2.example.org" || moved.IMAP.Security != "tls" || moved.IMAP.CertPin != "" || moved.Username != "" {
		t.Fatalf("moved: %+v", moved)
	}
	// Reconnected as it is: nothing tried.
	checked = nil
	if status, out := g.callWith(client, "account.addPassword", map[string]any{"id": id, "email": "ada@example.org"}); status != http.StatusOK || len(checked) != 0 {
		t.Fatalf("reconnect as it is: %d %s, %d checks", status, out["error"], len(checked))
	}

	// Signing in again leaves the mailbox where the user put it.
	g.signIn(g.client(), "user1@mail.localhost", "user1password")
	if accounts, _ := g.users.accountsOf(user); accounts[1].IMAP.Host != "imap2.example.org" {
		t.Fatalf("after signing in again: %+v", accounts[1])
	}
}

// The gateway checks a user's server as it connects: one on the loopback is
// refused, unless the administrator allows private hosts.
func TestAddMailboxOnAPrivateServer(t *testing.T) {
	f := newIdleServer(t)
	params := map[string]any{
		"email": "user1@mail.localhost", "password": "secret", "tls": false,
		"imap_host": "localhost", "imap_port": f.endpoint().Port, "smtp_host": "localhost", "smtp_port": 9,
	}
	for _, allow := range []bool{false, true} {
		g := newGateway(t, "/nonexistent", func(cfg *Config) {
			cfg.SignIn, cfg.MailboxHosts, cfg.AllowPrivateHosts = signInLocal, mailboxHostsAny, allow
		})
		g.srv.checkAccount = func(ctx context.Context, account MailAccount, password string) error {
			return checkIMAPLogin(ctx, g.srv.guard, account.IMAP, account.user(), password)
		}
		if _, err := g.users.createLocal("ada", "ada password"); err != nil {
			t.Fatal(err)
		}
		client := g.client()
		g.signIn(client, "ada", "ada password")
		status, out := g.callWith(client, "account.addPassword", params)
		var message string
		_ = json.Unmarshal(out["error"], &message)
		switch {
		case !allow && (status != http.StatusUnprocessableEntity || !strings.Contains(message, "private network")):
			t.Errorf("not allowed: %d %s", status, out["error"])
		case allow && status != http.StatusOK:
			t.Errorf("allowed: %d %s", status, out["error"])
		}
	}
}

// A worker connects to a server a user named on public addresses only, and
// shows a server's certificate and autodiscovers where mailboxes may be
// anywhere.
func TestWorkerGuardsUsersServers(t *testing.T) {
	core := coreBinary(t)
	f := newIdleServer(t)
	probe := map[string]any{"host": "localhost", "port": f.endpoint().Port, "protocol": "imap", "proxy": map[string]any{"mode": "global"}}
	for _, hosts := range []string{mailboxHostsConfigured, mailboxHostsAny} {
		g := newGateway(t, core, func(cfg *Config) { cfg.MailboxHosts = hosts })
		client := g.client()
		g.signIn(client, "user1@mail.localhost", "user1password")
		status, out := g.callWith(client, "account.probeCert", probe)
		switch {
		case hosts == mailboxHostsConfigured && status != http.StatusForbidden:
			t.Errorf("probe with mailboxes on the configured servers: %d %s", status, out["error"])
		case hosts == mailboxHostsAny && !strings.Contains(string(out["error"]), "private network"):
			t.Errorf("probe of a private server: %d %s", status, out["error"])
		}
		// A provider the core knows, answered without the network.
		status, out = g.callWith(client, "account.autodiscover", map[string]any{"email": "ada@fastmail.com"})
		switch {
		case hosts == mailboxHostsConfigured && status != http.StatusForbidden:
			t.Errorf("autodiscover with mailboxes on the configured servers: %d %s", status, out["error"])
		case hosts == mailboxHostsAny && (status != http.StatusOK || !strings.Contains(string(out["result"]), "imap.fastmail.com")):
			t.Errorf("autodiscover: %d %s %s", status, out["result"], out["error"])
		}
	}
}

// A certificate the gateway can't verify is told with the marker the app's
// account dialog offers to trust it on.
func TestUntrustedCertificateCarriesTheAppsMarker(t *testing.T) {
	g := newGateway(t, "/nonexistent", func(cfg *Config) { cfg.MailboxHosts = mailboxHostsAny })
	g.srv.checkAccount = func(context.Context, MailAccount, string) error {
		return fmt.Errorf("mail server: %w", &tls.CertificateVerificationError{Err: errors.New("self-signed")})
	}
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	status, out := g.callWith(client, "account.addPassword", map[string]any{
		"email": "ada@example.org", "password": "pw", "imap_host": "imap.example.org", "smtp_host": "smtp.example.org",
	})
	if status != http.StatusUnprocessableEntity || !strings.Contains(string(out["error"]), "untrusted-certificate") {
		t.Fatalf("%d %s", status, out["error"])
	}
}

// The page offers what the server takes: with mailboxes on any server, Gmail
// and Outlook.com, and the servers' names asked for; else neither.
func TestSystemCheckTellsWhereMailboxesMayBe(t *testing.T) {
	for _, hosts := range []string{mailboxHostsConfigured, mailboxHostsAny} {
		g := newGateway(t, "", func(cfg *Config) { cfg.MailboxHosts = hosts })
		client := g.client()
		g.signIn(client, "user1@mail.localhost", "user1password")
		_, out := g.call(client, "system.check", nil)
		var check struct {
			Addable bool   `json:"mailboxes_addable"`
			Hosts   string `json:"mailbox_hosts"`
			Gmail   bool   `json:"gmail_oauth_configured"`
			Outlook bool   `json:"outlook_oauth_configured"`
		}
		if err := json.Unmarshal(out["result"], &check); err != nil {
			t.Fatal(err)
		}
		anyHost := hosts == mailboxHostsAny
		if !check.Addable || check.Hosts != hosts || check.Gmail != anyHost || check.Outlook != anyHost {
			t.Fatalf("%s: %s", hosts, out["result"])
		}
	}
}
