//go:build linux && !server

package meron

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"os/exec"
	"strings"
	"testing"

	"github.com/godbus/dbus/v5"
)

// fakeGoa answers as GNOME Online Accounts does, on a session bus of its own.
type fakeGoa struct{ objects goaObjects }

func (f fakeGoa) GetManagedObjects() (goaObjects, *dbus.Error) { return f.objects, nil }

type fakeGoaPasswords map[string]string

func (f fakeGoaPasswords) GetPassword(id string) (string, *dbus.Error) {
	password, ok := f[id]
	if !ok {
		return "", dbus.NewError("org.gnome.OnlineAccounts.Error.Failed", []any{"no credentials"})
	}
	return password, nil
}

func goaProps(values map[string]any) map[string]dbus.Variant {
	props := map[string]dbus.Variant{}
	for name, value := range values {
		props[name] = dbus.MakeVariant(value)
	}
	return props
}

func goaMailObject(id string, change map[string]any) map[string]map[string]dbus.Variant {
	mail := map[string]any{
		"EmailAddress": "ada@example.test", "Name": "Ada Example", "ImapSupported": true,
		"ImapHost": "imap.example.test", "ImapUserName": "ada", "ImapUseSsl": true, "ImapUseTls": false,
		"SmtpSupported": true, "SmtpHost": "smtp.example.test:2587", "SmtpUserName": "ada",
		"SmtpUseAuth": true, "SmtpUseSsl": false, "SmtpUseTls": true,
	}
	for name, value := range change {
		mail[name] = value
	}
	return map[string]map[string]dbus.Variant{
		goaAccount: goaProps(map[string]any{
			"Id": id, "ProviderType": "imap_smtp", "ProviderName": "IMAP and SMTP",
			"Identity": "ada@example.test", "PresentationIdentity": "ada@example.test",
		}),
		goaPassword: {},
		goaMail:     goaProps(mail),
	}
}

func goaDavObject(id, kind string) map[string]map[string]dbus.Variant {
	return map[string]map[string]dbus.Variant{
		goaAccount: goaProps(map[string]any{
			"Id": id, "ProviderType": kind, "ProviderName": "Nextcloud",
			"Identity": "ada", "PresentationIdentity": "ada@cloud.example.test",
		}),
		goaPassword: {},
		goaCalendar: goaProps(map[string]any{"Uri": "https://ada@cloud.example.test/remote.php/dav", "AcceptSslErrors": false}),
		goaContacts: goaProps(map[string]any{"Uri": "https://ada%40home@cloud.example.test:8443/remote.php/dav/"}),
	}
}

func startFakeGoa(t *testing.T, objects goaObjects, passwords map[dbus.ObjectPath]fakeGoaPasswords) {
	t.Helper()
	daemon, err := exec.LookPath("dbus-daemon")
	if err != nil {
		t.Skip("no dbus-daemon")
	}
	cmd := exec.Command(daemon, "--session", "--nofork", "--print-address")
	out, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Skipf("dbus-daemon: %v", err)
	}
	t.Cleanup(func() { _ = cmd.Process.Kill(); _ = cmd.Wait() })
	address, err := bufio.NewReader(out).ReadString('\n')
	if err != nil {
		t.Skipf("dbus-daemon gave no address: %v", err)
	}
	t.Setenv("DBUS_SESSION_BUS_ADDRESS", strings.TrimSpace(address))
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close() })
	if err := conn.Export(fakeGoa{objects}, goaPath, "org.freedesktop.DBus.ObjectManager"); err != nil {
		t.Fatal(err)
	}
	for path, answers := range passwords {
		if err := conn.Export(answers, path, goaPassword); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := conn.RequestName(goaDestination, dbus.NameFlagDoNotQueue); err != nil {
		t.Fatal(err)
	}
}

func TestOnlineAccountsList(t *testing.T) {
	google := goaDavObject("google", "google")
	off := goaDavObject("off", "webdav")
	delete(off, goaCalendar)
	delete(off, goaContacts)
	startFakeGoa(t, goaObjects{
		goaPath + "/Accounts/mail":   goaMailObject("mail", nil),
		goaPath + "/Accounts/cloud":  goaDavObject("cloud", "owncloud"),
		goaPath + "/Accounts/google": google,
		goaPath + "/Accounts/off":    off,
		goaPath + "/Manager":         {"org.gnome.OnlineAccounts.Manager": {}},
	}, nil)
	app := NewApp()
	res, err := app.InvokeContext(context.Background(), "onlineAccounts.list", nil)
	if err != nil {
		t.Fatal(err)
	}
	got, err := json.Marshal(res)
	if err != nil {
		t.Fatal(err)
	}
	want := `{"accounts":[` +
		`{"id":"cloud","name":"ada@cloud.example.test","provider":"Nextcloud",` +
		`"calendar":{"server":"https://cloud.example.test/remote.php/dav","username":"ada"},` +
		`"contacts":{"server":"https://cloud.example.test:8443/remote.php/dav/","username":"ada"}},` +
		`{"id":"mail","name":"ada@example.test","provider":"IMAP and SMTP",` +
		`"mail":{"email":"ada@example.test","sender_name":"Ada Example","username":"ada",` +
		`"imap_host":"imap.example.test","imap_port":993,"imap_security":"tls",` +
		`"smtp_host":"smtp.example.test","smtp_port":2587,"smtp_security":"starttls"}}]}`
	if string(got) != want {
		t.Fatalf("accounts =\n%s\nwant\n%s", got, want)
	}
}

// Without the service (most desktops, a sandbox), there are none to offer.
func TestOnlineAccountsListWithoutService(t *testing.T) {
	t.Setenv("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus")
	res, err := NewApp().InvokeContext(context.Background(), "onlineAccounts.list", nil)
	if err != nil {
		t.Fatal(err)
	}
	if got, _ := json.Marshal(res); string(got) != `{"accounts":[]}` {
		t.Fatalf("accounts = %s", got)
	}
}

func TestOnlineAccountPasswords(t *testing.T) {
	const base = goaPath + "/Accounts/"
	same := fakeGoaPasswords{"imap-password": "mail-secret", "smtp-password": "mail-secret"}
	startFakeGoa(t, goaObjects{
		base + "mail":     goaMailObject("mail", nil),
		base + "username": goaMailObject("username", map[string]any{"SmtpUserName": "relay"}),
		base + "password": goaMailObject("password", nil),
		base + "cloud":    goaDavObject("cloud", "owncloud"),
	}, map[dbus.ObjectPath]fakeGoaPasswords{
		base + "mail":     same,
		base + "username": same,
		base + "password": {"imap-password": "one", "smtp-password": "two"},
		base + "cloud":    {"password": "cloud-secret"},
	})
	for _, tc := range []struct {
		name, command, id, typed, want string
		err                            error
	}{
		{"mail", "account.addPassword", "mail", "", "mail-secret", nil},
		{"typed wins", "account.addPassword", "mail", "typed", "typed", nil},
		{"other outgoing username", "account.addPassword", "username", "", "", errOnlineAccountSMTPLogin},
		{"other outgoing password", "account.addPassword", "password", "", "", errOnlineAccountSMTPLogin},
		{"calendar", "caldav.add", "cloud", "", "cloud-secret", nil},
		{"contacts", "carddav.add", "cloud", "", "cloud-secret", nil},
		{"removed since", "caldav.add", "gone", "", "", errOnlineAccountMissing},
	} {
		t.Run(tc.name, func(t *testing.T) {
			payload := map[string]any{"online_account_id": tc.id, "password": tc.typed}
			for name, value := range goaPayload(tc.command) {
				payload[name] = value
			}
			got, err := withOnlineAccountPassword(context.Background(), tc.command, payload)
			if !errors.Is(err, tc.err) {
				t.Fatalf("error = %v, want %v", err, tc.err)
			}
			if err != nil {
				return
			}
			if got["password"] != tc.want || got["username"] != "ada" {
				t.Fatalf("payload = %#v", got)
			}
			if _, ok := got["online_account_id"]; ok {
				t.Fatal("the account's id went on to the core")
			}
		})
	}
}

// goaPayload is what an unedited form sends for goaMailObject or goaDavObject.
func goaPayload(command string) map[string]any {
	switch command {
	case "caldav.add":
		return map[string]any{"server_url": "https://cloud.example.test/remote.php/dav", "username": "ada"}
	case "carddav.add":
		return map[string]any{"server_url": "https://cloud.example.test:8443/remote.php/dav/", "username": "ada"}
	}
	return map[string]any{
		"username":  "ada",
		"imap_host": "imap.example.test", "imap_port": 993, "tls": true, "starttls": false,
		"smtp_host": "smtp.example.test", "smtp_port": 2587, "smtp_tls": false, "smtp_starttls": true,
	}
}

// A password is GNOME's to send only where GNOME sends it: an edited form
// needs one typed.
func TestOnlineAccountPasswordStaysWithItsServers(t *testing.T) {
	const base = goaPath + "/Accounts/"
	startFakeGoa(t, goaObjects{
		base + "mail":  goaMailObject("mail", nil),
		base + "cloud": goaDavObject("cloud", "owncloud"),
	}, map[dbus.ObjectPath]fakeGoaPasswords{
		base + "mail":  {"imap-password": "mail-secret", "smtp-password": "mail-secret"},
		base + "cloud": {"password": "cloud-secret"},
	})
	for _, tc := range []struct {
		command, id, field string
		value              any
	}{
		{"account.addPassword", "mail", "imap_host", "other.example.test"},
		{"account.addPassword", "mail", "imap_port", 143},
		{"account.addPassword", "mail", "tls", false},
		{"account.addPassword", "mail", "smtp_host", "other.example.test"},
		{"account.addPassword", "mail", "smtp_port", 25},
		{"account.addPassword", "mail", "smtp_starttls", false},
		{"account.addPassword", "mail", "username", "sam"},
		{"caldav.add", "cloud", "server_url", "http://cloud.example.test/remote.php/dav"},
		{"carddav.add", "cloud", "server_url", "https://other.example.test/"},
		{"carddav.add", "cloud", "username", "sam"},
		// An account without that service has no servers for it.
		{"account.addPassword", "cloud", "imap_host", "imap.example.test"},
		{"caldav.add", "mail", "username", "ada"},
	} {
		payload := goaPayload(tc.command)
		payload["online_account_id"], payload[tc.field] = tc.id, tc.value
		if got, err := withOnlineAccountPassword(context.Background(), tc.command, payload); !errors.Is(err, errOnlineAccountChanged) {
			t.Errorf("%s with %s=%v: %v %v", tc.command, tc.field, tc.value, got, err)
		}
	}
}

// The core gets the password under its own name, and the page's payload is
// left as it was.
func TestAddCalendarFromOnlineAccount(t *testing.T) {
	startFakeGoa(t, goaObjects{goaPath + "/Accounts/cloud": goaDavObject("cloud", "webdav")},
		map[dbus.ObjectPath]fakeGoaPasswords{goaPath + "/Accounts/cloud": {"password": "cloud-secret"}})
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{}})
	payload := map[string]any{"server_url": "https://cloud.example.test/remote.php/dav", "username": "ada", "password": "", "online_account_id": "cloud"}
	if _, err := app.InvokeContext(context.Background(), "caldav.add", payload); err != nil {
		t.Fatal(err)
	}
	assertCall(t, writer.calls[0], "caldav.add", map[string]any{
		"server_url": "https://cloud.example.test/remote.php/dav", "username": "ada", "password": "cloud-secret",
	})
	if payload["password"] != "" {
		t.Fatal("the password was written to the page's payload")
	}
}
