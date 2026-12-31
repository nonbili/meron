package meron

import (
	"context"
	"errors"
	"net/http"
	"testing"
)

// webAttempt starts a web sign-in without a listener and records how it ends.
func webAttempt(t *testing.T, state string) (*oauthAttempt, *[]error) {
	t.Helper()
	ended := &[]error{}
	at := &oauthAttempt{
		provider: "gmail", state: state, verifier: "verifier", redirectURI: "http://127.0.0.1:1",
		complete: func(_ *ExchangedProfile, err error) { *ended = append(*ended, err) },
		server:   &http.Server{},
	}
	ctx := context.WithValue(context.Background(), webCallKey{}, &webCall{client: "tab"})
	if err := startWebOAuthAttempt(ctx, at, "https://accounts.example/auth?state="+state); err != nil {
		t.Fatal(err)
	}
	return at, ended
}

func TestWebSignInNeedsATabToShowItsDialog(t *testing.T) {
	emit := webOAuth.emit
	webOAuth.emit = func(string, any) { t.Error("a sign-in no tab will show was announced") }
	t.Cleanup(func() { webOAuth.emit = emit })
	at := &oauthAttempt{state: "nobody", server: &http.Server{}, started: func() { t.Error("a sign-in no tab will show was recorded") }}
	if err := startWebOAuthAttempt(context.Background(), at, "https://accounts.example/auth"); !errors.Is(err, errWebOAuthNoTab) {
		t.Fatalf("err = %v", err)
	}
	if webOAuthAttempt("nobody") != nil {
		t.Fatal("the sign-in was kept")
	}
}

func TestWebSignInFinishesFromPastedAddress(t *testing.T) {
	var events []map[string]any
	emit := webOAuth.emit
	webOAuth.emit = func(_ string, data any) { events = append(events, data.(map[string]any)) }
	t.Cleanup(func() { webOAuth.emit = emit })
	app := &App{}

	_, ended := webAttempt(t, "first")
	if len(events) != 1 || events[0]["url"] != "https://accounts.example/auth?state=first" || events[0]["state"] != "first" {
		t.Fatalf("dialog event = %#v", events)
	}

	for _, pasted := range []string{"", "not an address", "http://127.0.0.1:1/?code=x"} {
		if _, err := app.completeWebOAuth(map[string]any{"url": pasted}); !errors.Is(err, errWebOAuthAddress) {
			t.Fatalf("pasting %q: %v", pasted, err)
		}
	}
	if _, err := app.completeWebOAuth(map[string]any{"url": "http://127.0.0.1:1/?code=x&state=other"}); !errors.Is(err, errWebOAuthUnknown) {
		t.Fatalf("unknown state: %v", err)
	}
	// The provider's page, an address cut short or another host leave the
	// sign-in in progress.
	for _, pasted := range []string{
		"https://accounts.example/auth?state=first&response_type=code",
		"http://127.0.0.1:1/?state=first",
		"http://127.0.0.1:2/?code=x&state=first",
	} {
		if _, err := app.completeWebOAuth(map[string]any{"url": pasted}); !errors.Is(err, errWebOAuthAddress) {
			t.Fatalf("pasting %q: %v", pasted, err)
		}
	}
	if len(*ended) != 0 || webOAuthAttempt("first") == nil {
		t.Fatalf("a wrong address ended the sign-in: %v", *ended)
	}

	_, err := app.completeWebOAuth(map[string]any{"url": " http://127.0.0.1:1/?error=access_denied&state=first "})
	if !errors.Is(err, errOAuthDeclined) || len(*ended) != 1 || !errors.Is((*ended)[0], errOAuthDeclined) {
		t.Fatalf("declined sign-in: %v, ended with %v", err, *ended)
	}
	if _, err := app.completeWebOAuth(map[string]any{"url": "http://127.0.0.1:1/?code=x&state=first"}); !errors.Is(err, errWebOAuthUnknown) {
		t.Fatalf("pasting again: %v", err)
	}
	if len(events) != 2 || events[1]["state"] != "first" || events[1]["url"] != nil {
		t.Fatalf("the dialog was not told the sign-in ended: %#v", events)
	}
}

func TestWebSignInEndsWithItsDialogOrTheNextSignIn(t *testing.T) {
	var ended []any
	emit := webOAuth.emit
	webOAuth.emit = func(name string, data any) {
		if name == webOAuthEndedEvent {
			ended = append(ended, data.(map[string]any)["state"])
		}
	}
	t.Cleanup(func() { webOAuth.emit = emit })

	_, first := webAttempt(t, "one")
	_, second := webAttempt(t, "two")
	if len(*first) != 1 || !errors.Is((*first)[0], errWebOAuthReplaced) {
		t.Fatalf("first sign-in ended with %v", *first)
	}
	// Its dialog, maybe in another tab, is told to close.
	if len(ended) != 1 || ended[0] != "one" {
		t.Fatalf("ended events = %v", ended)
	}

	if _, err := cancelWebOAuth(map[string]any{"state": "two"}); err != nil {
		t.Fatal(err)
	}
	if len(*second) != 1 || !errors.Is((*second)[0], errWebOAuthCanceled) {
		t.Fatalf("second sign-in ended with %v", *second)
	}
	// Canceling again, or one that never was, changes nothing.
	if _, err := cancelWebOAuth(map[string]any{"state": "two"}); err != nil || len(*second) != 1 {
		t.Fatalf("second cancel: %v, %v", err, *second)
	}
}

func TestMailboxPollHearsANewerSignInTookItsPlace(t *testing.T) {
	app := &App{oauthState: "second", oauthProvider: "gmail", oauthProfile: &ExchangedProfile{Email: "second@example.com"}}
	stale := app.oauthPollProfile("gmail", map[string]any{"state": "first"}).(map[string]any)
	if stale["error"] != errWebOAuthReplaced.Error() || stale["profile"] != nil {
		t.Fatalf("stale poll = %#v", stale)
	}
	// The newer sign-in's profile is still there for its own poll.
	if res := app.oauthPollProfile("gmail", map[string]any{"state": "second"}).(map[string]any); res["exchanged"] != true {
		t.Fatalf("current poll = %#v", res)
	}
}

func TestFailedMailboxSignInLeavesTheOneInProgress(t *testing.T) {
	profile := &ExchangedProfile{Email: "first@example.com"}
	app := &App{oauthState: "first", oauthProvider: "gmail", oauthProfile: profile}
	if _, err := app.beginOAuth(context.Background(), "outlook", nil); err == nil {
		t.Fatal("began without the engine")
	}
	if app.oauthState != "first" || app.oauthProvider != "gmail" || app.oauthProfile != profile {
		t.Fatalf("sign-in in progress changed: %q %q %v", app.oauthState, app.oauthProvider, app.oauthProfile)
	}
}
