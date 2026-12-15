package meron

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func inDemo(t *testing.T, password string) {
	t.Helper()
	old := webDemoPassword
	webDemoPassword = password
	t.Cleanup(func() { webDemoPassword = old })
}

func TestDemoKeepsAccountsAsTheyAre(t *testing.T) {
	inDemo(t, "a public demo password")
	a := &App{ctx: context.Background()}
	refused := []string{"sync.enable", "sync.join", "sync.invite", "sync.set_webdav_proxy"}
	for command := range accountChangingCommands {
		refused = append(refused, command)
	}
	for _, command := range refused {
		if _, err := a.invoke(context.Background(), command, map[string]any{"id": "alice@demo.meron.im"}); err != errAccountsLocked {
			t.Errorf("%s: got %v, want errAccountsLocked", command, err)
		}
	}
	if !refusedInDemo("backup.export", map[string]any{"include_secrets": true}) {
		t.Error("a backup with the accounts' passwords is exported")
	}
	routed := []any{map[string]any{"email": "hi@example.com", "send_via": "other"}}
	if !refusedInDemo("account.setAliases", map[string]any{"aliases": routed}) {
		t.Error("an alias is routed through another account")
	}
	plain := []any{map[string]any{"email": "hi@example.com", "name": "Hi"}}
	if refusedInDemo("account.setAliases", map[string]any{"aliases": plain}) {
		t.Error("a plain alias refused")
	}
	for _, allowed := range []string{"sync.status", "backup.export", "mail.send", "account.setSignature"} {
		if refusedInDemo(allowed, map[string]any{"include_secrets": false}) {
			t.Errorf("%s refused", allowed)
		}
	}
	check, err := a.systemCheck()
	if err != nil {
		t.Fatal(err)
	}
	if locked, _ := check.(map[string]any)["accounts_locked"].(bool); !locked {
		t.Fatal("system.check should tell the frontend accounts are locked")
	}
}

func TestAccountsUnlockedOutsideDemo(t *testing.T) {
	inDemo(t, "")
	for command := range accountChangingCommands {
		if refusedInDemo(command, nil) {
			t.Fatalf("%s refused outside a demo", command)
		}
	}
	check, _ := (&App{ctx: context.Background()}).systemCheck()
	if locked, _ := check.(map[string]any)["accounts_locked"].(bool); locked {
		t.Fatal("accounts locked outside a demo")
	}
}

func TestDemoSignInPageShowsPassword(t *testing.T) {
	inDemo(t, `demo "password" <1>`)
	s, err := webFrontSignIn()
	if err != nil {
		t.Fatal(err)
	}
	if !s.passwordMatches(webDemoPassword) {
		t.Fatal("the demo password doesn't sign in")
	}
	gate := &signInGate{signIn: s, signedOut: &signedOutSessions{ids: map[string]bool{}}, demoPassword: webDemoPassword}
	w := httptest.NewRecorder()
	gate.ServeHTTP(w, httptest.NewRequest(http.MethodGet, signInPath, nil))
	body := w.Body.String()
	if !strings.Contains(body, "<code>demo &#34;password&#34; &lt;1&gt;</code>") || !strings.Contains(body, `value="demo &#34;password&#34; &lt;1&gt;"`) {
		t.Fatalf("sign-in page doesn't show the escaped demo password:\n%s", body)
	}

	inDemo(t, "")
	gate.demoPassword = ""
	w = httptest.NewRecorder()
	gate.ServeHTTP(w, httptest.NewRequest(http.MethodGet, signInPath, nil))
	if strings.Contains(w.Body.String(), "demo") || strings.Contains(w.Body.String(), "value=") {
		t.Fatal("sign-in page mentions a demo outside one")
	}
}
