package meron

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"

	wailsRuntime "meron/internal/desktopruntime"
)

func (a *App) accountAddRSS(payload map[string]any) (any, error) {
	feedURL, _ := payload["feed_url"].(string)
	displayName, _ := payload["display_name"].(string)
	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}
	params := map[string]any{
		"feed_url":     feedURL,
		"display_name": displayName,
	}
	if settings, ok := payload["settings"]; ok {
		params["settings"] = settings
	}
	res, err := a.sidecar.Call("account.addRss", params)
	if err != nil {
		return nil, err
	}
	account := decodeAccount(res)
	a.logf("account.addRSS: saved feed account=%s", account.ID)
	return map[string]any{"account": account}, nil
}

// coreCall runs a command where a feed account is kept: in this computer's
// core (callCore), or on the server of a server profile.
type coreCall func(method string, params map[string]any) (any, error)

// callCore is the coreCall of this computer's core.
func (a *App) callCore(method string, params map[string]any) (any, error) {
	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}
	return a.sidecar.Call(method, params)
}

// exportOpml asks call for an OPML document of one RSS account's feeds, then
// writes it to a user-chosen path via a native save dialog.
func (a *App) exportOpml(ctx context.Context, payload map[string]any, call coreCall) (any, error) {
	account, _ := payload["account"].(string)
	if account == "" {
		return nil, errors.New("account id required")
	}
	res, err := call("rss.exportOpml", map[string]any{"account": account})
	if err != nil {
		return nil, err
	}
	resMap, _ := res.(map[string]any)
	opml, _ := resMap["opml"].(string)
	if opml == "" {
		return nil, errors.New("no feeds to export")
	}

	dest, err := saveFileDialog(ctx, wailsRuntime.SaveDialogOptions{
		Title:                "Export feeds",
		DefaultFilename:      "meron-feeds.opml",
		CanCreateDirectories: true,
		Filters: []wailsRuntime.FileFilter{
			{DisplayName: "OPML files (*.opml)", Pattern: "*.opml"},
		},
	})
	if err != nil {
		return nil, err
	}
	if dest == "" {
		return map[string]any{"saved": false}, nil // user cancelled
	}
	if err := os.WriteFile(dest, []byte(opml), 0o644); err != nil {
		return nil, fmt.Errorf("write OPML: %w", err)
	}
	a.logf("rss.exportOpml: wrote %s", dest)
	return map[string]any{"saved": true, "path": dest}, nil
}

// importOpml reads a user-chosen OPML file via a native open dialog and hands its
// contents to call, which adds the feeds to the given RSS account. Returns the
// number of feeds added.
func (a *App) importOpml(ctx context.Context, payload map[string]any, call coreCall) (any, error) {
	account, _ := payload["account"].(string)
	if account == "" {
		return nil, errors.New("account id required")
	}
	src, err := openFileDialog(ctx, wailsRuntime.OpenDialogOptions{
		Title: "Import feeds",
		Filters: []wailsRuntime.FileFilter{
			{DisplayName: "OPML files (*.opml, *.xml)", Pattern: "*.opml;*.xml"},
		},
	})
	if err != nil {
		return nil, err
	}
	if src == "" {
		return map[string]any{"imported": 0, "cancelled": true}, nil // user cancelled
	}
	data, err := os.ReadFile(src)
	if err != nil {
		return nil, fmt.Errorf("read OPML: %w", err)
	}

	res, err := call("rss.importOpml", map[string]any{"opml": string(data), "account": account})
	if err != nil {
		return nil, err
	}
	resMap, _ := res.(map[string]any)
	imported := 0
	if n, ok := resMap["imported"].(float64); ok {
		imported = int(n)
	}
	a.logf("rss.importOpml: imported %d feeds from %s", imported, src)
	return map[string]any{"imported": imported}, nil
}

// isRSSAccountID reports whether an account id belongs to the RSS engine. RSS ids
// are minted with an "rss-" prefix (see the sidecar's rss module), so routing
// stays stateless — no per-call engine lookup in the bridge.
func isRSSAccountID(id string) bool {
	return strings.HasPrefix(id, "rss-")
}

// parseRSSThreadID splits an RSS thread id ("<account>#rss#<sub>[#item]").
func parseRSSThreadID(threadID string) (string, string, bool) {
	accountID, rest, ok := strings.Cut(threadID, "#rss#")
	if !ok || accountID == "" || rest == "" {
		return "", "", false
	}
	subID, _, _ := strings.Cut(rest, "#")
	if subID == "" {
		return "", "", false
	}
	return accountID, subID, true
}
