//go:build linux && !bindings && !server

package meron

import (
	"strings"
	"testing"
)

func TestPopupCss(t *testing.T) {
	css := popupCss("#ffffff", "#1b211e")
	if !strings.Contains(css, "background-color: #ffffff;") || !strings.Contains(css, "color: #1b211e;") {
		t.Errorf("popup colors missing from css:\n%s", css)
	}
	// Spliced into CSS, so nothing but opaque hex colors may get through.
	for _, pair := range [][2]string{{"", ""}, {"#ffffff80", "#000000"}, {"#ffffff", "red; }"}} {
		if css := popupCss(pair[0], pair[1]); css != "" {
			t.Errorf("popupCss(%q, %q) = %q, want none", pair[0], pair[1], css)
		}
	}
}
