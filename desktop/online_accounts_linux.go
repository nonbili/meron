//go:build linux

package meron

import (
	"context"
	"fmt"
	"sort"

	"github.com/godbus/dbus/v5"
)

const (
	goaDestination = "org.gnome.OnlineAccounts"
	goaPath        = "/org/gnome/OnlineAccounts"
	goaAccount     = "org.gnome.OnlineAccounts.Account"
	goaMail        = "org.gnome.OnlineAccounts.Mail"
	goaCalendar    = "org.gnome.OnlineAccounts.Calendar"
	goaContacts    = "org.gnome.OnlineAccounts.Contacts"
	goaPassword    = "org.gnome.OnlineAccounts.PasswordBased"
)

// goaProviders are the kinds of account that sign in with a password to
// servers of standard protocols. Google and Microsoft are left out: their
// tokens are GNOME's own, and Meron has its own sign-in for them.
var goaProviders = map[string]bool{"imap_smtp": true, "owncloud": true, "webdav": true}

// goaObjects is what ObjectManager.GetManagedObjects answers: the properties
// of each interface of each object. An account has the Mail, Calendar and
// Contacts interfaces only while those are switched on in GNOME Settings.
type goaObjects map[dbus.ObjectPath]map[string]map[string]dbus.Variant

func goaText(props map[string]dbus.Variant, name string) string {
	value, _ := props[name].Value().(string)
	return value
}

func goaFlag(props map[string]dbus.Variant, name string) bool {
	value, _ := props[name].Value().(bool)
	return value
}

func goaManagedObjects(ctx context.Context, conn *dbus.Conn) (goaObjects, error) {
	var objects goaObjects
	err := conn.Object(goaDestination, goaPath).
		CallWithContext(ctx, "org.freedesktop.DBus.ObjectManager.GetManagedObjects", 0).
		Store(&objects)
	return objects, err
}

func readOnlineAccounts(ctx context.Context) ([]onlineAccount, error) {
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		return nil, err
	}
	defer conn.Close()
	objects, err := goaManagedObjects(ctx, conn)
	if err != nil {
		return nil, err
	}
	return goaAccounts(objects), nil
}

// goaAccounts are the accounts with something Meron can connect, by name.
func goaAccounts(objects goaObjects) []onlineAccount {
	accounts := []onlineAccount{}
	for _, interfaces := range objects {
		if account, ok := goaParseAccount(interfaces); ok {
			accounts = append(accounts, account)
		}
	}
	sort.Slice(accounts, func(i, j int) bool {
		if accounts[i].Name != accounts[j].Name {
			return accounts[i].Name < accounts[j].Name
		}
		return accounts[i].ID < accounts[j].ID
	})
	return accounts
}

func goaParseAccount(interfaces map[string]map[string]dbus.Variant) (onlineAccount, bool) {
	props, ok := interfaces[goaAccount]
	if _, password := interfaces[goaPassword]; !ok || !password || !goaProviders[goaText(props, "ProviderType")] {
		return onlineAccount{}, false
	}
	identity := goaText(props, "Identity")
	account := onlineAccount{
		ID:       goaText(props, "Id"),
		Name:     goaText(props, "PresentationIdentity"),
		Provider: goaText(props, "ProviderName"),
		Calendar: goaDav(interfaces[goaCalendar], identity),
		Contacts: goaDav(interfaces[goaContacts], identity),
	}
	if account.Name == "" {
		account.Name = identity
	}
	if mail := interfaces[goaMail]; goaFlag(mail, "ImapSupported") && goaText(mail, "ImapHost") != "" {
		m := &onlineMailAccount{
			Email:      goaText(mail, "EmailAddress"),
			SenderName: goaText(mail, "Name"),
			Username:   goaText(mail, "ImapUserName"),
		}
		m.IMAPHost, m.IMAPPort, m.IMAPSecurity = onlineMailServer(
			goaText(mail, "ImapHost"), goaFlag(mail, "ImapUseSsl"), goaFlag(mail, "ImapUseTls"), 993, 143, 143)
		if goaFlag(mail, "SmtpSupported") {
			m.SMTPHost, m.SMTPPort, m.SMTPSecurity = onlineMailServer(
				goaText(mail, "SmtpHost"), goaFlag(mail, "SmtpUseSsl"), goaFlag(mail, "SmtpUseTls"), 465, 587, 25)
			if goaFlag(mail, "SmtpUseAuth") {
				m.smtpUsername = goaText(mail, "SmtpUserName")
			}
		}
		account.Mail = m
	}
	return account, account.ID != "" && (account.Mail != nil || account.Calendar != nil || account.Contacts != nil)
}

func goaDav(props map[string]dbus.Variant, username string) *onlineDavAccount {
	server := onlineDavServer(goaText(props, "Uri"))
	if server == "" || username == "" {
		return nil
	}
	return &onlineDavAccount{Server: server, Username: username}
}

// readOnlineAccountPassword asks GNOME for the password a setup command needs:
// that of the account's mail servers, or of its calendars and contacts.
func readOnlineAccountPassword(ctx context.Context, id, command string, payload map[string]any) (string, error) {
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		return "", fmt.Errorf("GNOME Online Accounts: %w", err)
	}
	defer conn.Close()
	objects, err := goaManagedObjects(ctx, conn)
	if err != nil {
		return "", fmt.Errorf("GNOME Online Accounts: %w", err)
	}
	for path, interfaces := range objects {
		account, ok := goaParseAccount(interfaces)
		if !ok || account.ID != id {
			continue
		}
		if !onlineAccountMatches(account, command, payload) {
			return "", errOnlineAccountChanged
		}
		read := func(name string) (password string, err error) {
			err = conn.Object(goaDestination, path).
				CallWithContext(ctx, goaPassword+".GetPassword", 0, name).
				Store(&password)
			if err != nil {
				err = fmt.Errorf("GNOME Online Accounts: %w", err)
			}
			return password, err
		}
		if command != "account.addPassword" {
			return read("password")
		}
		password, err := read("imap-password")
		if err != nil {
			return "", err
		}
		if account.Mail.smtpUsername != account.Mail.Username {
			return "", errOnlineAccountSMTPLogin
		}
		sending, err := read("smtp-password")
		if err != nil {
			return "", err
		}
		if sending != password {
			return "", errOnlineAccountSMTPLogin
		}
		return password, nil
	}
	return "", errOnlineAccountMissing
}
