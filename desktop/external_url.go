package meron

import (
	"errors"
	"fmt"
	"strings"

	wailsRuntime "meron/internal/desktopruntime"
)

// externalURLSchemes are the links a message may hand to the system.
var externalURLSchemes = []string{"http://", "https://", "mailto:", "tel:"}

// externalURL is rawURL ready for the system's opener, or an error when it is
// not a link a message may open. Wails' own Browser.OpenURL refuses any URL
// holding one of ;|`$\ as if it went through a shell, which it does not, and
// links in mail often hold them. The ones legal in a URL stay as they are
// (escaping them can change what a server sees); the rest, which an opener may
// refuse, are percent-encoded. Errors leave the URL out: they are logged, and
// links carry tokens.
func externalURL(rawURL string) (string, error) {
	allowed := false
	for _, scheme := range externalURLSchemes {
		if len(rawURL) >= len(scheme) && strings.EqualFold(rawURL[:len(scheme)], scheme) {
			// A bare `mailto:` opens a blank draft; the others need a target.
			allowed = len(rawURL) > len(scheme) || scheme == "mailto:"
			break
		}
	}
	if !allowed {
		return "", errors.New("link type not allowed")
	}
	var out strings.Builder
	for i := 0; i < len(rawURL); i++ {
		c := rawURL[i]
		switch {
		case c < 0x20 || c == 0x7f:
			return "", errors.New("control character in link")
		case c > 0x7f || strings.IndexByte(" \"<>\\^`{|}", c) >= 0,
			c == '%' && (i+2 >= len(rawURL) || !isHexDigit(rawURL[i+1]) || !isHexDigit(rawURL[i+2])):
			fmt.Fprintf(&out, "%%%02X", c)
		default:
			out.WriteByte(c)
		}
	}
	return out.String(), nil
}

func isHexDigit(c byte) bool {
	return c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F'
}

// openExternalURL answers "system.openURL": opens a link in the user's
// browser (or mail or phone app).
func (a *App) openExternalURL(payload map[string]any) (any, error) {
	rawURL, _ := payload["url"].(string)
	url, err := externalURL(rawURL)
	if err != nil {
		return nil, err
	}
	if err := wailsRuntime.BrowserOpenURL(a.ctx, url); err != nil {
		return nil, fmt.Errorf("open link: %w", err)
	}
	return map[string]any{"ok": true}, nil
}
