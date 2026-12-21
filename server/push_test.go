package main

import (
	"bytes"
	"context"
	"crypto/aes"
	"crypto/cipher"
	"crypto/ecdh"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/hkdf"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/big"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

func b64(t *testing.T, value string) []byte {
	t.Helper()
	raw, err := base64.RawURLEncoding.DecodeString(value)
	if err != nil {
		t.Fatal(err)
	}
	return raw
}

// The worked example of RFC 8291 (section 5) comes out byte for byte.
func TestPushEncryptionMatchesRFC8291(t *testing.T) {
	plain := []byte("When I grow up, I want to be a watermelon")
	server, err := ecdh.P256().NewPrivateKey(b64(t, "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw"))
	if err != nil {
		t.Fatal(err)
	}
	device, err := ecdh.P256().NewPublicKey(b64(t, "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4"))
	if err != nil {
		t.Fatal(err)
	}
	shared, err := server.ECDH(device)
	if err != nil {
		t.Fatal(err)
	}
	got, err := sealPush(plain, device.Bytes(), b64(t, "BTBZMqHH6r4Tts7J_aSIgg"), server.PublicKey().Bytes(), shared, b64(t, "DGv6ra1nlYgDCS1FRnbzlw"))
	if err != nil {
		t.Fatal(err)
	}
	want := "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
	if encoded := base64.RawURLEncoding.EncodeToString(got); encoded != want {
		t.Fatalf("got  %s\nwant %s", encoded, want)
	}
}

// testDevice is a device's side of a push subscription.
type testDevice struct {
	key  *ecdh.PrivateKey
	auth []byte
}

func newTestDevice(t *testing.T) *testDevice {
	key, err := ecdh.P256().GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	auth := make([]byte, 16)
	_, _ = rand.Read(auth)
	return &testDevice{key: key, auth: auth}
}

func (d *testDevice) registration(endpoint string) string {
	body, _ := json.Marshal(map[string]any{"method": "push.register", "params": map[string]string{
		"endpoint": endpoint,
		"p256dh":   base64.RawURLEncoding.EncodeToString(d.key.PublicKey().Bytes()),
		"auth":     base64.RawURLEncoding.EncodeToString(d.auth),
	}})
	return string(body)
}

// decrypt opens a push as the device does.
func (d *testDevice) decrypt(body []byte) ([]byte, error) {
	if len(body) < 21 {
		return nil, errors.New("too short")
	}
	salt, rs, idlen := body[:16], binary.BigEndian.Uint32(body[16:20]), int(body[20])
	if rs != 4096 || len(body) < 21+idlen {
		return nil, fmt.Errorf("header: rs %d idlen %d", rs, idlen)
	}
	serverPublic, sealed := body[21:21+idlen], body[21+idlen:]
	server, err := ecdh.P256().NewPublicKey(serverPublic)
	if err != nil {
		return nil, err
	}
	shared, err := d.key.ECDH(server)
	if err != nil {
		return nil, err
	}
	prk, _ := hkdf.Extract(sha256.New, shared, d.auth)
	ikm, _ := hkdf.Expand(sha256.New, prk, "WebPush: info\x00"+string(d.key.PublicKey().Bytes())+string(serverPublic), 32)
	prk, _ = hkdf.Extract(sha256.New, ikm, salt)
	cek, _ := hkdf.Expand(sha256.New, prk, "Content-Encoding: aes128gcm\x00", 16)
	nonce, _ := hkdf.Expand(sha256.New, prk, "Content-Encoding: nonce\x00", 12)
	block, _ := aes.NewCipher(cek)
	aead, _ := cipher.NewGCM(block)
	plain, err := aead.Open(nil, nonce, sealed, nil)
	if err != nil {
		return nil, err
	}
	plain = bytes.TrimRight(plain, "\x00")
	if len(plain) == 0 || plain[len(plain)-1] != 0x02 {
		return nil, errors.New("no last-record delimiter")
	}
	return plain[:len(plain)-1], nil
}

func TestPushEncryptionRoundTrips(t *testing.T) {
	device := newTestDevice(t)
	plain := []byte(strings.Repeat("x", maxPushPlaintext))
	body, err := encryptPush(plain, device.key.PublicKey().Bytes(), device.auth)
	if err != nil {
		t.Fatal(err)
	}
	if len(body) != 4096 {
		t.Fatalf("a full message is %d bytes, want 4096", len(body))
	}
	got, err := device.decrypt(body)
	if err != nil || !bytes.Equal(got, plain) {
		t.Fatalf("decrypt: %v", err)
	}
	if _, err := encryptPush(append(plain, 'x'), device.key.PublicKey().Bytes(), device.auth); err == nil {
		t.Fatal("a message over the limit was sealed")
	}
}

// The VAPID header is a JWT for the push service's origin, signed by the key
// it names, which stays the same as long as the master key does.
func TestVAPIDSignsForThePushService(t *testing.T) {
	keys, err := loadKeys(filepath.Join(t.TempDir(), "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	v, err := newVAPID(keys)
	if err != nil {
		t.Fatal(err)
	}
	again, _ := newVAPID(keys)
	if again.publicKey() != v.publicKey() {
		t.Fatal("the VAPID key changed with the same master key")
	}
	now := time.Unix(1_800_000_000, 0)
	header, err := v.authorization("https://push.example.com/up/abc?x=1", "mailto:admin@example.com", now)
	if err != nil {
		t.Fatal(err)
	}
	jwt, key, ok := strings.Cut(strings.TrimPrefix(header, "vapid t="), ", k=")
	if !ok || key != v.publicKey() {
		t.Fatalf("header: %s", header)
	}
	parts := strings.Split(jwt, ".")
	if len(parts) != 3 {
		t.Fatalf("jwt: %s", jwt)
	}
	var claims struct {
		Aud string `json:"aud"`
		Exp int64  `json:"exp"`
		Sub string `json:"sub"`
	}
	if err := json.Unmarshal(b64(t, parts[1]), &claims); err != nil {
		t.Fatal(err)
	}
	if claims.Aud != "https://push.example.com" || claims.Sub != "mailto:admin@example.com" || claims.Exp != now.Add(12*time.Hour).Unix() {
		t.Fatalf("claims: %+v", claims)
	}
	x, y := elliptic.Unmarshal(elliptic.P256(), b64(t, key)) //nolint:staticcheck // the test's own check of the key
	public := &ecdsa.PublicKey{Curve: elliptic.P256(), X: x, Y: y}
	signature := b64(t, parts[2])
	digest := sha256.Sum256([]byte(parts[0] + "." + parts[1]))
	if !ecdsa.Verify(public, digest[:], new(big.Int).SetBytes(signature[:32]), new(big.Int).SetBytes(signature[32:])) {
		t.Fatal("the signature doesn't verify")
	}
}

// A detail too big for a push keeps the newest messages, previews cut.
func TestPushPayloadFits(t *testing.T) {
	var messages []map[string]any
	for i := range 8 {
		messages = append(messages, map[string]any{
			"uid": i, "from": "Ada Lovelace", "subject": fmt.Sprintf("Notes %d", i),
			"preview": strings.Repeat("Analytical engine ", 60), "threadKey": "t", "date": "2026-12-20",
		})
	}
	detail, _ := json.Marshal(map[string]any{
		"account": "mail", "count": 8, "from": "Ada Lovelace", "subject": "Notes 0",
		"preview": strings.Repeat("Analytical engine ", 60), "messages": messages,
	})
	raw, err := pushPayload("", "mail.newMessages", detail)
	if err != nil {
		t.Fatal(err)
	}
	if len(raw) > maxPushPlaintext {
		t.Fatalf("%d bytes", len(raw))
	}
	var got struct {
		V      int    `json:"v"`
		Event  string `json:"event"`
		Detail struct {
			Count    int    `json:"count"`
			Subject  string `json:"subject"`
			Messages []struct {
				Subject string `json:"subject"`
				Preview string `json:"preview"`
			} `json:"messages"`
		} `json:"detail"`
	}
	if err := json.Unmarshal(raw, &got); err != nil {
		t.Fatal(err)
	}
	if got.V != 1 || got.Event != "mail.newMessages" || got.Detail.Count != 8 || got.Detail.Subject != "Notes 0" {
		t.Fatalf("payload: %+v", got)
	}
	if len(got.Detail.Messages) == 0 || got.Detail.Messages[0].Subject != "Notes 0" || got.Detail.Messages[0].Preview == "" {
		t.Fatalf("messages: %+v", got.Detail.Messages)
	}

	// One message too big even cut keeps its uid.
	huge, _ := json.Marshal(map[string]any{
		"account": "mail", "count": 1, "subject": strings.Repeat("s", 5000), "from": strings.Repeat("f", 5000),
		"messages": []map[string]any{{"uid": 42, "subject": strings.Repeat("s", 5000), "from": strings.Repeat("f", 5000)}},
	})
	raw, err = pushPayload("", "mail.newMessages", huge)
	if err != nil || len(raw) > maxPushPlaintext || !strings.Contains(string(raw), `"uid":42`) {
		t.Fatalf("a huge message: %d bytes, %v: %.200s", len(raw), err, raw)
	}

	small, _ := json.Marshal(map[string]any{"account": "mail", "count": 1, "subject": "Hi"})
	raw, _ = pushPayload("", "mail.newMessages", small)
	if !strings.Contains(string(raw), `"subject":"Hi"`) {
		t.Fatalf("a small detail is cut: %s", raw)
	}
}

type mapCredentials map[string]string

func (m mapCredentials) Secrets(_ context.Context, account string) (json.RawMessage, error) {
	password, ok := m[account]
	if !ok {
		return nil, errNoSecret
	}
	return json.Marshal(map[string]string{"password": password})
}

func TestBackgroundKeepsSecrets(t *testing.T) {
	data := t.TempDir()
	keys, err := loadKeys(filepath.Join(data, "master.key"))
	if err != nil {
		t.Fatal(err)
	}
	b := newBackground(data, keys)
	user, other := strings.Repeat("a", 32), strings.Repeat("b", 32)
	accounts := []MailAccount{{ID: "mail"}, {ID: "mail-1"}}
	password := func(account string) string {
		t.Helper()
		raw, err := b.credentials(user).Secrets(context.Background(), account)
		if err != nil {
			return err.Error()
		}
		var secret struct{ Password string }
		_ = json.Unmarshal(raw, &secret)
		return secret.Password
	}
	if _, err := b.secret(user, "mail"); !errors.Is(err, errNoBackground) {
		t.Fatalf("nothing kept yet: %v", err)
	}
	changed, err := b.refresh(context.Background(), user, accounts, mapCredentials{"mail": "one", "mail-1": "two"})
	if err != nil || !changed {
		t.Fatalf("refresh: %v %v", changed, err)
	}
	if password("mail") != "one" || password("mail-1") != "two" {
		t.Fatalf("kept: %s %s", password("mail"), password("mail-1"))
	}
	raw, _ := os.ReadFile(b.path(user))
	if bytes.Contains(raw, []byte("one")) || bytes.Contains(raw, []byte("password")) {
		t.Fatal("the file gives a secret away")
	}
	// The same again changes nothing; a session without an added mailbox's
	// secret keeps the one kept; a new sign-in password replaces the old.
	if changed, _ := b.refresh(context.Background(), user, accounts, mapCredentials{"mail": "one", "mail-1": "two"}); changed {
		t.Fatal("the same secrets changed something")
	}
	if changed, _ := b.refresh(context.Background(), user, accounts, mapCredentials{"mail": "three"}); !changed {
		t.Fatal("a new password changed nothing")
	}
	if password("mail") != "three" || password("mail-1") != "two" {
		t.Fatalf("kept: %s %s", password("mail"), password("mail-1"))
	}
	// A removed mailbox loses its secret.
	_, _ = b.refresh(context.Background(), user, accounts[:1], mapCredentials{"mail": "three"})
	if password("mail-1") != errNoSecret.Error() {
		t.Fatalf("a removed mailbox's secret stayed: %s", password("mail-1"))
	}
	// Copied into another user's folder, it doesn't open.
	_ = os.MkdirAll(filepath.Dir(b.path(other)), 0o700)
	_ = os.WriteFile(b.path(other), raw, 0o600)
	if _, err := b.secret(other, "mail"); err == nil || errors.Is(err, errNoSecret) {
		t.Fatalf("another user's file opened: %v", err)
	}
	if err := b.remove(user); err != nil || b.has(user) {
		t.Fatalf("remove: %v", err)
	}
	if err := b.removeAll(); err != nil || b.has(other) {
		t.Fatalf("removeAll: %v", err)
	}
}

func TestPushesPersistAndPrune(t *testing.T) {
	data := t.TempDir()
	keys, _ := loadKeys(filepath.Join(data, "master.key"))
	p := newPushes(data, keys)
	user := strings.Repeat("c", 32)
	reg := pushRegistration{Endpoint: "https://push.example.com/1", P256DH: []byte{4}, Auth: []byte{1}}
	if _, err := p.register(user, "dev1", reg); err != nil {
		t.Fatal(err)
	}
	reg.Endpoint = "https://push.example.com/2"
	_, _ = p.register(user, "dev2", reg)
	if left, _ := p.unregister(user, "dev2", "https://push.example.com/other"); !left || len(p.devices(user)) != 2 {
		t.Fatal("an unregister for an old endpoint dropped the new one")
	}

	again := newPushes(data, keys)
	if err := again.load(); err != nil {
		t.Fatal(err)
	}
	if got := again.devices(user); len(got) != 2 || got["dev1"].Endpoint != "https://push.example.com/1" {
		t.Fatalf("loaded: %+v", got)
	}
	if emptied := again.prune(func(device string) bool { return device == "dev1" }, time.Now()); len(emptied) != 0 {
		t.Fatalf("emptied: %v", emptied)
	}
	expiring := again.devices(user)["dev1"]
	expiring.Expires = time.Now().Add(time.Hour)
	_, _ = again.register(user, "dev1", expiring)
	if emptied := again.prune(func(string) bool { return true }, time.Now()); len(emptied) != 0 {
		t.Fatalf("emptied before the device's life ends: %v", emptied)
	}
	if emptied := again.prune(func(string) bool { return true }, time.Now().Add(2*time.Hour)); len(emptied) != 1 || emptied[0] != user {
		t.Fatalf("a device past its life kept: %v", emptied)
	}
	_, _ = again.register(user, "dev1", reg)
	if emptied := again.prune(func(string) bool { return false }, time.Now()); len(emptied) != 1 || emptied[0] != user {
		t.Fatalf("emptied: %v", emptied)
	}
	if _, err := os.Stat(p.path(user)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("the file of a user with no devices stayed: %v", err)
	}
}

// fakeCore is a worker that answers every request. Each mail.sync is logged
// in the user's profile (syncs) and ends with a message arriving, its subject
// the file arrival's, if a test left one there, or else with nothing new.
// It keeps its bootstrap in the profile too.
const fakeCore = `#!/bin/sh
IFS= read -r bootstrap
printf '%s\n' "$bootstrap" > "$HOME/bootstrap.json"
echo '{"event":"ready"}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  echo "{\"id\":$id,\"result\":{\"ok\":true}}"
  case "$line" in
    *'"mail.sync"'*)
      echo sync >> "$HOME/syncs"
      if [ -f "$HOME/arrival" ]; then
        subject=$(cat "$HOME/arrival"); rm "$HOME/arrival"
        echo "{\"event\":\"mail.newMessages\",\"detail\":{\"account\":\"mail\",\"folder\":\"inbox\",\"count\":1,\"from\":\"Ada\",\"subject\":\"$subject\",\"messages\":[{\"uid\":5,\"from\":\"Ada\",\"subject\":\"$subject\"}]}}"
      else
        echo '{"event":"mail.synced","detail":{"account":"mail","folder":"INBOX","synced":0}}'
      fi ;;
  esac
done
`

// syncs counts the fake core's syncs for user.
func syncs(data, user string) int {
	raw, _ := os.ReadFile(filepath.Join(workerHome(profileDir(data, user)), "syncs"))
	return strings.Count(string(raw), "sync")
}

// arrive has the fake core's next sync of user's find a message.
func arrive(t *testing.T, data, user, subject string) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(workerHome(profileDir(data, user)), "arrival"), []byte(subject), 0o600); err != nil {
		t.Fatal(err)
	}
}

// pushService is a push service that decrypts what it is given as the
// device would, and hands it on.
func pushService(t *testing.T, device *testDevice, vapidKey func() string) (*httptest.Server, chan string) {
	got := make(chan string, 16)
	service := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		if r.Header.Get("Content-Encoding") != "aes128gcm" || r.Header.Get("TTL") == "" {
			t.Errorf("headers: %v", r.Header)
		}
		if !strings.HasSuffix(r.Header.Get("Authorization"), ", k="+vapidKey()) {
			t.Errorf("authorization: %s", r.Header.Get("Authorization"))
		}
		plain, err := device.decrypt(body)
		if err != nil {
			t.Errorf("decrypt: %v", err)
		}
		w.WriteHeader(http.StatusCreated)
		got <- string(plain)
	}))
	t.Cleanup(service.Close)
	return service, got
}

// pushGateway is a gateway whose sign-in mailbox is on f, with background
// work on, its devices kept on disk in data.
func pushGateway(t *testing.T, f *idleServer, core, data string) *gateway {
	g := newGateway(t, core, func(cfg *Config) {
		cfg.Data = data
		cfg.IMAP = f.endpoint()
		cfg.MaxWatchers = 10
		cfg.Background = true
		cfg.AllowPrivateHosts = true
		cfg.WorkerIdle = time.Second
	})
	g.srv.login = func(_ context.Context, _, password string) error {
		if password != "secret" {
			return errBadCredentials
		}
		return nil
	}
	g.srv.devices = newSessions(time.Hour, newDeviceStore(data, g.keys), func(email, user string) (*User, error) {
		return g.users.find(g.cfg, email, user)
	})
	g.srv.devices.credentials = g.srv.sessions.credentials
	if err := g.srv.enableBackground(g.keys); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(g.srv.watchers.stop)
	return g
}

func waitPush(t *testing.T, got chan string, want string) {
	t.Helper()
	select {
	case message := <-got:
		if !strings.Contains(message, want) {
			t.Fatalf("push: %s, want %s in it", message, want)
		}
	case <-time.After(10 * time.Second):
		t.Fatalf("no push with %s", want)
	}
}

// A device registers for push; new mail is then pushed to it, sender and
// subject encrypted to its key, with no session or page of the user's
// around, after a restart too; signing the device out ends it all.
func TestNewMailIsPushedToDevices(t *testing.T) {
	f := newIdleServer(t)
	core := filepath.Join(t.TempDir(), "core.sh")
	if err := os.WriteFile(core, []byte(fakeCore), 0o700); err != nil {
		t.Fatal(err)
	}
	data := t.TempDir()
	g := pushGateway(t, f, core, data)
	device := newTestDevice(t)
	service, got := pushService(t, device, func() string { return g.srv.pusher.vapid.publicKey() })

	var info serverInfo
	response, err := http.Get(g.server.URL + "/api/info")
	if err != nil {
		t.Fatal(err)
	}
	_ = json.NewDecoder(response.Body).Decode(&info)
	_ = response.Body.Close()
	if info.Push == nil || info.Push.VAPIDKey != g.srv.pusher.vapid.publicKey() || !strings.Contains(strings.Join(info.Commands, " "), "push.register") {
		t.Fatalf("info: %+v", info)
	}

	status, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret","device":"Ada's phone"}`)
	token := out["token"]
	if status != http.StatusOK {
		t.Fatalf("sign-in: %d %v", status, out)
	}
	if status, out := g.appRequest("POST", "/api/call", token, device.registration("ftp://push.example.com/x"), nil); status != http.StatusUnprocessableEntity {
		t.Fatalf("an endpoint that isn't HTTP: %d %s", status, out["error"])
	}
	if status, out := g.appRequest("POST", "/api/call", token, device.registration(service.URL+"/up/1"), nil); status != http.StatusOK {
		t.Fatalf("push.register: %d %s", status, out["error"])
	}
	user := g.userID("user1@mail.localhost")
	if !g.srv.background.has(user) {
		t.Fatal("no secrets kept for the background")
	}
	waitFor(t, "a watch", func() bool { idles, _, _ := f.count(); return idles >= 1 })
	// Connected, the INBOX is synced once: what the next arrivals are told
	// apart from.
	waitFor(t, "a sync as the watch connects", func() bool { return syncs(data, user) >= 1 })
	arrive(t, data, user, "Lunch?")
	f.push <- "* 5 EXISTS"
	waitPush(t, got, `"subject":"Lunch?"`)
	var bootstrap struct {
		Bootstrap struct {
			Secrets map[string]struct{ Password string } `json:"secrets"`
		} `json:"bootstrap"`
	}
	raw, _ := os.ReadFile(filepath.Join(workerHome(profileDir(data, user)), "bootstrap.json"))
	if err := json.Unmarshal(raw, &bootstrap); err != nil || bootstrap.Bootstrap.Secrets["mail"].Password != "secret" {
		t.Fatalf("the worker's bootstrap: %s", raw)
	}

	// Restarted: nothing of the device's in memory, and still pushed.
	g.srv.watchers.stop()
	g.server.Close()
	_, _, connsBefore := f.count()
	// Mail that came while the gateway was down is pushed as it reconnects.
	arrive(t, data, user, "While you were out")
	g = pushGateway(t, f, core, data)
	if g.srv.devices.active(user) || g.srv.sessions.active(user) {
		t.Fatal("a session in memory after the restart")
	}
	waitFor(t, "a watch after the restart", func() bool { _, _, conns := f.count(); return conns > connsBefore })
	waitPush(t, got, `"subject":"While you were out"`)
	waitFor(t, "an IDLE after the restart", func() bool { idles, _, _ := f.count(); return idles >= 2 })
	arrive(t, data, user, "Tea?")
	f.push <- "* 6 EXISTS"
	waitPush(t, got, `"subject":"Tea?"`)

	// Signed out: no registration, no secrets, no watch.
	if status, _ := g.appRequest("POST", "/api/sign-out", token, "", nil); status != http.StatusOK {
		t.Fatalf("sign-out: %d", status)
	}
	if g.srv.pushes.has(user) || g.srv.background.has(user) {
		t.Fatal("background work outlived the device")
	}
	waitFor(t, "the watch to end", func() bool {
		g.srv.watchers.mu.Lock()
		defer g.srv.watchers.mu.Unlock()
		return g.srv.watchers.byUser[user] == nil
	})
}

// With background work off, nothing is offered, and what was kept goes.
func TestBackgroundOffDestroysWhatWasKept(t *testing.T) {
	f := newIdleServer(t)
	data := t.TempDir()
	g := pushGateway(t, f, "/nonexistent", data)
	device := newTestDevice(t)
	_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret"}`)
	if status, out := g.appRequest("POST", "/api/call", out["token"], device.registration("https://push.example.com/up/1"), nil); status != http.StatusOK {
		t.Fatalf("push.register: %d %s", status, out["error"])
	}
	user := g.userID("user1@mail.localhost")
	g.srv.watchers.stop()

	off := newGateway(t, "/nonexistent", func(cfg *Config) { cfg.Data = data })
	if err := off.srv.enableBackground(off.keys); err != nil {
		t.Fatal(err)
	}
	if off.srv.background.has(user) {
		t.Fatal("secrets kept with background work off")
	}
	if _, err := os.Stat(filepath.Join(profileDir(data, user), "push.json")); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("registrations kept: %v", err)
	}
	if info := off.srv.serverInfo(); info.Push != nil || strings.Contains(strings.Join(info.Commands, " "), "push.") {
		t.Fatalf("info: %+v", info)
	}
}

// At start, a user whose record turned background work off since loses
// their registrations and kept secrets, as does a user with secrets kept
// and no registration left.
func TestStartDropsBackgroundNoLongerWanted(t *testing.T) {
	f := newIdleServer(t)
	data := t.TempDir()
	g := pushGateway(t, f, "/nonexistent", data)
	_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret"}`)
	device := newTestDevice(t)
	if status, out := g.appRequest("POST", "/api/call", out["token"], device.registration("https://push.example.com/up/1"), nil); status != http.StatusOK {
		t.Fatalf("push.register: %d %s", status, out["error"])
	}
	user := g.userID("user1@mail.localhost")
	orphan := g.userID("user2@mail.localhost")
	if _, err := g.srv.background.refresh(context.Background(), orphan, []MailAccount{{ID: "mail"}}, mapCredentials{"mail": "secret"}); err != nil {
		t.Fatal(err)
	}
	g.srv.watchers.stop()

	off := false
	record, _ := g.users.load(user)
	record.Background = &off
	if err := g.users.save(record); err != nil {
		t.Fatal(err)
	}
	g = pushGateway(t, f, "/nonexistent", data)
	if g.srv.pushes.has(user) || g.srv.background.has(user) {
		t.Fatal("background work kept for a user who turned it off")
	}
	if g.srv.background.has(orphan) {
		t.Fatal("secrets kept for a user with no device")
	}
}

// A kept watch that had no room gets it once another goes.
func TestKeptWatchGetsRoomLater(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(1, got.add)
	ws.background = func(string) Credentials { return sessionPassword("secret") }
	ws.accounts = func(string) ([]MailAccount, error) {
		return []MailAccount{{ID: "mail", Email: "user1@mail.localhost", IMAP: f.endpoint()}}, nil
	}
	t.Cleanup(ws.stop)
	ws.keep("u1", true)
	ws.keep("u2", true)
	waitFor(t, "one watch", func() bool { idles, _, _ := f.count(); return idles == 1 })
	ws.keep("u1", false)
	ws.retry()
	waitFor(t, "the other watch", func() bool { idles, _, _ := f.count(); return idles == 2 })
}

// A push service on a private address is refused, even one where a
// configured mail server is, and its failure names the host, not the URL.
func TestPushServiceIsGuardedAndKeptOutOfLogs(t *testing.T) {
	keys, _ := loadKeys(filepath.Join(t.TempDir(), "master.key"))
	v, _ := newVAPID(keys)
	service := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusCreated) }))
	t.Cleanup(service.Close)
	device := newTestDevice(t)
	reg := pushRegistration{Endpoint: service.URL + "/up/secret-token", P256DH: device.key.PublicKey().Bytes(), Auth: device.auth}
	p := newPusher(v, "", &netGuard{})
	err := p.send(context.Background(), reg, []byte("{}"))
	if !errors.Is(err, errPrivateHost) {
		t.Fatalf("a private push service: %v", err)
	}
	if strings.Contains(err.Error(), "secret-token") {
		t.Fatalf("the error gives the URL away: %v", err)
	}
	if err := newPusher(v, "", &netGuard{allowPrivate: true}).send(context.Background(), reg, []byte("{}")); err != nil {
		t.Fatalf("allowed: %v", err)
	}
}

// A registration that waited out its device's sign-out doesn't come back.
func TestRegisterAfterSignOutIsRefused(t *testing.T) {
	f := newIdleServer(t)
	g := pushGateway(t, f, "/nonexistent", t.TempDir())
	_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret"}`)
	session, _ := g.srv.devices.get(out["token"])
	g.srv.devices.remove(out["token"])
	device := newTestDevice(t)
	reg := pushRegistration{Endpoint: "https://push.example.com/up/1", P256DH: device.key.PublicKey().Bytes(), Auth: device.auth}
	if _, err := g.srv.registerPush(context.Background(), session, "dev", reg); !errors.Is(err, errSignedOut) {
		t.Fatalf("register: %v", err)
	}
	if g.srv.pushes.has(session.User) || g.srv.background.has(session.User) {
		t.Fatal("registered after sign-out")
	}
}

// Only the end of an INBOX's sync ends a background sync's wait.
func TestInboxSyncEnded(t *testing.T) {
	for _, c := range []struct {
		event, detail string
		want          bool
	}{
		{"mail.newMessages", `{"account":"a","folder":"inbox","count":1}`, true},
		{"mail.newMessages", `{"account":"a","folder":"Lists","count":1}`, false},
		{"mail.synced", `{"account":"a","folder":"INBOX","synced":3}`, true},
		{"mail.synced", `{"account":"a","folder":"INBOX"}`, false},
		{"mail.synced", `{"account":"a","folder":"inbox","synced":0}`, false},
		{"mail.syncError", `{"account":"a","folder":"INBOX","message":"x"}`, true},
		{"mail.syncProgress", `{"account":"a","folder":"INBOX"}`, false},
	} {
		account, ok := inboxSyncEnded(c.event, json.RawMessage(c.detail))
		if ok != c.want || (ok && account != "a") {
			t.Errorf("%s %s: %q %v", c.event, c.detail, account, ok)
		}
	}
}

// A session without an added mailbox's secret falls back to the kept one.
func TestFallbackCredentials(t *testing.T) {
	creds := fallbackCredentials{first: mapCredentials{"mail": "new"}, then: mapCredentials{"mail": "old", "mail-1": "kept"}}
	for account, want := range map[string]string{"mail": "new", "mail-1": "kept"} {
		raw, err := creds.Secrets(context.Background(), account)
		if err != nil || !strings.Contains(string(raw), want) {
			t.Errorf("%s: %s %v", account, raw, err)
		}
	}
}

// Mailboxes of a kept watch over the limit are uncovered, to be polled.
func TestKeptWatchReportsUncoveredMailboxes(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(10, got.add)
	ws.background = func(string) Credentials { return sessionPassword("secret") }
	var accounts []MailAccount
	for i := range maxAccountWatches + 2 {
		accounts = append(accounts, MailAccount{ID: fmt.Sprintf("m%d", i), Email: "user1@mail.localhost", IMAP: f.endpoint()})
	}
	ws.accounts = func(string) ([]MailAccount, error) { return accounts, nil }
	t.Cleanup(ws.stop)
	ws.keep("u1", true)
	if got := ws.uncovered()["u1"]; len(got) != 2 || got[0] != "m5" || got[1] != "m6" {
		t.Fatalf("uncovered: %v", got)
	}
}

// A restart after the administrator moved the mail server watches the new
// one: the kept password goes nowhere they left.
func TestStartMovesMailboxesToTheConfiguredServer(t *testing.T) {
	old, moved := newIdleServer(t), newIdleServer(t)
	data := t.TempDir()
	g := pushGateway(t, old, "/nonexistent", data)
	_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret"}`)
	device := newTestDevice(t)
	if status, out := g.appRequest("POST", "/api/call", out["token"], device.registration("https://push.example.com/up/1"), nil); status != http.StatusOK {
		t.Fatalf("push.register: %d %s", status, out["error"])
	}
	waitFor(t, "a watch on the old server", func() bool { idles, _, _ := old.count(); return idles >= 1 })
	g.srv.watchers.stop()
	_, _, before := old.count()

	pushGateway(t, moved, "/nonexistent", data)
	waitFor(t, "a watch on the new server", func() bool { idles, _, _ := moved.count(); return idles >= 1 })
	if _, _, after := old.count(); after != before {
		t.Fatalf("the old server was connected to again: %d → %d", before, after)
	}
}

// A new sign-in password drops every other device's registration: they
// may be anyone's who had the old one.
func TestNewPasswordDropsOtherDevices(t *testing.T) {
	f := newIdleServer(t)
	g := pushGateway(t, f, "/nonexistent", t.TempDir())
	for i := range 2 {
		_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret"}`)
		endpoint := fmt.Sprintf("https://push.example.com/up/%d", i)
		if status, out := g.appRequest("POST", "/api/call", out["token"], newTestDevice(t).registration(endpoint), nil); status != http.StatusOK {
			t.Fatalf("push.register: %d %s", status, out["error"])
		}
	}
	user := g.userID("user1@mail.localhost")
	if len(g.srv.pushes.devices(user)) != 2 {
		t.Fatal("two devices not registered")
	}
	// The same password changes nothing.
	same := &Session{User: user, Credentials: g.users.credentials(user, "secret"), ended: make(chan struct{})}
	g.srv.refreshBackground(same)
	if len(g.srv.pushes.devices(user)) != 2 {
		t.Fatal("the same password dropped devices")
	}
	changed := &Session{User: user, Credentials: g.users.credentials(user, "new secret"), ended: make(chan struct{})}
	g.srv.refreshBackground(changed)
	if g.srv.pushes.has(user) || g.srv.background.has(user) {
		t.Fatal("devices of the old password kept")
	}
}

// Even a thread key too long for a push leaves a push: count and uid.
func TestPushPayloadWithAHugeThreadKey(t *testing.T) {
	long := strings.Repeat("k", 5000)
	detail, _ := json.Marshal(map[string]any{
		"account": "mail", "folder": "inbox", "count": 2, "threadKey": long,
		"messages": []map[string]any{{"uid": 7, "threadKey": long}, {"uid": 6, "threadKey": long}},
	})
	raw, err := pushPayload("", "mail.newMessages", detail)
	if err != nil || len(raw) > maxPushPlaintext || !strings.Contains(string(raw), `"uid":7`) || !strings.Contains(string(raw), `"count":2`) {
		t.Fatalf("%v: %.300s", err, raw)
	}
}

// A device of the old password can't register again once a new one is kept.
func TestOldPasswordCantRegisterAgain(t *testing.T) {
	f := newIdleServer(t)
	g := pushGateway(t, f, "/nonexistent", t.TempDir())
	_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret"}`)
	old := out["token"]
	user := g.userID("user1@mail.localhost")
	changed := &Session{User: user, Email: "user1@mail.localhost", Credentials: g.users.credentials(user, "new secret"), ended: make(chan struct{})}
	if _, err := g.srv.keepBackground(context.Background(), changed); err != nil {
		t.Fatal(err)
	}
	g.srv.login = func(_ context.Context, _, password string) error {
		if password != "new secret" {
			return errBadCredentials
		}
		return nil
	}
	if status, _ := g.appRequest("POST", "/api/call", old, newTestDevice(t).registration("https://push.example.com/up/1"), nil); status != http.StatusUnauthorized {
		t.Fatalf("an old password registered: %d", status)
	}
	if g.srv.pushes.has(user) {
		t.Fatal("registered")
	}
	waitFor(t, "the old device signed out", func() bool { _, ok := g.srv.devices.get(old); return !ok })
}

// A kept sign-in password the mail server refuses ends the user's pushes.
func TestRefusedSignInPasswordEndsPushes(t *testing.T) {
	f := newIdleServer(t)
	g := pushGateway(t, f, "/nonexistent", t.TempDir())
	_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret"}`)
	if status, out := g.appRequest("POST", "/api/call", out["token"], newTestDevice(t).registration("https://push.example.com/up/1"), nil); status != http.StatusOK {
		t.Fatalf("push.register: %d %s", status, out["error"])
	}
	user := g.userID("user1@mail.localhost")
	// Changed on the mail server since: the kept one is refused, with no
	// session of the user's in memory to sign in with instead.
	g.srv.devices.remove(out["token"])
	g.srv.background.mu.Lock()
	_ = g.srv.background.write(user, map[string]json.RawMessage{"mail": json.RawMessage(`{"password":"stale"}`)})
	g.srv.background.mu.Unlock()
	g.srv.watchers.mu.Lock()
	for s := range g.srv.watchers.byUser[user].sessions {
		delete(g.srv.watchers.byUser[user].sessions, s)
	}
	g.srv.watchers.mu.Unlock()
	g.srv.pushes.mu.Lock()
	g.srv.pushes.byUser[user] = map[string]pushRegistration{"other": {Endpoint: "https://push.example.com/up/2"}}
	g.srv.pushes.mu.Unlock()
	g.srv.watchers.reload(user)
	waitFor(t, "pushes to end", func() bool { return !g.srv.pushes.has(user) && !g.srv.background.has(user) })
}

// A push the service can't take now (busy, down, or ntfy's 507 before its
// subscriber is known) is sent again, after the wait the service asks for
// when longer; one it refuses for good, or no longer wanted, isn't.
func TestPushesTheServiceCannotTakeAreSentAgain(t *testing.T) {
	keys, _ := loadKeys(filepath.Join(t.TempDir(), "master.key"))
	v, _ := newVAPID(keys)
	answers := []int{http.StatusInsufficientStorage, http.StatusTooManyRequests, http.StatusCreated}
	var waited []time.Duration
	var mu sync.Mutex
	var sent int
	service := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		mu.Lock()
		defer mu.Unlock()
		if sent == 0 {
			w.Header().Set("Retry-After", "60")
		}
		w.WriteHeader(answers[min(sent, len(answers)-1)])
		sent++
	}))
	// Read and reset between sends, while the service answers none.
	reset := func(next ...int) {
		mu.Lock()
		defer mu.Unlock()
		sent, waited, answers = 0, nil, next
	}
	count := func() int {
		mu.Lock()
		defer mu.Unlock()
		return sent
	}
	t.Cleanup(service.Close)
	device := newTestDevice(t)
	reg := pushRegistration{Endpoint: service.URL + "/up/1", P256DH: device.key.PublicKey().Bytes(), Auth: device.auth}
	p := newPusher(v, "", &netGuard{allowPrivate: true})
	send := func() error { return p.send(context.Background(), reg, []byte("{}")) }
	sleep := func(d time.Duration) { waited = append(waited, d) }
	always := func() bool { return true }

	if err := sendWithRetries(send, []time.Duration{time.Second, time.Second, time.Second}, always, sleep); err != nil {
		t.Fatalf("send: %v", err)
	}
	if count() != 3 || len(waited) != 2 || waited[0] != time.Minute || waited[1] != time.Second {
		t.Fatalf("sent %d times, waiting %v", count(), waited)
	}

	// Given up after the last wait.
	reset(http.StatusServiceUnavailable)
	var later *pushLaterError
	if err := sendWithRetries(send, []time.Duration{time.Second}, always, sleep); !errors.As(err, &later) || count() != 2 {
		t.Fatalf("still down: %v, sent %d times", err, count())
	}

	// Refused for good: not sent again.
	reset(http.StatusBadRequest)
	if err := sendWithRetries(send, []time.Duration{time.Second}, always, sleep); err == nil || errors.As(err, &later) || count() != 1 {
		t.Fatalf("refused: %v, sent %d times", err, count())
	}

	// The device withdrew meanwhile: not sent again.
	reset(http.StatusServiceUnavailable)
	if err := sendWithRetries(send, []time.Duration{time.Second}, func() bool { return false }, sleep); err != nil || count() != 1 {
		t.Fatalf("withdrawn: %v, sent %d times", err, count())
	}

	if got := retryAfter("Wed, 21 Oct 2026 07:28:00 GMT"); got != 0 {
		t.Fatalf("a date gone: %v", got)
	}
	if got := retryAfter(time.Now().Add(3 * time.Minute).UTC().Format(http.TimeFormat)); got < 2*time.Minute || got > 3*time.Minute {
		t.Fatalf("a date ahead: %v", got)
	}
	if got := retryAfter("soon"); got != 0 {
		t.Fatalf("junk: %v", got)
	}
	if got := retryAfter("86400"); got != maxRetryAfter {
		t.Fatalf("a day: %v", got)
	}
	if got := retryAfter("10000000000"); got != maxRetryAfter {
		t.Fatalf("centuries: %v", got)
	}
	if got := retryAfter("99999999999999999999999"); got != maxRetryAfter {
		t.Fatalf("past counting: %v", got)
	}
	if got := retryAfter("-5"); got != 0 {
		t.Fatalf("negative: %v", got)
	}
}

// A push sent again goes to the keys the device has then, and not at all
// once its session's life is over.
func TestPushesSentAgainFollowTheDevice(t *testing.T) {
	g := pushGateway(t, newIdleServer(t), "/nonexistent", t.TempDir())
	_, out := g.deviceSignIn(`{"name":"user1@mail.localhost","password":"secret"}`)
	register := func(d *testDevice, endpoint string) {
		t.Helper()
		if status, res := g.appRequest("POST", "/api/call", out["token"], d.registration(endpoint), nil); status != http.StatusOK {
			t.Fatalf("push.register: %d %s", status, res["error"])
		}
	}
	register(newTestDevice(t), "https://push.example.com/up/1")
	user := g.userID("user1@mail.localhost")
	var device string
	var reg pushRegistration
	for device, reg = range g.srv.pushes.devices(user) {
		break
	}

	rekeyed := newTestDevice(t)
	register(rekeyed, "https://push.example.com/up/1")
	if !g.srv.pushStillWanted(user, device, &reg, time.Now()) || !bytes.Equal(reg.P256DH, rekeyed.key.PublicKey().Bytes()) {
		t.Fatal("the new keys aren't pushed to")
	}
	if g.srv.pushStillWanted(user, device, &reg, reg.Expires.Add(time.Second)) {
		t.Fatal("pushed to past the session's life")
	}
	register(rekeyed, "https://push.example.com/up/2")
	if g.srv.pushStillWanted(user, device, &reg, time.Now()) {
		t.Fatal("pushed to the endpoint left")
	}
}

// A browser registers for push as a device does: new mail is pushed to it,
// and while it is registered, its session outlives the idle timeout. Once
// it is not, by push.unregister or signing out, the timeout is back.
func TestNewMailIsPushedToBrowsers(t *testing.T) {
	f := newIdleServer(t)
	core := filepath.Join(t.TempDir(), "core.sh")
	if err := os.WriteFile(core, []byte(fakeCore), 0o700); err != nil {
		t.Fatal(err)
	}
	data := t.TempDir()
	g := pushGateway(t, f, core, data)
	credentials := g.srv.sessions.credentials
	g.srv.sessions = newSessions(time.Hour, newSessionStore(data, g.keys), func(email, user string) (*User, error) {
		return g.users.find(g.cfg, email, user)
	})
	g.srv.sessions.credentials = credentials
	device := newTestDevice(t)
	service, got := pushService(t, device, func() string { return g.srv.pusher.vapid.publicKey() })
	register := func(client *http.Client, endpoint string) {
		t.Helper()
		var request struct{ Params map[string]string }
		_ = json.Unmarshal([]byte(device.registration(endpoint)), &request)
		if status, out := g.callWith(client, "push.register", request.Params); status != http.StatusOK {
			t.Fatalf("push.register: %d %s", status, out["error"])
		}
	}
	signIn := func() (*http.Client, string) {
		t.Helper()
		client := g.client()
		if response := g.signIn(client, "user1@mail.localhost", "secret"); response.StatusCode != http.StatusSeeOther {
			t.Fatalf("sign-in: %d", response.StatusCode)
		}
		page, _ := url.Parse(g.server.URL)
		for _, cookie := range client.Jar.Cookies(page) {
			if cookie.Name == sessionCookie {
				return client, cookie.Value
			}
		}
		t.Fatal("no session cookie")
		return nil, ""
	}
	now := time.Now()
	g.srv.sessions.now = func() time.Time { return now }
	idle := func() {
		now = now.Add(2 * time.Hour)
		g.srv.sessions.sweep()
	}

	client, token := signIn()
	register(client, service.URL+"/up/1")
	user := g.userID("user1@mail.localhost")
	browser := browserPush + g.srv.sessions.fileID(token)
	if _, ok := g.srv.pushes.devices(user)[browser]; !ok || !g.srv.background.has(user) {
		t.Fatalf("registered: %v", g.srv.pushes.devices(user))
	}
	idle()
	if _, ok := g.srv.sessions.get(token); !ok {
		t.Fatal("a browser registered for push was signed out unused")
	}
	waitFor(t, "a watch", func() bool { idles, _, _ := f.count(); return idles >= 1 })
	waitFor(t, "a sync as the watch connects", func() bool { return syncs(data, user) >= 1 })
	arrive(t, data, user, "Lunch?")
	f.push <- "* 5 EXISTS"
	waitPush(t, got, `"subject":"Lunch?"`)

	if status, out := g.callWith(client, "push.unregister", map[string]any{}); status != http.StatusOK {
		t.Fatalf("push.unregister: %d %s", status, out["error"])
	}
	idle()
	if _, ok := g.srv.sessions.get(token); ok {
		t.Fatal("a browser no longer registered outlived its idle timeout")
	}

	client, token = signIn()
	register(client, service.URL+"/up/2")
	request, _ := http.NewRequest("POST", g.server.URL+"/sign-out", nil)
	request.Header.Set("Origin", g.server.URL)
	response, err := client.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	_ = response.Body.Close()
	if g.srv.pushes.has(user) || g.srv.background.has(user) || g.srv.sessions.isKept(g.srv.sessions.fileID(token)) {
		t.Fatal("background work outlived the browser's sign-out")
	}
}

// Mail of a muted account isn't pushed: no device would show it.
func TestMutedMailIsNotPushed(t *testing.T) {
	for _, c := range []struct {
		detail string
		muted  bool
	}{
		{`{"account":"mail","count":1,"muted":true}`, true},
		{`{"account":"mail","count":1,"muted":false}`, false},
		{`{"account":"mail","count":1}`, false},
		{`not json`, false},
	} {
		if got := mutedArrival(json.RawMessage(c.detail)); got != c.muted {
			t.Errorf("%s: muted %v, want %v", c.detail, got, c.muted)
		}
	}
}

// A push subscription registered again, by another user signing in on the
// same browser say, is theirs alone: the one who had it gets none of it.
func TestRegisteringTakesTheSubscriptionOver(t *testing.T) {
	f := newIdleServer(t)
	g := pushGateway(t, f, "/nonexistent", t.TempDir())
	device := newTestDevice(t)
	endpoint := "https://push.example.com/up/shared"
	var request struct{ Params map[string]string }
	_ = json.Unmarshal([]byte(device.registration(endpoint)), &request)
	register := func(email string) (*http.Client, string) {
		t.Helper()
		client := g.client()
		if response := g.signIn(client, email, "secret"); response.StatusCode != http.StatusSeeOther {
			t.Fatalf("sign-in: %d", response.StatusCode)
		}
		if status, out := g.callWith(client, "push.register", request.Params); status != http.StatusOK {
			t.Fatalf("push.register: %d %s", status, out["error"])
		}
		page, _ := url.Parse(g.server.URL)
		for _, cookie := range client.Jar.Cookies(page) {
			if cookie.Name == sessionCookie {
				return client, cookie.Value
			}
		}
		t.Fatal("no session cookie")
		return nil, ""
	}
	_, first := register("user1@mail.localhost")
	register("user2@mail.localhost")
	user1, user2 := g.userID("user1@mail.localhost"), g.userID("user2@mail.localhost")
	if g.srv.pushes.has(user1) || g.srv.background.has(user1) || g.srv.sessions.isKept(g.srv.sessions.fileID(first)) {
		t.Fatal("the subscription's first user kept it")
	}
	if devices := g.srv.pushes.devices(user2); len(devices) != 1 {
		t.Fatalf("the second user's: %v", devices)
	}
}

// Restarted after a takeover whose old owner's file wasn't written, each
// endpoint is its newest registration's alone.
func TestLoadKeepsAnEndpointsNewestRegistration(t *testing.T) {
	data := t.TempDir()
	keys, _ := loadKeys(filepath.Join(data, "master.key"))
	first, second := strings.Repeat("a", 32), strings.Repeat("b", 32)
	reg := pushRegistration{Endpoint: "https://push.example.com/shared", P256DH: []byte{4}, Auth: []byte{1}, Created: time.Now().Add(-time.Hour)}
	if _, err := newPushes(data, keys).register(first, "dev1", reg); err != nil {
		t.Fatal(err)
	}
	// Taken over by a gateway that doesn't know the first's: its file stays.
	reg.Created = time.Now()
	if _, err := newPushes(data, keys).register(second, "dev2", reg); err != nil {
		t.Fatal(err)
	}
	loaded := newPushes(data, keys)
	if err := loaded.load(); err != nil {
		t.Fatal(err)
	}
	if loaded.has(first) || len(loaded.devices(second)) != 1 {
		t.Fatalf("loaded: %v", loaded.users())
	}
	if _, err := os.Stat(loaded.path(first)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("the old owner's file stayed: %v", err)
	}
}

// A user at the limit can still register a subscription they have again,
// from a new session on the same browser say: it leaves them as many.
func TestRegisteringAgainAtTheLimit(t *testing.T) {
	data := t.TempDir()
	keys, _ := loadKeys(filepath.Join(data, "master.key"))
	p := newPushes(data, keys)
	user := strings.Repeat("c", 32)
	for i := range maxUserPushes {
		reg := pushRegistration{Endpoint: fmt.Sprintf("https://push.example.com/%d", i), P256DH: []byte{4}, Auth: []byte{1}}
		if _, err := p.register(user, fmt.Sprintf("dev%d", i), reg); err != nil {
			t.Fatal(err)
		}
	}
	reg := pushRegistration{Endpoint: "https://push.example.com/new", P256DH: []byte{4}, Auth: []byte{1}}
	if _, err := p.register(user, "another", reg); !errors.Is(err, errTooManyPushes) {
		t.Fatalf("one over the limit: %v", err)
	}
	reg.Endpoint = "https://push.example.com/5"
	if _, err := p.register(user, "again", reg); err != nil || len(p.devices(user)) != maxUserPushes {
		t.Fatalf("registered again: %v, %d devices", err, len(p.devices(user)))
	}
}

// A browser registered for push keeps its cookie across restarts, as long
// as its session lasts; unregistered, it is a session cookie again.
func TestBrowserPushKeepsTheCookie(t *testing.T) {
	f := newIdleServer(t)
	g := pushGateway(t, f, "/nonexistent", t.TempDir())
	client := g.client()
	if response := g.signIn(client, "user1@mail.localhost", "secret"); response.StatusCode != http.StatusSeeOther {
		t.Fatalf("sign-in: %d", response.StatusCode)
	}
	cookieOf := func(method, params string) *http.Cookie {
		t.Helper()
		request, _ := http.NewRequest("POST", g.server.URL+"/api/call", strings.NewReader(`{"method":"`+method+`","params":`+params+`}`))
		request.Header.Set("Content-Type", "application/json")
		request.Header.Set("X-Meron-Request", "1")
		request.Header.Set("Origin", g.server.URL)
		response, err := client.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		_ = response.Body.Close()
		if response.StatusCode != http.StatusOK {
			t.Fatalf("%s: %d", method, response.StatusCode)
		}
		for _, cookie := range response.Cookies() {
			if cookie.Name == sessionCookie {
				return cookie
			}
		}
		t.Fatalf("%s: no cookie", method)
		return nil
	}
	var request struct{ Params json.RawMessage }
	_ = json.Unmarshal([]byte(newTestDevice(t).registration("https://push.example.com/up/1")), &request)
	kept := cookieOf("push.register", string(request.Params))
	if kept.Expires.Before(time.Now().Add(maxSessionLife-time.Hour)) || kept.Expires.After(time.Now().Add(maxSessionLife+time.Minute)) {
		t.Fatalf("registered: the cookie expires %v", kept.Expires)
	}
	if again := cookieOf("push.unregister", "{}"); !again.Expires.IsZero() || again.MaxAge != 0 || again.Value != kept.Value {
		t.Fatalf("unregistered: %+v", again)
	}
}

// A push names whose mail it is, for a browser to show only its user's.
func TestPushNamesItsUser(t *testing.T) {
	raw, err := pushPayload("u1", "mail.newMessages", json.RawMessage(`{"account":"mail","count":1}`))
	if err != nil || !strings.Contains(string(raw), `"user":"u1"`) {
		t.Fatalf("payload: %s %v", raw, err)
	}
}
