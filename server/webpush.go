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
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"
)

// Web Push (RFC 8030) is how the gateway wakes a device that holds no
// connection to it: the device gives it a push service's URL (UnifiedPush's
// distributor, say) and a key of its own, and the gateway POSTs messages
// there, encrypted to that key (RFC 8291, aes128gcm), so the push service
// carries what it can't read. The gateway signs each request with its VAPID
// key (RFC 8292), which push services may ask a device to register with.

// maxPushPlaintext is the most a message may hold: a push service takes at
// least 4096 bytes of body, which the header (86 bytes), the padding
// delimiter (1) and the tag (16) take their share of.
const maxPushPlaintext = 4096 - 86 - 1 - 16

// vapid is the gateway's key for signing push requests: derived from the
// master key, so it is the same across restarts, with nothing more to keep.
type vapid struct {
	key *ecdsa.PrivateKey
	// public is the key in the uncompressed form apps register with.
	public []byte
}

func newVAPID(keys *Keys) (*vapid, error) {
	mac := hmac.New(sha256.New, keys.master)
	mac.Write([]byte("meron-vapid"))
	key, err := ecdsa.ParseRawPrivateKey(elliptic.P256(), mac.Sum(nil))
	if err != nil {
		return nil, fmt.Errorf("vapid key: %w", err)
	}
	public, err := key.PublicKey.Bytes()
	if err != nil {
		return nil, fmt.Errorf("vapid key: %w", err)
	}
	return &vapid{key: key, public: public}, nil
}

// publicKey is the key as apps give it to their push service.
func (v *vapid) publicKey() string { return base64.RawURLEncoding.EncodeToString(v.public) }

// authorization is the Authorization header for a push to endpoint: a JWT
// for the push service's origin, signed with ES256, and the key to check it.
func (v *vapid) authorization(endpoint, contact string, now time.Time) (string, error) {
	u, err := url.Parse(endpoint)
	if err != nil {
		return "", err
	}
	claims := map[string]any{
		"aud": u.Scheme + "://" + u.Host,
		"exp": now.Add(12 * time.Hour).Unix(),
	}
	if contact != "" {
		claims["sub"] = contact
	}
	header, _ := json.Marshal(map[string]string{"typ": "JWT", "alg": "ES256"})
	body, _ := json.Marshal(claims)
	signed := base64.RawURLEncoding.EncodeToString(header) + "." + base64.RawURLEncoding.EncodeToString(body)
	digest := sha256.Sum256([]byte(signed))
	r, s, err := ecdsa.Sign(rand.Reader, v.key, digest[:])
	if err != nil {
		return "", err
	}
	signature := make([]byte, 64)
	r.FillBytes(signature[:32])
	s.FillBytes(signature[32:])
	jwt := signed + "." + base64.RawURLEncoding.EncodeToString(signature)
	return "vapid t=" + jwt + ", k=" + v.publicKey(), nil
}

// encryptPush seals plain for a device whose push key is p256dh (an
// uncompressed P-256 point) and auth secret is auth, as RFC 8291 has it: one
// aes128gcm record, under a key agreed with a fresh key of the gateway's.
func encryptPush(plain, p256dh, auth []byte) ([]byte, error) {
	if len(plain) > maxPushPlaintext {
		return nil, errors.New("push message too long")
	}
	device, err := ecdh.P256().NewPublicKey(p256dh)
	if err != nil {
		return nil, fmt.Errorf("device key: %w", err)
	}
	ephemeral, err := ecdh.P256().GenerateKey(rand.Reader)
	if err != nil {
		return nil, err
	}
	shared, err := ephemeral.ECDH(device)
	if err != nil {
		return nil, err
	}
	salt := make([]byte, 16)
	if _, err := rand.Read(salt); err != nil {
		return nil, err
	}
	return sealPush(plain, device.Bytes(), auth, ephemeral.PublicKey().Bytes(), shared, salt)
}

// sealPush is encryptPush once the keys are agreed: split out so the RFC's
// worked example can check it.
func sealPush(plain, devicePublic, auth, serverPublic, shared, salt []byte) ([]byte, error) {
	prk, err := hkdf.Extract(sha256.New, shared, auth)
	if err != nil {
		return nil, err
	}
	info := "WebPush: info\x00" + string(devicePublic) + string(serverPublic)
	ikm, err := hkdf.Expand(sha256.New, prk, info, 32)
	if err != nil {
		return nil, err
	}
	prk, err = hkdf.Extract(sha256.New, ikm, salt)
	if err != nil {
		return nil, err
	}
	cek, err := hkdf.Expand(sha256.New, prk, "Content-Encoding: aes128gcm\x00", 16)
	if err != nil {
		return nil, err
	}
	nonce, err := hkdf.Expand(sha256.New, prk, "Content-Encoding: nonce\x00", 12)
	if err != nil {
		return nil, err
	}
	block, err := aes.NewCipher(cek)
	if err != nil {
		return nil, err
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return nil, err
	}
	var out bytes.Buffer
	out.Write(salt)
	_ = binary.Write(&out, binary.BigEndian, uint32(4096))
	out.WriteByte(byte(len(serverPublic)))
	out.Write(serverPublic)
	// The last record's padding delimiter, with no padding after it.
	record := append(append([]byte(nil), plain...), 0x02)
	return aead.Seal(out.Bytes(), nonce, record, nil), nil
}

// errPushGone is a subscription the push service no longer has: the app
// was uninstalled, or chose another distributor.
var errPushGone = errors.New("push subscription gone")

// pushLaterError is a push the service couldn't take now: unreachable,
// busy, down, or (ntfy's 507) not yet sure of its subscriber. Worth sending
// again, not before after when the service said when.
type pushLaterError struct {
	err   error
	after time.Duration
}

func (e *pushLaterError) Error() string { return e.err.Error() }

func (e *pushLaterError) Unwrap() error { return e.err }

// maxRetryAfter bounds how long a push service may ask the gateway to wait.
const maxRetryAfter = 10 * time.Minute

// retryAfter reads a Retry-After, in seconds or as a date; junk counts as
// none.
func retryAfter(header string) time.Duration {
	header = strings.TrimSpace(header)
	if seconds, err := strconv.ParseUint(header, 10, 64); err == nil || errors.Is(err, strconv.ErrRange) {
		// Too many to parse are as many as allowed.
		return time.Duration(min(seconds, uint64(maxRetryAfter/time.Second))) * time.Second
	}
	if at, err := http.ParseTime(header); err == nil {
		return max(0, min(time.Until(at), maxRetryAfter))
	}
	return 0
}

// pusher sends push messages.
type pusher struct {
	vapid   *vapid
	contact string
	client  *http.Client
	now     func() time.Time
}

// newPusher pushes through guard, which must trust no server of its own: a
// push service is the device's choice, never a mailbox server's exception.
func newPusher(v *vapid, contact string, guard *netGuard) *pusher {
	transport := &http.Transport{
		// The device names the push service: reached on public addresses
		// only, unless the administrator allows private hosts, and never
		// through a proxy the environment names.
		Proxy: nil,
		DialContext: func(ctx context.Context, network, address string) (net.Conn, error) {
			host, port, err := net.SplitHostPort(address)
			if err != nil {
				return nil, err
			}
			number, _ := strconv.Atoi(port)
			return guard.dialer(Endpoint{Host: host, Port: number}).DialContext(ctx, network, address)
		},
		TLSHandshakeTimeout:   10 * time.Second,
		ResponseHeaderTimeout: 20 * time.Second,
		MaxIdleConnsPerHost:   4,
		IdleConnTimeout:       90 * time.Second,
	}
	return &pusher{
		vapid:   v,
		contact: contact,
		client: &http.Client{
			Transport: transport,
			Timeout:   30 * time.Second,
			// A push service answers where it is: a redirect is no push.
			CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
		},
		now: time.Now,
	}
}

// pushTTL is how long a push service keeps a message for a device it can't
// reach: news of mail older than that is no news.
const pushTTL = 24 * time.Hour

// send pushes plain to the device registered as reg. errPushGone is a
// subscription to forget.
func (p *pusher) send(ctx context.Context, reg pushRegistration, plain []byte) error {
	body, err := encryptPush(plain, reg.P256DH, reg.Auth)
	if err != nil {
		return err
	}
	request, err := http.NewRequestWithContext(ctx, http.MethodPost, reg.Endpoint, bytes.NewReader(body))
	if err != nil {
		return err
	}
	authorization, err := p.vapid.authorization(reg.Endpoint, p.contact, p.now())
	if err != nil {
		return err
	}
	request.Header.Set("Authorization", authorization)
	request.Header.Set("Content-Encoding", "aes128gcm")
	request.Header.Set("Content-Type", "application/octet-stream")
	request.Header.Set("TTL", strconv.Itoa(int(pushTTL.Seconds())))
	// New mail is what a user wants to know at once, even with the device
	// dozing.
	request.Header.Set("Urgency", "high")
	response, err := p.client.Do(request)
	if err != nil {
		// Not the URL, which is the subscription's secret: its host only.
		var urlErr *url.Error
		if errors.As(err, &urlErr) {
			err = fmt.Errorf("push service %s: %w", request.URL.Host, urlErr.Err)
		}
		// A host the gateway may not reach stays one.
		if errors.Is(err, errPrivateHost) {
			return err
		}
		return &pushLaterError{err: err}
	}
	defer func() { _ = response.Body.Close() }()
	_, _ = io.Copy(io.Discard, io.LimitReader(response.Body, 4096))
	switch {
	case response.StatusCode >= 200 && response.StatusCode < 300:
		return nil
	case response.StatusCode == http.StatusNotFound || response.StatusCode == http.StatusGone:
		return errPushGone
	case response.StatusCode == http.StatusTooManyRequests || response.StatusCode >= 500:
		return &pushLaterError{
			err:   fmt.Errorf("push service answered %s", response.Status),
			after: retryAfter(response.Header.Get("Retry-After")),
		}
	default:
		return fmt.Errorf("push service answered %s", response.Status)
	}
}

// validPushEndpoint reports whether endpoint is a URL the gateway may push
// to: HTTPS, or plain HTTP where private hosts are allowed (a push service
// on the local network, for testing).
func validPushEndpoint(endpoint string, allowHTTP bool) bool {
	if len(endpoint) > 2048 || strings.ContainsAny(endpoint, " \r\n\t") {
		return false
	}
	u, err := url.Parse(endpoint)
	if err != nil || u.Host == "" || u.User != nil || u.Fragment != "" {
		return false
	}
	return u.Scheme == "https" || (allowHTTP && u.Scheme == "http")
}
