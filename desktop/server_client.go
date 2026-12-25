package meron

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"
)

// serverClient talks to the meron-server of a server profile with its device
// token, as the Android app's ServerClient does: commands at /api/call, events
// at /api/events, files at /media/ and /composer/upload. The token goes only
// to that server: no redirect is followed.

// errSignedOut is the server refusing the token: the user signed the device
// out there, or it expired.
var errSignedOut = errors.New("signed out of the server")

// maxServerAnswer bounds a command's answer read into memory: a long thread
// list is a few MB.
const maxServerAnswer = 64 << 20

type serverInfo struct {
	Server       string   `json:"server"`
	API          int      `json:"api"`
	Name         string   `json:"name,omitempty"`
	SignIn       string   `json:"sign_in"`
	MailboxHosts string   `json:"mailbox_hosts"`
	Commands     []string `json:"commands"`
	Push         any      `json:"push,omitempty"`
}

type serverClient struct {
	base  string
	token string
	http  *http.Client
	// stream is http without its timeout, for the event stream.
	stream *http.Client
	// lastEvent is the id of the last event that had one (events).
	lastEvent string
}

func newServerClient(base, token string) *serverClient {
	noRedirects := func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	return &serverClient{
		base:   base,
		token:  token,
		http:   &http.Client{Timeout: 2 * time.Minute, CheckRedirect: noRedirects},
		stream: &http.Client{CheckRedirect: noRedirects},
	}
}

// callTimeout is how long a command waits for the server, as the server's
// own callTimeout (server/http.go): a send gets as long as delivery may take,
// since giving up early would report as failed, and invite a resend of, a
// message the server goes on to deliver. A minute more, for the way there.
func callTimeout(method string) time.Duration {
	if method == "mail.send" || method == "mail.react" || method == "invite.respond" {
		return 31 * time.Minute
	}
	if method == "chat.download" || method == "chat.forward" {
		return 11 * time.Minute
	}
	return 2*time.Minute + 30*time.Second
}

// endpoint is path on the server, under the base's own path.
func (c *serverClient) endpoint(path string, query url.Values) string {
	u := c.base + path
	if len(query) > 0 {
		u += "?" + query.Encode()
	}
	return u
}

func (c *serverClient) request(ctx context.Context, method, path string, query url.Values, body io.Reader) (*http.Request, error) {
	req, err := http.NewRequestWithContext(ctx, method, c.endpoint(path, query), body)
	if err != nil {
		return nil, err
	}
	if c.token != "" {
		req.Header.Set("Authorization", "Bearer "+c.token)
	}
	return req, nil
}

// serverError reads what the server said of a refused request.
func serverError(resp *http.Response) error {
	if resp.StatusCode == http.StatusUnauthorized {
		return errSignedOut
	}
	var body struct {
		Error string `json:"error"`
	}
	raw, _ := io.ReadAll(io.LimitReader(resp.Body, 64<<10))
	if json.Unmarshal(raw, &body) == nil && body.Error != "" {
		return errors.New(body.Error)
	}
	if text := strings.TrimSpace(string(raw)); text != "" && len(text) < 300 && !strings.Contains(text, "<") {
		return errors.New(text)
	}
	return fmt.Errorf("the server answered %s", resp.Status)
}

// info is the server's /api/info, which needs no sign-in.
func (c *serverClient) info(ctx context.Context) (serverInfo, error) {
	var info serverInfo
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, c.endpoint("/api/info", nil), nil)
	if err != nil {
		return info, err
	}
	resp, err := c.http.Do(req)
	if err != nil {
		return info, err
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		return info, serverError(resp)
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&info); err != nil {
		return info, fmt.Errorf("not a Meron server: %w", err)
	}
	if info.Server != "meron" {
		return info, errors.New("not a Meron server")
	}
	return info, nil
}

// signInToServer signs in at base as name, for this device, and returns the
// device's token and the name the server signed it in as.
func signInToServer(ctx context.Context, base, name, password, device string) (token, signedInAs string, err error) {
	c := newServerClient(base, "")
	body, _ := json.Marshal(map[string]string{"name": name, "password": password, "device": device})
	req, err := c.request(ctx, http.MethodPost, "/api/sign-in", nil, bytes.NewReader(body))
	if err != nil {
		return "", "", err
	}
	req.Header.Set("Content-Type", "application/json")
	resp, err := c.http.Do(req)
	if err != nil {
		return "", "", err
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		if resp.StatusCode == http.StatusUnauthorized {
			return "", "", errors.New("wrong name or password")
		}
		return "", "", serverError(resp)
	}
	var answer struct {
		Token string `json:"token"`
		Name  string `json:"name"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&answer); err != nil || answer.Token == "" {
		return "", "", errors.New("the server gave no token")
	}
	return answer.Token, answer.Name, nil
}

// call runs a command on the server, as the page's invoke does.
func (c *serverClient) call(ctx context.Context, method string, params map[string]any) (any, error) {
	if params == nil {
		params = map[string]any{}
	}
	body, err := json.Marshal(map[string]any{"method": method, "params": params})
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, callTimeout(method))
	defer cancel()
	req, err := c.request(ctx, http.MethodPost, "/api/call", nil, bytes.NewReader(body))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Content-Type", "application/json")
	resp, err := c.stream.Do(req)
	if err != nil {
		return nil, err
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		return nil, serverError(resp)
	}
	var answer struct {
		Result any    `json:"result"`
		Error  string `json:"error"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, maxServerAnswer)).Decode(&answer); err != nil {
		return nil, fmt.Errorf("%s: unreadable answer: %w", method, err)
	}
	if answer.Error != "" {
		return nil, errors.New(answer.Error)
	}
	return answer.Result, nil
}

// events streams the server's events to onEvent until ctx ends or the stream
// does, and says why it ended. One stream at a time: the next takes up where
// the last ended. reminds says that reminders are shown here.
func (c *serverClient) events(ctx context.Context, reminds bool, onEvent func(name string, detail any)) error {
	var query url.Values
	if reminds {
		query = url.Values{"reminders": {"1"}}
	} else {
		// Shown again, they start from then.
		c.lastEvent = ""
	}
	req, err := c.request(ctx, http.MethodGet, "/api/events", query, nil)
	if err != nil {
		return err
	}
	req.Header.Set("Accept", "text/event-stream")
	if c.lastEvent != "" {
		// The reminders sent since, on a stream this computer slept through.
		req.Header.Set("Last-Event-ID", c.lastEvent)
	}
	resp, err := c.stream.Do(req)
	if err != nil {
		return err
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		return serverError(resp)
	}
	scanner := bufio.NewScanner(resp.Body)
	scanner.Buffer(make([]byte, 64<<10), 16<<20)
	for scanner.Scan() {
		if id, ok := strings.CutPrefix(scanner.Text(), "id: "); ok {
			if reminds {
				c.lastEvent = id
			}
			continue
		}
		data, ok := strings.CutPrefix(scanner.Text(), "data: ")
		if !ok {
			continue
		}
		var line struct {
			Event  string `json:"event"`
			Detail any    `json:"detail"`
		}
		if json.Unmarshal([]byte(data), &line) != nil || line.Event == "" {
			continue
		}
		onEvent(line.Event, line.Detail)
	}
	if err := scanner.Err(); err != nil {
		return err
	}
	return io.EOF
}

// upload stages a file on the server, as the page's /composer/upload does,
// and returns the server's answer: the file's key there, name, type, size and
// digest.
// size is the body's length: the server sets aside as much of the user's
// room for files as an upload says it needs, or the most a file may be.
func (c *serverClient) upload(ctx context.Context, name, contentType string, body io.Reader, size int64) (map[string]any, error) {
	req, err := c.request(ctx, http.MethodPost, composerUploadPath, url.Values{"name": {name}}, body)
	if err != nil {
		return nil, err
	}
	req.ContentLength = size
	if size == 0 {
		req.Body = http.NoBody
	}
	req.Header.Set(composerUploadHeader, "1")
	req.Header.Set("Content-Type", contentType)
	// Uploads take as long as the file does.
	resp, err := c.stream.Do(req)
	if err != nil {
		return nil, err
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		return nil, serverError(resp)
	}
	var staged map[string]any
	if err := json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&staged); err != nil {
		return nil, err
	}
	if key, _ := staged["key"].(string); key == "" {
		return nil, errors.New("the server kept no file")
	}
	return staged, nil
}

// escapeMediaKey is key as a URL path, each of its segments escaped.
func escapeMediaKey(key string) string {
	parts := strings.Split(key, "/")
	for i, part := range parts {
		parts[i] = url.PathEscape(part)
	}
	return strings.Join(parts, "/")
}

// media opens the server's /media/<key>.
func (c *serverClient) media(ctx context.Context, key string) (*http.Response, error) {
	req, err := c.request(ctx, http.MethodGet, "/media/"+escapeMediaKey(key), nil, nil)
	if err != nil {
		return nil, err
	}
	resp, err := c.stream.Do(req)
	if err != nil {
		return nil, err
	}
	if resp.StatusCode != http.StatusOK {
		defer func() { _ = resp.Body.Close() }()
		return nil, serverError(resp)
	}
	return resp, nil
}
