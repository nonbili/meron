package meron

import (
	"fmt"
	"net/http"
	"strings"
	"testing"
)

// paramsOf is what the server was last sent with method.
func (f *fakeMeronServer) paramsOf(method string) map[string]any {
	f.mu.Lock()
	defer f.mu.Unlock()
	for i := len(f.calls) - 1; i >= 0; i-- {
		if f.calls[i] == method {
			return f.params[i]
		}
	}
	return nil
}

// A Gmail mailbox added on a server profile: the server begins the sign-in
// with this app's loopback address, the browser comes back there, and the
// server finishes it. The page hears the mailbox added, never a token.
func TestAGmailMailboxSignsInThroughTheServer(t *testing.T) {
	f := newFakeMeronServer(t)
	app, _ := openTestServerSession(t, f)

	check, err := app.Invoke("system.check", nil)
	if err != nil {
		t.Fatal(err)
	}
	if m := check.(map[string]any); m["mailboxes_addable"] != true || m["sharing"] != true || m["gmail_oauth_configured"] != true || m["outlook_oauth_configured"] != false || m["accounts_locked"] != true || m["mailbox_hosts"] != "any" {
		t.Fatalf("check: %v", m)
	}
	if _, err := app.Invoke("oauth.outlookBegin", nil); err == nil {
		t.Fatal("began a sign-in the server doesn't offer")
	}

	begun, err := app.Invoke("oauth.gmailBegin", map[string]any{"reconnect_id": "acc-1"})
	if err != nil {
		t.Fatal(err)
	}
	if m := begun.(map[string]any); m["state"] != "st-1" || m["needs_external_browser"] != true || !strings.HasPrefix(m["url"].(string), "https://accounts.google.com/") {
		t.Fatalf("begun: %v", m)
	}
	sent := f.paramsOf("oauth.gmailBegin")
	redirect, _ := sent["redirect_uri"].(string)
	if !strings.HasPrefix(redirect, "http://127.0.0.1:") || sent["id"] != "acc-1" {
		t.Fatalf("begin sent: %v", sent)
	}
	poll := func(state string) map[string]any {
		t.Helper()
		answer, err := app.Invoke("oauth.gmailPollProfile", map[string]any{"state": state})
		if err != nil {
			t.Fatal(err)
		}
		return answer.(map[string]any)
	}
	if m := poll("st-1"); m["exchanged"] != false || m["error"] != nil {
		t.Fatalf("before the browser: %v", m)
	}
	if m := poll("st-0"); m["error"] == nil {
		t.Fatalf("an older sign-in's poll: %v", m)
	}

	// Another sign-in's address is turned away; this one's finishes it.
	resp, err := http.Get(redirect + "/?state=other&code=good")
	if err != nil {
		t.Fatal(err)
	}
	_ = resp.Body.Close()
	if resp.StatusCode != http.StatusBadRequest {
		t.Fatalf("another's: %d", resp.StatusCode)
	}
	resp, err = http.Get(redirect + "/?state=st-1&code=good")
	if err != nil {
		t.Fatal(err)
	}
	_ = resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("finished: %d", resp.StatusCode)
	}
	if got := f.paramsOf("oauth.completeRedirect")["url"]; got != redirect+"/?state=st-1&code=good" {
		t.Fatalf("the server was sent %v", got)
	}
	m := poll("st-1")
	added, _ := m["added"].(map[string]any)
	account, _ := added["account"].(map[string]any)
	if m["exchanged"] != true || account["id"] != "acc-9" || m["profile"] != nil {
		t.Fatalf("added: %v", m)
	}
	if m := poll("st-1"); m["exchanged"] != false {
		t.Fatalf("told twice: %v", m)
	}
}

// A sign-in the server turns down is told to the page.
func TestAServerSignInThatFailsIsTold(t *testing.T) {
	f := newFakeMeronServer(t)
	app, _ := openTestServerSession(t, f)
	if _, err := app.Invoke("oauth.gmailBegin", nil); err != nil {
		t.Fatal(err)
	}
	redirect, _ := f.paramsOf("oauth.gmailBegin")["redirect_uri"].(string)
	if _, ok := f.paramsOf("oauth.gmailBegin")["id"]; ok {
		t.Fatal("a new mailbox named one to reconnect")
	}
	resp, err := http.Get(redirect + "/?state=st-1&code=bad")
	if err != nil {
		t.Fatal(err)
	}
	_ = resp.Body.Close()
	if resp.StatusCode == http.StatusOK {
		t.Fatal("told the browser it worked")
	}
	answer, err := app.Invoke("oauth.gmailPollProfile", map[string]any{"state": "st-1"})
	if err != nil {
		t.Fatal(err)
	}
	if m := answer.(map[string]any); m["exchanged"] != false || !strings.Contains(fmt.Sprint(m["error"]), "declined") {
		t.Fatalf("poll: %v", m)
	}
}

// Only the provider's own sign-in page is opened: a server can't have this
// app open another site, or another handler than the browser. The server
// hears the sign-in end.
func TestOnlyTheProvidersSignInPageIsOpened(t *testing.T) {
	for _, page := range []string{
		"https://accounts.google.com/o/oauth2/v2/auth",
	} {
		if !isProviderSignInPage("gmail", page+"?client_id=x") {
			t.Errorf("refused %s", page)
		}
	}
	for _, page := range []string{
		"http://accounts.google.com/o/oauth2/v2/auth", "https://accounts.google.com.example.com/o/oauth2/v2/auth",
		"https://evil@accounts.google.com/o/oauth2/v2/auth", "https://accounts.google.com:8443/o/oauth2/v2/auth",
		"https://accounts.google.com/other", "file:///etc/passwd", "mailto:ada@example.com",
		"https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
	} {
		if isProviderSignInPage("gmail", page) {
			t.Errorf("opened %s", page)
		}
	}
	if !isProviderSignInPage("outlook", "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?x=1") {
		t.Error("refused Microsoft's")
	}

	f := newFakeMeronServer(t)
	app, _ := openTestServerSession(t, f)
	f.mu.Lock()
	f.signInPage = "https://phish.example.com/auth"
	f.mu.Unlock()
	if _, err := app.Invoke("oauth.gmailBegin", nil); err == nil {
		t.Fatal("began on another site")
	}
	waitFor(t, "the server told", func() bool { return f.paramsOf("oauth.cancelRedirect")["state"] == "st-1" })
}

// The account dialog closing ends the sign-in: the browser coming back
// adds nothing, and the server hears of it.
func TestACancelledServerSignInAddsNothing(t *testing.T) {
	f := newFakeMeronServer(t)
	app, _ := openTestServerSession(t, f)
	if _, err := app.Invoke("oauth.gmailBegin", nil); err != nil {
		t.Fatal(err)
	}
	redirect, _ := f.paramsOf("oauth.gmailBegin")["redirect_uri"].(string)
	if _, err := app.Invoke("oauth.cancelRedirect", map[string]any{"state": "st-1"}); err != nil {
		t.Fatal(err)
	}
	if f.paramsOf("oauth.cancelRedirect")["state"] != "st-1" {
		t.Fatal("the server wasn't told")
	}
	if resp, err := http.Get(redirect + "/?state=st-1&code=good"); err == nil {
		_ = resp.Body.Close()
		if resp.StatusCode == http.StatusOK {
			t.Fatal("finished after it was cancelled")
		}
	}
	if f.paramsOf("oauth.completeRedirect") != nil {
		t.Fatal("the server was asked to finish it")
	}
}
