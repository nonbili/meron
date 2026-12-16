package meron

import (
	"context"
	"testing"
)

func TestExternalURL(t *testing.T) {
	for raw, want := range map[string]string{
		"https://example.com/a?b=c&d=e#f": "https://example.com/a?b=c&d=e#f",
		// Refused by Wails' Browser.OpenURL (#330).
		"https://example.com/a;jsessionid=1?b=1;c=2": "https://example.com/a;jsessionid=1?b=1;c=2",
		"https://example.com/$web/?price=$5":         "https://example.com/$web/?price=$5",
		"https://example.com/?ids=1|2`\\":            "https://example.com/?ids=1%7C2%60%5C",
		"https://example.com/100%/%E3%81%82?q=5%":    "https://example.com/100%25/%E3%81%82?q=5%25",
		"HTTPS://example.com/é":                      "HTTPS://example.com/%C3%A9",
		"mailto:ada@example.com?subject=Hi%20there":  "mailto:ada@example.com?subject=Hi%20there",
		"mailto:":       "mailto:",
		"tel:+15550100": "tel:+15550100",
	} {
		if got, err := externalURL(raw); err != nil || got != want {
			t.Errorf("externalURL(%q) = %q, %v; want %q", raw, got, err, want)
		}
	}
	for _, raw := range []string{
		"", "https://", "tel:", "example.com", "-a Calculator", "/etc/passwd",
		"file:///etc/passwd", "javascript:alert(1)", "data:text/html,x", "smb://example.com/x",
		"https://example.com/\n", "https://example.com/\x00",
	} {
		if got, err := externalURL(raw); err == nil {
			t.Errorf("externalURL(%q) = %q, want an error", raw, got)
		}
	}
}

func TestOpenURLRefusesOtherSchemes(t *testing.T) {
	if _, err := (&App{}).invoke(context.Background(), "system.openURL", map[string]any{"url": "file:///etc/passwd"}); err == nil {
		t.Fatal("system.openURL opened a file")
	}
}
