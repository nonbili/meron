package meron

import (
	"fmt"
	"testing"
)

// The UI reads each account's signature override back from account.list, so a
// field missing from the Account struct reads as "setting lost on restart".
func TestAccountListKeepsSignatureOverride(t *testing.T) {
	app, _ := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{
		"accounts": []any{map[string]any{
			"id":        "acc",
			"email":     "user@example.com",
			"signature": map[string]any{"mode": "custom", "html": "<p>Ping</p>"},
		}},
	}})

	res, err := app.accountList()
	if err != nil {
		t.Fatal(err)
	}
	accounts := res.(map[string]any)["accounts"].([]Account)
	if len(accounts) != 1 {
		t.Fatalf("accounts = %#v, want one", accounts)
	}
	signature := accounts[0].Signature
	if signature == nil || signature.Mode != SignatureModeCustom || signature.HTML != "<p>Ping</p>" {
		t.Fatalf("signature = %#v, want the stored override", accounts[0].Signature)
	}
}

func TestAccountSetSaveSentCopyMapsNullableValue(t *testing.T) {
	app, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"ok": true}},
		sidecarResponsePlan{Result: map[string]any{"ok": true}},
	)

	if _, err := app.accountSetSaveSentCopy(map[string]any{"id": "acc", "value": true}); err != nil {
		t.Fatal(err)
	}
	if _, err := app.accountSetSaveSentCopy(map[string]any{"id": "acc", "value": nil}); err != nil {
		t.Fatal(err)
	}

	if len(writer.calls) != 2 {
		t.Fatalf("sidecar calls = %#v, want two calls", writer.calls)
	}
	assertCall(t, writer.calls[0], "account.setSaveSentCopy", map[string]any{"account": "acc", "value": true})
	assertCall(t, writer.calls[1], "account.setSaveSentCopy", map[string]any{"account": "acc", "value": nil})
}

func TestAccountAddPasswordReconnectKeepsExistingID(t *testing.T) {
	app, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"accounts": []any{map[string]any{
			"id": "legacy-ada-example-com", "email": "ada@example.com",
		}}}},
		sidecarResponsePlan{Result: map[string]any{"ok": true}},
		sidecarResponsePlan{Result: map[string]any{"ok": true}},
	)
	result, err := app.accountAddPassword(map[string]any{
		"id": "legacy-ada-example-com", "email": "ada@example.com",
		"imap_host": "127.0.0.1", "smtp_host": "127.0.0.1",
		"username": "ada@example.com", "password": "secret",
	})
	if err != nil {
		t.Fatal(err)
	}
	const want = "legacy-ada-example-com"
	if got := writer.calls[1].Params["id"]; got != want {
		t.Fatalf("account.connect id = %#v, want %q", got, want)
	}
	if got := writer.calls[2].Params["account"]; got != want {
		t.Fatalf("watch.start account = %#v, want %q", got, want)
	}
	if got := result.(map[string]any)["account"].(Account).ID; got != want {
		t.Fatalf("returned account ID = %q, want %q", got, want)
	}
}

// An account whose server certificate the user accepted only stays reachable if
// the pin reaches the core with the connection settings.
func TestAccountAddPasswordForwardsAcceptedCertificate(t *testing.T) {
	app, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"accounts": []any{}}},
		sidecarResponsePlan{Result: map[string]any{"ok": true}}, // account.connect
		sidecarResponsePlan{Result: map[string]any{"ok": true}}, // watch.start
	)

	if _, err := app.accountAddPassword(map[string]any{
		"email":     "user@example.com",
		"imap_host": "127.0.0.1",
		"imap_port": 1143,
		"smtp_host": "127.0.0.1",
		"smtp_port": 1025,
		"username":  "user@example.com",
		"password":  "bridge-password",
		"cert_pin":  "  AB12  ",
	}); err != nil {
		t.Fatal(err)
	}

	if writer.calls[1].Method != "account.connect" {
		t.Fatalf("second call = %q, want account.connect", writer.calls[1].Method)
	}
	if got := writer.calls[1].Params["cert_pin"]; got != "AB12" {
		t.Fatalf("cert_pin = %#v, want the trimmed pin", got)
	}
}

// Accounts on servers with a normal certificate must not carry a pin at all —
// an empty one would be persisted and read back as "pinned to nothing".
func TestAccountAddPasswordOmitsEmptyCertificatePin(t *testing.T) {
	app, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"accounts": []any{}}},
		sidecarResponsePlan{Result: map[string]any{"ok": true}},
		sidecarResponsePlan{Result: map[string]any{"ok": true}},
	)

	if _, err := app.accountAddPassword(map[string]any{
		"email":     "user@example.com",
		"imap_host": "imap.example.com",
		"smtp_host": "smtp.example.com",
		"username":  "user@example.com",
		"password":  "secret",
		"cert_pin":  "",
	}); err != nil {
		t.Fatal(err)
	}

	if _, ok := writer.calls[1].Params["cert_pin"]; ok {
		t.Fatalf("params = %#v, want no cert_pin key", writer.calls[1].Params)
	}
}

// Accepting a certificate for an existing account must pin only the server the
// user was shown; the other server keeps whatever it already trusted.
func TestAccountSetCertPinForwardsOnlyTheAcceptedServer(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"ok": true}})

	if _, err := app.accountSetCertPin(map[string]any{
		"id":            "acc",
		"smtp_cert_pin": " 6f69d6a7 ",
	}); err != nil {
		t.Fatal(err)
	}

	if got := writer.calls[0].Params["smtp_cert_pin"]; got != "6f69d6a7" {
		t.Fatalf("smtp_cert_pin = %#v, want the trimmed pin", got)
	}
	if _, ok := writer.calls[0].Params["cert_pin"]; ok {
		t.Fatalf("params = %#v, want no cert_pin key", writer.calls[0].Params)
	}
}

func TestAccountSetCertPinRequiresAnAccount(t *testing.T) {
	app, _ := newMailHandlerTestApp(t)

	if _, err := app.accountSetCertPin(map[string]any{"cert_pin": "abc"}); err == nil {
		t.Fatal("want an error for a pin with no account")
	}
}

// The probe must take the same route as the connection that failed: an account
// on its own proxy is otherwise reached over a different path, or not at all.
func TestAccountProbeCertForwardsTheAccountProxy(t *testing.T) {
	app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"certificate": map[string]any{}}})

	if _, err := app.accountProbeCert(map[string]any{
		"host":     "127.0.0.1",
		"port":     1025,
		"protocol": "smtp",
		"starttls": true,
		"proxy":    map[string]any{"mode": "socks5", "host": "127.0.0.1", "port": 9050},
	}); err != nil {
		t.Fatal(err)
	}

	params := writer.calls[0].Params
	proxy, _ := params["proxy"].(map[string]any)
	if proxy["mode"] != "socks5" || proxy["port"] != float64(9050) {
		t.Fatalf("proxy = %#v, want the account's own proxy", params["proxy"])
	}
	if params["protocol"] != "smtp" || params["starttls"] != true {
		t.Fatalf("params = %#v, want the submission server with STARTTLS", params)
	}
}

func TestAccountAddPasswordOmittedPassword(t *testing.T) {
	for _, tc := range []struct {
		name      string
		id        string
		email     string
		blank     bool
		wantError bool
	}{
		{"existing account keeps secret", "legacy", "user@example.com", false, false},
		{"new account requires secret", "", "user@example.com", false, true},
		{"changed email requires secret", "legacy", "other@example.com", false, true},
		{"explicit blank requires secret", "legacy", "user@example.com", true, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			app, writer := newMailHandlerTestApp(t,
				sidecarResponsePlan{Result: map[string]any{"accounts": []any{map[string]any{"id": "legacy", "email": "user@example.com"}}}},
				sidecarResponsePlan{Result: map[string]any{"ok": true}},
				sidecarResponsePlan{Result: map[string]any{"ok": true}},
			)
			payload := map[string]any{"id": tc.id, "email": tc.email, "imap_host": "imap.example.com", "smtp_host": "smtp.example.com", "username": tc.email}
			if tc.blank {
				payload["password"] = ""
			}
			_, err := app.accountAddPassword(payload)
			if (err != nil) != tc.wantError {
				t.Fatalf("error = %v, wantError %v", err, tc.wantError)
			}
			for _, call := range writer.calls {
				if call.Method == "account.connect" {
					if tc.wantError {
						t.Fatal("invalid edit reached account.connect")
					}
					if _, ok := call.Params["password"]; ok {
						t.Fatal("omitted password must remain omitted")
					}
				}
			}
		})
	}
}

func TestAccountOAuthReconnectID(t *testing.T) {
	for _, provider := range []string{"gmail", "outlook"} {
		for _, email := range []string{" USER@example.com ", "other@example.com"} {
			t.Run(provider+"/"+email, func(t *testing.T) {
				app, writer := newMailHandlerTestApp(t,
					sidecarResponsePlan{Result: map[string]any{"accounts": []any{map[string]any{"id": "legacy", "email": "user@example.com"}}}},
					oauthMailboxPlan(provider),
					sidecarResponsePlan{Result: map[string]any{"ok": true}},
					sidecarResponsePlan{Result: map[string]any{"ok": true}},
				)
				payload := map[string]any{"id": "legacy", "email": email, "avatar_url": "/media/avatar.png", "access_token": "test-access", "refresh_token": "test-refresh"}
				var result any
				var err error
				if provider == "gmail" {
					result, err = app.accountAddOAuth("gmail", payload)
				} else {
					result, err = app.accountAddOAuth("outlook", payload)
				}
				if err != nil {
					t.Fatal(err)
				}
				want := "legacy"
				if accountID(email) != "user@example.com" {
					want = accountID(email)
				}
				if got := writer.calls[1]; got.Method != "oauth.mailbox" || got.Params["provider"] != provider {
					t.Fatalf("mailbox call = %#v", got)
				}
				if got := writer.calls[2].Params["id"]; got != want {
					t.Fatalf("connect id = %v, want %v", got, want)
				}
				box := oauthMailboxPlan(provider).Result.(map[string]any)
				for _, key := range []string{"auth_type", "host", "port", "smtp_host", "smtp_port", "smtp_tls", "smtp_starttls"} {
					if got := writer.calls[2].Params[key]; fmt.Sprint(got) != fmt.Sprint(box[key]) {
						t.Fatalf("connect %s = %v, want %v", key, got, box[key])
					}
				}
				if got := writer.calls[3].Params["account"]; got != want {
					t.Fatalf("watch account = %v, want %v", got, want)
				}
				account := result.(map[string]any)["account"].(Account)
				if account.ID != want {
					t.Fatalf("returned id = %v, want %v", account.ID, want)
				}
				gotBox := map[string]any{"auth_type": account.AuthType, "host": account.IMAPHost, "port": account.IMAPPort, "smtp_host": account.SMTPHost, "smtp_port": account.SMTPPort, "smtp_tls": deref(account.SMTPTLS), "smtp_starttls": deref(account.SMTPStartTLS)}
				if fmt.Sprint(gotBox) != fmt.Sprint(box) {
					t.Fatalf("returned servers = %v, want %v", gotBox, box)
				}
			})
		}
	}
}

func TestAccountReconnectUnavailableEngine(t *testing.T) {
	for _, provider := range []string{"password", "gmail", "outlook"} {
		for _, state := range []string{"nil", "stopped"} {
			t.Run(provider+"/"+state, func(t *testing.T) {
				app := &App{}
				if state == "stopped" {
					app.sidecar = &Sidecar{}
				}
				payload := map[string]any{"id": "legacy", "email": "user@example.com", "imap_host": "imap.example.com", "smtp_host": "smtp.example.com", "username": "user@example.com", "password": "secret", "avatar_url": "/media/avatar.png", "access_token": "access", "refresh_token": "refresh"}
				_, err := addAccountForTest(app, provider, payload)
				if err == nil || err.Error() != app.engineUnavailable().Error() {
					t.Fatalf("error = %v, want engine unavailable", err)
				}
			})
		}
	}
}

func TestAccountSaveRejectsAnotherExistingMailbox(t *testing.T) {
	for _, provider := range []string{"password", "gmail", "outlook"} {
		for _, existingID := range []string{"", "account-a"} {
			t.Run(provider+"/"+existingID, func(t *testing.T) {
				app, writer := newMailHandlerTestApp(t, sidecarResponsePlan{Result: map[string]any{"accounts": []any{
					map[string]any{"id": "account-a", "email": "a@example.com"},
					map[string]any{"id": "legacy-b", "email": "b@example.com"},
				}}})
				payload := map[string]any{"id": existingID, "email": " B@example.com ", "imap_host": "imap.example.com", "smtp_host": "smtp.example.com", "username": "b@example.com", "password": "secret", "avatar_url": "/media/avatar.png", "access_token": "access", "refresh_token": "refresh"}
				_, err := addAccountForTest(app, provider, payload)
				if err == nil || err.Error() != "email belongs to an existing account; edit or reconnect that account instead" {
					t.Fatalf("error = %v, want duplicate account rejection", err)
				}
				if len(writer.calls) != 1 || writer.calls[0].Method != "account.list" {
					t.Fatalf("calls = %#v, want only account.list", writer.calls)
				}
			})
		}
	}
}

func addAccountForTest(app *App, provider string, payload map[string]any) (any, error) {
	switch provider {
	case "gmail":
		return app.accountAddOAuth("gmail", payload)
	case "outlook":
		return app.accountAddOAuth("outlook", payload)
	default:
		return app.accountAddPassword(payload)
	}
}
