package meron

import (
	"bytes"
	"encoding/base64"
	"encoding/xml"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/netip"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"github.com/google/uuid"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

// The side rail's tiles that carry an image: accounts, Kanban boards and smart
// folders (custom views). Boards and views keep theirs in the app preferences
// as an `avatarUrl` under /media/avatars/, as the desktop's own picker writes.

const (
	mcpRailBoardsKey   = "kanban_boards"
	mcpRailViewsKey    = "custom_views"
	mcpRailImageLimit  = 5 * 1024 * 1024
	mcpRailSVGLimit    = 1024 * 1024
	mcpRailSVGXMLSpace = "http://www.w3.org/2000/svg"
)

type mcpRailItem struct {
	ID          string `json:"id"`
	Name        string `json:"name"`
	Email       string `json:"email,omitempty"`
	SavedSearch bool   `json:"saved_search,omitempty"`
	HasImage    bool   `json:"has_image"`
}

type mcpSetRailImageArgs struct {
	Kind   string `json:"kind" jsonschema:"account, board or view (a smart folder)"`
	ID     string `json:"id" jsonschema:"The item's id from list_side_rail_items"`
	SVG    string `json:"svg,omitempty" jsonschema:"SVG markup with xmlns=\"http://www.w3.org/2000/svg\" and a square viewBox; shown as an image, so scripts and external resources do not load"`
	Data   string `json:"data,omitempty" jsonschema:"Base64 PNG, JPEG, GIF or WebP bytes, ideally square"`
	URL    string `json:"url,omitempty" jsonschema:"HTTPS URL of a PNG, JPEG, GIF, WebP or SVG image, which Meron downloads and keeps"`
	Remove bool   `json:"remove,omitempty" jsonschema:"Remove the image instead; the tile shows its default icon or initials"`
}

func (s *mcpService) registerRailTools(server *mcp.Server, c mcpClient) {
	if !c.ManageAccounts && !c.ManageSettings {
		return
	}
	mcpRegister(s, server, c, "list_side_rail_items", "List the side rail's items whose image can be changed with set_side_rail_image: Kanban boards and smart folders (views) with Manage settings, accounts with Manage accounts. Does not expose mail.", mcpReadConfiguration, func(struct{}) string { return "" }, func(_ struct{}, grant mcpClient) (any, error) {
		out := map[string]any{}
		if grant.ManageAccounts {
			accounts, err := s.configurationAccounts()
			if err != nil {
				return nil, err
			}
			items := []mcpRailItem{}
			for _, account := range accounts {
				items = append(items, mcpRailItem{ID: account.ID, Name: account.DisplayName, Email: account.Email, HasImage: account.AvatarURL != ""})
			}
			out["accounts"] = items
		}
		if grant.ManageSettings {
			prefs, err := s.railPrefs()
			if err != nil {
				return nil, err
			}
			for key, field := range map[string]string{mcpRailBoardsKey: "boards", mcpRailViewsKey: "views"} {
				items := []mcpRailItem{}
				for _, item := range prefs[key] {
					id, _ := item["id"].(string)
					name, _ := item["name"].(string)
					query, _ := item["query"].(string)
					avatar, _ := item["avatarUrl"].(string)
					items = append(items, mcpRailItem{ID: id, Name: name, SavedSearch: strings.TrimSpace(query) != "", HasImage: avatar != ""})
				}
				out[field] = items
			}
		}
		return out, nil
	})
	mcpRegister(s, server, c, "set_side_rail_image", "Set or remove the image of an account, Kanban board or smart folder on Meron's side rail. Find ids with list_side_rail_items. Give exactly one of svg, data or url, or remove: true. To make an icon, write an SVG with a square viewBox and pass it as svg. Boards and smart folders need Manage settings; accounts need Manage accounts.", mcpManageRail, func(mcpSetRailImageArgs) string { return "" }, func(args mcpSetRailImageArgs, grant mcpClient) (any, error) {
		args.Kind = strings.TrimSpace(args.Kind)
		args.ID = strings.TrimSpace(args.ID)
		if args.ID == "" {
			return nil, errors.New("id is required")
		}
		switch args.Kind {
		case "account":
			if !grant.ManageAccounts {
				return nil, errors.New("permission is not allowed: changing an account's image needs Manage accounts")
			}
		case "board", "view":
			if !grant.ManageSettings {
				return nil, errors.New("permission is not allowed: changing a board's or smart folder's image needs Manage settings")
			}
		default:
			return nil, errors.New("kind must be account, board or view")
		}
		given := 0
		for _, set := range []bool{strings.TrimSpace(args.SVG) != "", strings.TrimSpace(args.Data) != "", strings.TrimSpace(args.URL) != "", args.Remove} {
			if set {
				given++
			}
		}
		if given != 1 {
			return nil, errors.New("give exactly one of svg, data, url or remove: true")
		}
		if args.URL = strings.TrimSpace(args.URL); args.URL != "" {
			if parsed, err := url.Parse(args.URL); err != nil || parsed.Scheme != "https" || parsed.Host == "" {
				return nil, errors.New("url must be an https URL")
			}
		}
		if s.app.sidecar == nil || !s.app.sidecar.Started() {
			return nil, s.app.engineUnavailable()
		}
		s.railMu.Lock()
		defer s.railMu.Unlock()
		// Find the item before writing a file for it.
		if args.Kind == "account" {
			accounts, err := s.configurationAccounts()
			if err != nil {
				return nil, err
			}
			found := false
			for _, account := range accounts {
				found = found || account.ID == args.ID
			}
			if !found {
				return nil, errors.New("Account does not exist")
			}
		} else if _, _, err := s.railItem(args.Kind, args.ID); err != nil {
			return nil, err
		}
		avatarURL := ""
		if !args.Remove {
			raw, err := mcpRailImageBytes(args)
			if err != nil {
				return nil, err
			}
			if avatarURL, err = writeRailImage(args.ID, raw); err != nil {
				return nil, err
			}
		}
		if args.Kind == "account" {
			if _, err := s.app.sidecar.Call("account.setAvatar", map[string]any{"account": args.ID, "avatar_url": avatarURL}); err != nil {
				return nil, err
			}
			s.notifyConfigurationChanged()
		} else {
			key, list, err := s.railItem(args.Kind, args.ID)
			if err != nil {
				return nil, err
			}
			value := make([]any, 0, len(list))
			for _, item := range list {
				if item["id"] == args.ID {
					if avatarURL == "" {
						delete(item, "avatarUrl")
					} else {
						item["avatarUrl"] = avatarURL
					}
				}
				value = append(value, item)
			}
			if _, err := s.app.coreCommand("app.prefsSet", map[string]any{"key": key, "value": value}); err != nil {
				return nil, err
			}
			s.notifyConfigurationChanged(key)
		}
		return map[string]any{"ok": true, "kind": args.Kind, "id": args.ID, "has_image": avatarURL != ""}, nil
	})
}

// railPrefs reads the boards and views lists. A row that isn't a list of
// objects is an error, so a write never replaces what it couldn't read.
func (s *mcpService) railPrefs() (map[string][]map[string]any, error) {
	// Without the engine, app.prefsGet answers with no prefs, which would read
	// as no boards or views.
	if s.app.sidecar == nil || !s.app.sidecar.Started() {
		return nil, s.app.engineUnavailable()
	}
	res, err := s.app.coreCommand("app.prefsGet", map[string]any{"keys": []string{mcpRailBoardsKey, mcpRailViewsKey}})
	if err != nil {
		return nil, err
	}
	resMap, _ := res.(map[string]any)
	prefs, _ := resMap["prefs"].(map[string]any)
	out := map[string][]map[string]any{}
	for _, key := range []string{mcpRailBoardsKey, mcpRailViewsKey} {
		raw, present := prefs[key]
		if !present || raw == nil {
			continue
		}
		list, ok := raw.([]any)
		if !ok {
			return nil, fmt.Errorf("can't read the stored %s", key)
		}
		for _, entry := range list {
			item, ok := entry.(map[string]any)
			if !ok {
				return nil, fmt.Errorf("can't read the stored %s", key)
			}
			out[key] = append(out[key], item)
		}
	}
	return out, nil
}

// railItem finds a board or view, returning its preference key and the whole list.
func (s *mcpService) railItem(kind, id string) (string, []map[string]any, error) {
	key := mcpRailBoardsKey
	if kind == "view" {
		key = mcpRailViewsKey
	}
	prefs, err := s.railPrefs()
	if err != nil {
		return "", nil, err
	}
	for _, item := range prefs[key] {
		if item["id"] == id {
			return key, prefs[key], nil
		}
	}
	if kind == "view" {
		return "", nil, errors.New("smart folder does not exist")
	}
	return "", nil, errors.New("board does not exist")
}

func mcpRailImageBytes(args mcpSetRailImageArgs) ([]byte, error) {
	switch {
	case strings.TrimSpace(args.SVG) != "":
		return []byte(strings.TrimSpace(args.SVG)), nil
	case strings.TrimSpace(args.Data) != "":
		data := strings.TrimSpace(args.Data)
		// Tolerate a data: URL, which is how image bytes are often handed around.
		if rest, ok := strings.CutPrefix(data, "data:"); ok {
			if _, payload, found := strings.Cut(rest, ","); found {
				data = payload
			}
		}
		raw, err := base64.StdEncoding.DecodeString(data)
		if err != nil {
			return nil, fmt.Errorf("data is not valid base64: %w", err)
		}
		return raw, nil
	default:
		return fetchRailImage(args.URL)
	}
}

// mcpRailFetchClient reaches only public addresses over https: a caller picks
// the URL, and must not make Meron fetch from loopback, the LAN or a cloud
// metadata endpoint, directly, by DNS or through a redirect. The address is
// checked as dialed, so a name can't resolve to a public one and then another.
// No proxy, so the check applies to the host itself.
var mcpRailFetchClient = &http.Client{
	Timeout: 15 * time.Second,
	Transport: &http.Transport{
		Proxy: nil,
		DialContext: (&net.Dialer{
			Timeout: 10 * time.Second,
			Control: func(_, address string, _ syscall.RawConn) error {
				host, _, err := net.SplitHostPort(address)
				if err != nil {
					return err
				}
				ip, err := netip.ParseAddr(host)
				if err != nil || !mcpRailPublicAddr(ip) {
					return errors.New("the image URL must point to a public address")
				}
				return nil
			},
		}).DialContext,
		TLSHandshakeTimeout:   10 * time.Second,
		ResponseHeaderTimeout: 10 * time.Second,
	},
	CheckRedirect: func(req *http.Request, via []*http.Request) error {
		if req.URL.Scheme != "https" {
			return errors.New("the image URL redirected away from https")
		}
		if len(via) >= 5 {
			return errors.New("the image URL redirected too many times")
		}
		return nil
	},
}

func mcpRailPublicAddr(ip netip.Addr) bool {
	ip = ip.Unmap()
	return ip.IsGlobalUnicast() && !ip.IsPrivate() && !ip.IsLoopback() && !ip.IsLinkLocalUnicast() &&
		!mcpRailSharedAddrs.Contains(ip)
}

// Carrier-grade NAT space, not public though IsPrivate leaves it out.
var mcpRailSharedAddrs = netip.MustParsePrefix("100.64.0.0/10")

// fetchRailImage downloads an https URL the tool has already checked.
func fetchRailImage(raw string) ([]byte, error) {
	resp, err := mcpRailFetchClient.Get(raw)
	if err != nil {
		return nil, fmt.Errorf("download image: %w", err)
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("download image: %s", resp.Status)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, mcpRailImageLimit+1))
	if err != nil {
		return nil, fmt.Errorf("download image: %w", err)
	}
	return body, nil
}

// writeRailImage checks the bytes are an image the rail can show and keeps
// them under userMediaDir/avatars/<id>, returning their /media/ URL.
func writeRailImage(id string, raw []byte) (string, error) {
	if len(raw) == 0 {
		return "", errors.New("the image is empty")
	}
	if len(raw) > mcpRailImageLimit {
		return "", errors.New("the image must be 5 MB or smaller")
	}
	ext, ok := map[string]string{
		"image/png":  ".png",
		"image/jpeg": ".jpg",
		"image/gif":  ".gif",
		"image/webp": ".webp",
	}[http.DetectContentType(raw)]
	if !ok {
		if err := checkRailSVG(raw); err != nil {
			return "", err
		}
		ext = ".svg"
	}
	safeID := strings.Map(func(r rune) rune {
		if (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') || r == '-' || r == '_' {
			return r
		}
		return '-'
	}, id)
	root := filepath.Join(userMediaDir(), "avatars", safeID)
	if err := os.MkdirAll(root, 0755); err != nil {
		return "", fmt.Errorf("create avatar dir: %w", err)
	}
	key := uuid.New().String() + ext
	if err := os.WriteFile(filepath.Join(root, key), raw, 0644); err != nil {
		return "", fmt.Errorf("write avatar file: %w", err)
	}
	return "/media/avatars/" + safeID + "/" + key, nil
}

// checkRailSVG accepts well-formed XML whose root is an <svg> in the SVG
// namespace: without it a browser won't draw the file as an image. The file
// is only ever an <img> source, and /media/ is served sandboxed, so what it
// holds can't run.
func checkRailSVG(raw []byte) error {
	if len(raw) > mcpRailSVGLimit {
		return errors.New("an SVG image must be 1 MB or smaller")
	}
	decoder := xml.NewDecoder(bytes.NewReader(raw))
	root := false
	for {
		token, err := decoder.Token()
		if err == io.EOF {
			break
		}
		if err != nil {
			return errors.New("the image must be a PNG, JPEG, GIF, WebP or well-formed SVG")
		}
		if start, ok := token.(xml.StartElement); ok && !root {
			if start.Name.Local != "svg" {
				return errors.New("the image must be a PNG, JPEG, GIF, WebP or SVG")
			}
			if start.Name.Space != mcpRailSVGXMLSpace {
				return errors.New(`the SVG's root needs xmlns="http://www.w3.org/2000/svg"`)
			}
			root = true
		}
	}
	if !root {
		return errors.New("the image must be a PNG, JPEG, GIF, WebP or SVG")
	}
	return nil
}
