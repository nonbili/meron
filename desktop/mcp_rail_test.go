package meron

import (
	"context"
	"encoding/base64"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const testRailSVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="12" fill="#2563eb"/></svg>`

func railPrefsPlan() sidecarResponsePlan {
	return sidecarResponsePlan{Result: map[string]any{"prefs": map[string]any{
		"kanban_boards": []any{
			map[string]any{"id": "b1", "name": "kanban1", "columns": []any{}},
			map[string]any{"id": "b2", "name": "Other", "columns": []any{}, "avatarUrl": "/media/avatars/b2/old.png"},
		},
		"custom_views": []any{
			map[string]any{"id": "v1", "name": "Boss", "folders": []any{}, "query": "from:boss"},
		},
	}}}
}

func storedRailImage(t *testing.T, url string) []byte {
	t.Helper()
	rel, ok := strings.CutPrefix(url, "/media/")
	if !ok {
		t.Fatalf("not a media url: %q", url)
	}
	raw, err := os.ReadFile(filepath.Join(userMediaDir(), rel))
	if err != nil {
		t.Fatal(err)
	}
	return raw
}

func TestMCPSidesRailListsBoardsAndViews(t *testing.T) {
	setupMediaTestEnv(t)
	app, _ := newMailHandlerTestApp(t, railPrefsPlan())
	s := testMCPService(t, app, false)
	s.config.Clients[0].ManageSettings = true
	result := callMCP(t, connectTestMCP(t, s), "list_side_rail_items", map[string]any{})
	if result.IsError {
		t.Fatal(result)
	}
	out := result.StructuredContent.(map[string]any)
	if _, ok := out["accounts"]; ok {
		t.Fatal("settings grant lists accounts")
	}
	boards := out["boards"].([]any)
	if len(boards) != 2 || boards[0].(map[string]any)["name"] != "kanban1" || boards[1].(map[string]any)["has_image"] != true {
		t.Fatal(boards)
	}
	views := out["views"].([]any)
	if len(views) != 1 || views[0].(map[string]any)["saved_search"] != true {
		t.Fatal(views)
	}
}

func TestMCPSetsABoardImageFromSVGAndKeepsTheRest(t *testing.T) {
	setupMediaTestEnv(t)
	app, writer := newMailHandlerTestApp(t, railPrefsPlan(), railPrefsPlan(), sidecarResponsePlan{Result: map[string]any{"ok": true}})
	s := testMCPService(t, app, false)
	s.config.Clients[0].ManageSettings = true
	result := callMCP(t, connectTestMCP(t, s), "set_side_rail_image", map[string]any{"kind": "board", "id": "b1", "svg": testRailSVG})
	if result.IsError {
		t.Fatal(result)
	}
	write := writer.calls[len(writer.calls)-1]
	if write.Method != "app.prefsSet" || write.Params["key"] != "kanban_boards" {
		t.Fatal(writer.calls)
	}
	boards := write.Params["value"].([]any)
	if len(boards) != 2 || boards[1].(map[string]any)["avatarUrl"] != "/media/avatars/b2/old.png" {
		t.Fatal("other boards changed", boards)
	}
	url, _ := boards[0].(map[string]any)["avatarUrl"].(string)
	if !strings.HasPrefix(url, "/media/avatars/b1/") || !strings.HasSuffix(url, ".svg") {
		t.Fatal(url)
	}
	if string(storedRailImage(t, url)) != testRailSVG {
		t.Fatal("svg not stored as given")
	}
	if mediaContentType(strings.TrimPrefix(url, "/media/")) != "image/svg+xml" {
		t.Fatal("svg not served as an image")
	}
}

func TestMCPRemovesAViewImage(t *testing.T) {
	setupMediaTestEnv(t)
	plan := railPrefsPlan()
	plan.Result.(map[string]any)["prefs"].(map[string]any)["custom_views"].([]any)[0].(map[string]any)["avatarUrl"] = "/media/avatars/v1/a.png"
	app, writer := newMailHandlerTestApp(t, plan, plan, sidecarResponsePlan{Result: map[string]any{"ok": true}})
	s := testMCPService(t, app, false)
	s.config.Clients[0].ManageSettings = true
	if result := callMCP(t, connectTestMCP(t, s), "set_side_rail_image", map[string]any{"kind": "view", "id": "v1", "remove": true}); result.IsError {
		t.Fatal(result)
	}
	write := writer.calls[len(writer.calls)-1]
	view := write.Params["value"].([]any)[0].(map[string]any)
	if write.Params["key"] != "custom_views" || view["avatarUrl"] != nil || view["query"] != "from:boss" {
		t.Fatal(write.Params)
	}
}

func TestMCPSetsAnAccountImageFromData(t *testing.T) {
	setupMediaTestEnv(t)
	png := append([]byte("\x89PNG\r\n\x1a\n"), make([]byte, 32)...)
	app, writer := newMailHandlerTestApp(t,
		sidecarResponsePlan{Result: map[string]any{"accounts": []any{map[string]any{"id": "a"}}}},
		sidecarResponsePlan{Result: map[string]any{"ok": true}},
	)
	s := testMCPService(t, app, false)
	s.config.Clients[0].ManageAccounts = true
	args := map[string]any{"kind": "account", "id": "a", "data": "data:image/png;base64," + base64.StdEncoding.EncodeToString(png)}
	if result := callMCP(t, connectTestMCP(t, s), "set_side_rail_image", args); result.IsError {
		t.Fatal(result)
	}
	call := writer.calls[len(writer.calls)-1]
	url, _ := call.Params["avatar_url"].(string)
	if call.Method != "account.setAvatar" || call.Params["account"] != "a" || !strings.HasSuffix(url, ".png") {
		t.Fatal(call)
	}
	if string(storedRailImage(t, url)) != string(png) {
		t.Fatal("png not stored as given")
	}
}

func TestMCPSideRailImageChecksGrantAndInput(t *testing.T) {
	setupMediaTestEnv(t)
	app, writer := newMailHandlerTestApp(t)
	s := testMCPService(t, app, false)
	s.config.Clients[0].ManageSettings = true
	session := connectTestMCP(t, s)
	for _, args := range []map[string]any{
		{"kind": "account", "id": "a", "svg": testRailSVG},
		{"kind": "board", "id": "b1"},
		{"kind": "board", "id": "b1", "svg": testRailSVG, "remove": true},
		{"kind": "folder", "id": "b1", "svg": testRailSVG},
		{"kind": "board", "id": "b1", "url": "http://example.com/a.png"},
	} {
		if !callMCP(t, session, "set_side_rail_image", args).IsError {
			t.Fatal(args)
		}
	}
	if len(writer.calls) != 0 {
		t.Fatal(writer.calls)
	}
	for _, bad := range []string{
		`<svg viewBox="0 0 1 1"></svg>`,
		`<html xmlns="http://www.w3.org/2000/svg"></html>`,
		`<svg xmlns="http://www.w3.org/2000/svg"><rect></svg>`,
		`plain text`,
	} {
		if _, err := writeRailImage("b1", []byte(bad)); err == nil {
			t.Fatal(bad)
		}
	}
	none := testMCPService(t, app, false)
	tools, err := connectTestMCP(t, none).ListTools(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	for _, tool := range tools.Tools {
		if strings.Contains(tool.Name, "side_rail") {
			t.Fatal("side rail tools offered without a configuration grant")
		}
	}
}

func TestMCPSideRailDownloadsOnlyFromPublicAddresses(t *testing.T) {
	for addr, public := range map[string]bool{
		"93.184.215.14": true, "2606:2800:21f:cb07:6820:80da:af6b:8b2c": true,
		"127.0.0.1": false, "::1": false, "10.0.0.1": false, "192.168.1.1": false,
		"169.254.169.254": false, "100.64.0.1": false, "0.0.0.0": false, "::ffff:127.0.0.1": false,
		"fd00::1": false, "fe80::1": false,
	} {
		if mcpRailPublicAddr(netip.MustParseAddr(addr)) != public {
			t.Fatal(addr)
		}
	}
	server := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write([]byte(testRailSVG))
	}))
	defer server.Close()
	if _, err := fetchRailImage(server.URL); err == nil || !strings.Contains(err.Error(), "public address") {
		t.Fatal("fetched from loopback", err)
	}
	redirect := &http.Request{URL: mustParseURL(t, "http://example.com/a.svg")}
	if mcpRailFetchClient.CheckRedirect(redirect, nil) == nil {
		t.Fatal("followed a redirect to http")
	}
}

func TestMCPSideRailListFailsWithoutTheEngine(t *testing.T) {
	s := testMCPService(t, &App{}, false)
	s.config.Clients[0].ManageSettings = true
	if !callMCP(t, connectTestMCP(t, s), "list_side_rail_items", map[string]any{}).IsError {
		t.Fatal("listed no boards or views while the engine is down")
	}
}

func mustParseURL(t *testing.T, raw string) *url.URL {
	t.Helper()
	parsed, err := url.Parse(raw)
	if err != nil {
		t.Fatal(err)
	}
	return parsed
}
