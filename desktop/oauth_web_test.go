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
	startWebOAuthAttempt(context.Background(), at, "https://accounts.example/auth?state="+state)
	return at, ended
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
	emit := webOAuth.emit
	webOAuth.emit = func(string, any) {}
	t.Cleanup(func() { webOAuth.emit = emit })

	_, first := webAttempt(t, "one")
	_, second := webAttempt(t, "two")
	if len(*first) != 1 || !errors.Is((*first)[0], errWebOAuthReplaced) {
		t.Fatalf("first sign-in ended with %v", *first)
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
