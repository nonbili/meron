package main

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"net"
	"net/netip"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"time"
)

// Endpoint is a mail server: one the administrator configured, which users
// sign in to and send through, or one a user added a mailbox on.
type Endpoint struct {
	Host     string `json:"host"`
	Port     int    `json:"port"`
	Security string `json:"security"` // tls, starttls or none
	// CertPin is the hex SHA-256 of a certificate the user accepted for a
	// server of theirs whose certificate can't be checked as usual.
	CertPin string `json:"cert_pin,omitempty"`
}

func (e Endpoint) Addr() string { return net.JoinHostPort(e.Host, strconv.Itoa(e.Port)) }

// parseEndpoint reads host:port:security.
func parseEndpoint(value string) (Endpoint, error) {
	parts := strings.Split(value, ":")
	if len(parts) != 3 {
		return Endpoint{}, fmt.Errorf("%q: want host:port:security", value)
	}
	port, err := strconv.Atoi(parts[1])
	if err != nil || port <= 0 || port > 65535 {
		return Endpoint{}, fmt.Errorf("%q: bad port", value)
	}
	switch parts[2] {
	case "tls", "starttls", "none":
	default:
		return Endpoint{}, fmt.Errorf("%q: security is tls, starttls or none", value)
	}
	return Endpoint{Host: parts[0], Port: port, Security: parts[2]}, nil
}

// How users sign in (MERON_SERVER_SIGNIN).
const (
	// signInIMAP: with the address and password of a mailbox on the
	// configured IMAP server, which becomes their first account.
	signInIMAP = "imap"
	// signInLocal: with a user name and password of the gateway's own, its
	// users created by the administrator (meron-server adduser); every
	// mailbox is one they add.
	signInLocal = "local"
	// signInOIDC: at an OpenID Connect provider (oidc.go); every mailbox is
	// one they add.
	signInOIDC = "oidc"
)

// defaultListen is this machine only, for a reverse proxy on it.
const defaultListen = "127.0.0.1:8090"

// defaultMaxMailboxes is how many mailboxes a user may have unless
// MERON_SERVER_MAX_MAILBOXES says.
const defaultMaxMailboxes = 20

// defaultWorkerMemory is how much a worker may allocate unless
// MERON_SERVER_WORKER_MEMORY says.
const defaultWorkerMemory = 1 << 30

type Config struct {
	Listen string
	// Name is what apps call the gateway where users don't name it
	// themselves, "Studio mail" say. Optional: apps show its address.
	Name string
	// Data holds one profile folder per user, and the master key unless
	// MasterKey puts it elsewhere.
	Data string
	// MasterKey is the file of the key every user's store, record and
	// session keys derive from. Kept apart from Data, a backup of the one
	// doesn't open the other.
	MasterKey string
	// Cache holds what users' workers and uploads keep only for a while:
	// mail images and attachments, decrypted ones, composer uploads. It is
	// emptied as the gateway starts, so none of it outlives a restart or
	// lands in a backup of Data; memory-backed by default where the system
	// has a place for it (/dev/shm). Each user's is under media-cache/.
	Cache string
	// cacheDefault: Cache is the default, not chosen by the operator.
	cacheDefault bool
	// MediaCap bounds each user's cache of mail images and attachments, in
	// bytes: in memory, it is memory.
	MediaCap int64
	// CacheCap bounds all users' caches together, in bytes.
	CacheCap int64
	// WorkerMemory bounds what each worker may allocate, in bytes.
	WorkerMemory int64
	// Core is the meron-core binary each worker runs.
	Core string
	// SignIn is how users sign in: signInIMAP, with a mailbox on IMAP, or
	// signInLocal, with an account of the gateway's own, or signInOIDC, at
	// the provider OIDC names.
	SignIn string
	OIDC   OIDCConfig
	// IMAP and SMTP are the administrator's mail servers; none (no Host)
	// where users neither sign in with a mailbox nor must have theirs there.
	IMAP Endpoint
	SMTP Endpoint
	// MailboxHosts is where users may add mailboxes: mailboxHostsConfigured,
	// on IMAP and SMTP only, or mailboxHostsAny.
	MailboxHosts string
	// MaxMailboxes bounds how many mailboxes a user may have, the one they
	// sign in with among them.
	MaxMailboxes int
	// Sharing lets users share mailboxes they added with other users
	// (mailboxes.go). Off, none can be shared or joined; those that are
	// stay so.
	Sharing bool
	// AllowPrivateHosts lets a mailbox a user adds be on a private network
	// (the machine itself, its LAN): for testing, or a mail server of one's
	// own beside the gateway. Off, the gateway connects to none for a user.
	AllowPrivateHosts bool
	// Static is the built frontend, served to signed-in users. Optional.
	Static     string
	MaxWorkers int
	// MaxWatchers bounds the IMAP connections kept idling for new mail, one
	// per account of each session with a page open. 0 watches nothing.
	MaxWatchers int
	// WorkerIdle is how long a worker waits for its user's next request.
	WorkerIdle time.Duration
	// TLSCert and TLSKey, both set, have the gateway serve HTTPS itself
	// rather than behind a reverse proxy that does.
	TLSCert, TLSKey string
	// InsecureCookies drops the Secure flag, for plain-HTTP development only.
	InsecureCookies bool
	// TrustedProxies are the reverse proxies whose X-Forwarded-For names the
	// client, for sign-in rate limits.
	TrustedProxies []netip.Prefix
	// Background lets the gateway work for users while none of their
	// sessions is around: watch their mail and push it to their devices.
	// It keeps a copy of their mailboxes' secrets for that, which the master
	// key opens (background.go). On unless MERON_SERVER_BACKGROUND=off,
	// which destroys every copy as the gateway starts.
	Background bool
	// PushContact is how a push service may reach the administrator (a
	// mailto: or https: URL), given in each push request. Optional.
	PushContact string
	// NoWorkerSandbox runs workers without their sandbox (meron-core's
	// sidecar/sandbox.rs), where it gets in the way. Off by default.
	NoWorkerSandbox bool
	// RequireWorkerSandbox runs workers only fully in their sandbox: on a
	// system that can't, the gateway doesn't start.
	RequireWorkerSandbox bool
}

// withoutMailbox reports whether users sign in with something other than a
// mailbox: the gateway then has no sign-in password to try on a mail server.
func (cfg Config) withoutMailbox() bool {
	return cfg.SignIn == signInLocal || cfg.SignIn == signInOIDC
}

func configFromEnv(getenv func(string) string) (Config, error) {
	cfg := Config{
		Listen:       or(getenv("MERON_SERVER_LISTEN"), defaultListen),
		Name:         strings.TrimSpace(getenv("MERON_SERVER_NAME")),
		Data:         getenv("MERON_SERVER_DATA"),
		Core:         getenv("MERON_SERVER_CORE"),
		Static:       getenv("MERON_SERVER_STATIC"),
		MaxWorkers:   64,
		MaxMailboxes: defaultMaxMailboxes,
		MaxWatchers:  1000,
		// Long enough to keep a user reading warm (each start is a fresh
		// IMAP sign-in), short enough to free the slot soon after.
		WorkerIdle:        30 * time.Second,
		InsecureCookies:   getenv("MERON_SERVER_INSECURE_COOKIES") == "1",
		TLSCert:           getenv("MERON_SERVER_TLS_CERT"),
		TLSKey:            getenv("MERON_SERVER_TLS_KEY"),
		SignIn:            or(getenv("MERON_SERVER_SIGNIN"), signInIMAP),
		MailboxHosts:      or(getenv("MERON_SERVER_MAILBOX_HOSTS"), mailboxHostsConfigured),
		AllowPrivateHosts: getenv("MERON_SERVER_ALLOW_PRIVATE_HOSTS") == "1",
		PushContact:       strings.TrimSpace(getenv("MERON_SERVER_PUSH_CONTACT")),
	}
	switch getenv("MERON_SERVER_WORKER_SANDBOX") {
	case "", "on":
	case "off":
		cfg.NoWorkerSandbox = true
	case "required":
		cfg.RequireWorkerSandbox = true
	default:
		return cfg, fmt.Errorf("MERON_SERVER_WORKER_SANDBOX: %q, want on, required or off", getenv("MERON_SERVER_WORKER_SANDBOX"))
	}
	switch getenv("MERON_SERVER_BACKGROUND") {
	case "", "on":
		cfg.Background = true
	case "off":
	default:
		return cfg, fmt.Errorf("MERON_SERVER_BACKGROUND: %q, want on or off", getenv("MERON_SERVER_BACKGROUND"))
	}
	switch getenv("MERON_SERVER_SHARING") {
	case "", "off":
	case "on":
		cfg.Sharing = true
	default:
		return cfg, fmt.Errorf("MERON_SERVER_SHARING: %q, want on or off", getenv("MERON_SERVER_SHARING"))
	}
	if cfg.PushContact != "" && !strings.HasPrefix(cfg.PushContact, "mailto:") && !strings.HasPrefix(cfg.PushContact, "https://") {
		return cfg, fmt.Errorf("MERON_SERVER_PUSH_CONTACT: %q, want a mailto: or https: URL", cfg.PushContact)
	}
	if cfg.MailboxHosts != mailboxHostsConfigured && cfg.MailboxHosts != mailboxHostsAny {
		return cfg, fmt.Errorf("MERON_SERVER_MAILBOX_HOSTS: %q, want configured or any", cfg.MailboxHosts)
	}
	switch cfg.SignIn {
	case signInIMAP, signInLocal:
	case signInOIDC:
		var err error
		if cfg.OIDC, err = oidcConfigFromEnv(getenv); err != nil {
			return cfg, err
		}
	default:
		return cfg, fmt.Errorf("MERON_SERVER_SIGNIN: %q, want imap, local or oidc", cfg.SignIn)
	}
	if (cfg.TLSCert == "") != (cfg.TLSKey == "") {
		return cfg, fmt.Errorf("MERON_SERVER_TLS_CERT and MERON_SERVER_TLS_KEY go together")
	}
	if cfg.Data == "" || cfg.Core == "" {
		return cfg, fmt.Errorf("MERON_SERVER_DATA and MERON_SERVER_CORE are required")
	}
	cfg.MasterKey = or(getenv("MERON_SERVER_MASTER_KEY"), filepath.Join(cfg.Data, "master.key"))
	if cache := getenv("MERON_SERVER_CACHE"); cache != "" {
		// Cleaned: with a trailing slash, the link checks would follow a
		// link planted at the folder's name.
		cfg.Cache = filepath.Clean(cache)
	} else {
		cfg.Cache, cfg.cacheDefault = defaultCache(cfg.Data), true
	}
	cfg.MediaCap = 100 << 20
	var err error
	if value := getenv("MERON_SERVER_MEDIA_CAP"); value != "" {
		if cfg.MediaCap, err = strconv.ParseInt(value, 10, 64); err != nil || cfg.MediaCap < 1<<20 {
			return cfg, fmt.Errorf("MERON_SERVER_MEDIA_CAP: %q, in bytes, at least 1 MiB", value)
		}
	}
	// Never less than what one user's own caps let them have.
	cfg.CacheCap = max(defaultCacheCap, 3*cfg.MediaCap)
	if value := getenv("MERON_SERVER_CACHE_CAP"); value != "" {
		if cfg.CacheCap, err = strconv.ParseInt(value, 10, 64); err != nil || cfg.CacheCap < 2*cfg.MediaCap {
			return cfg, fmt.Errorf("MERON_SERVER_CACHE_CAP: %q, in bytes, at least twice MERON_SERVER_MEDIA_CAP (%d)", value, cfg.MediaCap)
		}
	}
	cfg.WorkerMemory = defaultWorkerMemory
	if value := getenv("MERON_SERVER_WORKER_MEMORY"); value != "" {
		if cfg.WorkerMemory, err = strconv.ParseInt(value, 10, 64); err != nil || cfg.WorkerMemory < 256<<20 {
			return cfg, fmt.Errorf("MERON_SERVER_WORKER_MEMORY: %q, in bytes, at least 256 MiB", value)
		}
	}
	// With no mailbox to sign in with, nor servers mailboxes must be on,
	// there may be no mail server of the administrator's at all.
	imap, smtp := getenv("MERON_SERVER_IMAP"), getenv("MERON_SERVER_SMTP")
	if imap != "" || smtp != "" || !cfg.withoutMailbox() || cfg.MailboxHosts != mailboxHostsAny {
		if cfg.IMAP, err = parseEndpoint(imap); err != nil {
			return cfg, fmt.Errorf("MERON_SERVER_IMAP: %w", err)
		}
		if cfg.SMTP, err = parseEndpoint(smtp); err != nil {
			return cfg, fmt.Errorf("MERON_SERVER_SMTP: %w", err)
		}
	}
	if value := getenv("MERON_SERVER_MAX_WORKERS"); value != "" {
		if cfg.MaxWorkers, err = strconv.Atoi(value); err != nil || cfg.MaxWorkers < 1 {
			return cfg, fmt.Errorf("MERON_SERVER_MAX_WORKERS: %q", value)
		}
	}
	if value := getenv("MERON_SERVER_MAX_MAILBOXES"); value != "" {
		if cfg.MaxMailboxes, err = strconv.Atoi(value); err != nil || cfg.MaxMailboxes < 1 {
			return cfg, fmt.Errorf("MERON_SERVER_MAX_MAILBOXES: %q", value)
		}
	}
	if value := getenv("MERON_SERVER_MAX_WATCHERS"); value != "" {
		if cfg.MaxWatchers, err = strconv.Atoi(value); err != nil || cfg.MaxWatchers < 0 {
			return cfg, fmt.Errorf("MERON_SERVER_MAX_WATCHERS: %q", value)
		}
	}
	if value := getenv("MERON_SERVER_WORKER_IDLE"); value != "" {
		if cfg.WorkerIdle, err = time.ParseDuration(value); err != nil || cfg.WorkerIdle <= 0 {
			return cfg, fmt.Errorf("MERON_SERVER_WORKER_IDLE: %q", value)
		}
	}
	for _, value := range strings.FieldsFunc(getenv("MERON_SERVER_TRUSTED_PROXIES"), func(r rune) bool { return r == ',' || r == ' ' }) {
		prefix, err := netip.ParsePrefix(value)
		if err != nil {
			addr, addrErr := netip.ParseAddr(value)
			if addrErr != nil {
				return cfg, fmt.Errorf("MERON_SERVER_TRUSTED_PROXIES: %q", value)
			}
			prefix = netip.PrefixFrom(addr, addr.BitLen())
		}
		cfg.TrustedProxies = append(cfg.TrustedProxies, prefix)
	}
	return cfg, nil
}

// plainHTTPWarning is what to tell an administrator whose gateway listens
// beyond the machine in plain HTTP with no proxy named: passwords and tokens
// would cross the network readable. Empty when it doesn't.
func plainHTTPWarning(cfg Config) string {
	if cfg.TLSCert != "" || len(cfg.TrustedProxies) > 0 {
		return ""
	}
	host, _, err := net.SplitHostPort(cfg.Listen)
	if err != nil {
		return ""
	}
	if addr, err := netip.ParseAddr(host); err == nil && addr.IsLoopback() || host == "localhost" {
		return ""
	}
	return fmt.Sprintf("warning: listening on %s in plain HTTP: serve it over HTTPS, behind a reverse proxy (MERON_SERVER_TRUSTED_PROXIES) or with MERON_SERVER_TLS_CERT and MERON_SERVER_TLS_KEY", cfg.Listen)
}

func or(value, fallback string) string {
	if value == "" {
		return fallback
	}
	return value
}

// defaultCache is a folder in memory where the system offers one (Linux's
// /dev/shm), else in the temporary folder, named after the data folder so
// two gateways on one machine don't empty each other's.
func defaultCache(data string) string {
	if abs, err := filepath.Abs(data); err == nil {
		data = abs
	}
	sum := sha256.Sum256([]byte(data))
	name := "meron-server-" + hex.EncodeToString(sum[:6])
	if runtime.GOOS == "linux" {
		if info, err := os.Stat("/dev/shm"); err == nil && info.IsDir() {
			return filepath.Join("/dev/shm", name)
		}
	}
	return filepath.Join(os.TempDir(), name)
}
