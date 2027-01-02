package meron

import (
	"encoding/json"
	"reflect"
	"testing"
)

func TestSelectedTLSMode(t *testing.T) {
	trueValue := true
	falseValue := false
	tests := []struct {
		name        string
		legacyTLS   bool
		explicitTLS *bool
		starttls    *bool
		port        uint16
		wantTLS     bool
		wantStart   bool
	}{
		{"legacy implicit TLS", true, nil, nil, 993, true, false},
		{"legacy STARTTLS", true, nil, nil, 587, false, true},
		{"explicit implicit TLS", true, &trueValue, nil, 143, true, false},
		{"explicit STARTTLS", true, nil, &trueValue, 993, false, true},
		{"lone false STARTTLS keeps port inference", true, nil, &falseValue, 587, false, true},
		{"explicit plaintext", true, &falseValue, &falseValue, 993, false, false},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			gotTLS, gotStart := selectedTLSMode(tt.legacyTLS, tt.explicitTLS, tt.starttls, tt.port)
			if gotTLS != tt.wantTLS || gotStart != tt.wantStart {
				t.Fatalf("selectedTLSMode() = (%v, %v), want (%v, %v)", gotTLS, gotStart, tt.wantTLS, tt.wantStart)
			}
		})
	}
}

func TestDecodeAccountsKeepsRSSPrefs(t *testing.T) {
	accounts := decodeAccounts(map[string]any{"accounts": []any{map[string]any{
		"id":                        "rss-1",
		"rss_sync_interval_minutes": float64(30),
		"rss_retention_limit":       float64(200),
	}}})
	if len(accounts) != 1 || deref(accounts[0].RSSSyncIntervalMinutes) != 30 || deref(accounts[0].RSSRetentionLimit) != 200 {
		t.Fatalf("RSS prefs not kept: %+v", accounts)
	}
}

// The bridge reads account.list into the Account type generated from the core
// and hands it on to the frontend: what the frontend gets must be exactly what
// the core sent, nulls and absent fields included.
func TestAccountListPassesTheCoreAccountsThroughUnchanged(t *testing.T) {
	core := `{"accounts":[
		{"id":"mail","email":"ada@example.com","display_name":"Ada","sender_name":"","avatar_url":"","provider":"custom",
		 "engine":"meron_mail","auth_type":"password","username":"ada","imap_host":"imap.example.com","imap_port":993,
		 "smtp_host":"smtp.example.com","smtp_port":587,"tls":true,"starttls":false,"smtp_tls":false,"smtp_starttls":true,
		 "load_remote_images":false,"included_in_unified":true,"muted":false,"paused":false,"conversation_html":true,
		 "save_sent_copy":null,"chat_wallpaper":{"kind":"preset","presetId":"grid"},"color":null,"from_sync":false,
		 "sort_order":0,"invite_calendar":"","compose_defaults":{"from":"a@example.com","reply_to":"team@example.com","cc":"","bcc":"a@example.com"},"aliases":[{"email":"a@example.com","name":""},
		 {"email":"b@example.com","name":"B","send_via":"other","smtp":{"host":"relay","port":587,"security":"starttls","user":""}}],
		 "signature":{"mode":"custom","html":"<p>A</p>","signatures":[{"id":"1","name":"","html":"<p>A</p>"}],"defaultId":"1"},
		 "proxy":{"mode":"socks5","host":"127.0.0.1","port":9050,"username":"","password":""},
		 "cert_pin":null,"smtp_cert_pin":"ab12","needs_reconnect":false},
		{"id":"rss","email":"rss.local","display_name":"News","sender_name":"","avatar_url":"","provider":"rss",
		 "auth_type":"rss","imap_host":"","imap_port":0,"smtp_host":"","smtp_port":0,"tls":false,"load_remote_images":true,
		 "included_in_unified":true,"muted":false,"paused":false,"conversation_html":true,"save_sent_copy":null,
		 "chat_wallpaper":{"kind":"custom","url":"file:///w.png"},"color":"#3b82f6","from_sync":true,"sort_order":1,
		 "rss_sync_interval_minutes":60,"rss_retention_limit":0,"invite_calendar":null,"compose_defaults":null,"signature":null,
		 "cert_pin":null,"smtp_cert_pin":null},
		{"id":"local","email":"","display_name":"Local Folders","sender_name":"","avatar_url":"","provider":"local",
		 "auth_type":"local","imap_host":"","imap_port":0,"smtp_host":"","smtp_port":0,"tls":false,
		 "load_remote_images":false,"included_in_unified":false,"muted":false,"paused":false,"conversation_html":true,
		 "save_sent_copy":false,"chat_wallpaper":null,"color":null,"from_sync":false,"sort_order":2,
		 "invite_calendar":null,"compose_defaults":null,"signature":null,"proxy":{"mode":"global"},"cert_pin":null,"smtp_cert_pin":null}
	]}`
	var sent map[string]any
	if err := json.Unmarshal([]byte(core), &sent); err != nil {
		t.Fatal(err)
	}
	app, _ := newMailHandlerTestApp(t, sidecarResponsePlan{Result: sent})
	res, err := app.accountList()
	if err != nil {
		t.Fatal(err)
	}
	data, err := json.Marshal(res)
	if err != nil {
		t.Fatal(err)
	}
	var got map[string]any
	if err := json.Unmarshal(data, &got); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(got, sent) {
		t.Fatalf("frontend gets\n%s\nwant what the core sent\n%s", data, core)
	}
}
