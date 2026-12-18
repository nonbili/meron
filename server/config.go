package main

import (
	"fmt"
	"net"
	"net/netip"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

// Endpoint is a mail server the administrator configured: every user signs in
// to the same IMAP server and sends through the same SMTP server.
type Endpoint struct {
	Host     string `json:"host"`
	Port     int    `json:"port"`
	Security string `json:"security"` // tls, starttls or none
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

type Config struct {
	Listen string
	// Data holds one profile folder per user, and the master key unless
	// MasterKey puts it elsewhere.
	Data string
	// MasterKey is the file of the key every user's store, record and
	// session keys derive from. Kept apart from Data, a backup of the one
	// doesn't open the other.
	MasterKey string
	// Core is the meron-core binary each worker runs.
	Core string
	IMAP Endpoint
	SMTP Endpoint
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
}

func configFromEnv(getenv func(string) string) (Config, error) {
	cfg := Config{
		Listen:      or(getenv("MERON_SERVER_LISTEN"), "127.0.0.1:8090"),
		Data:        getenv("MERON_SERVER_DATA"),
		Core:        getenv("MERON_SERVER_CORE"),
		Static:      getenv("MERON_SERVER_STATIC"),
		MaxWorkers:  64,
		MaxWatchers: 1000,
		// Long enough to keep a user reading warm (each start is a fresh
		// IMAP sign-in), short enough to free the slot soon after.
		WorkerIdle:      30 * time.Second,
		InsecureCookies: getenv("MERON_SERVER_INSECURE_COOKIES") == "1",
		TLSCert:         getenv("MERON_SERVER_TLS_CERT"),
		TLSKey:          getenv("MERON_SERVER_TLS_KEY"),
	}
	if (cfg.TLSCert == "") != (cfg.TLSKey == "") {
		return cfg, fmt.Errorf("MERON_SERVER_TLS_CERT and MERON_SERVER_TLS_KEY go together")
	}
	if cfg.Data == "" || cfg.Core == "" {
		return cfg, fmt.Errorf("MERON_SERVER_DATA and MERON_SERVER_CORE are required")
	}
	cfg.MasterKey = or(getenv("MERON_SERVER_MASTER_KEY"), filepath.Join(cfg.Data, "master.key"))
	var err error
	if cfg.IMAP, err = parseEndpoint(getenv("MERON_SERVER_IMAP")); err != nil {
		return cfg, fmt.Errorf("MERON_SERVER_IMAP: %w", err)
	}
	if cfg.SMTP, err = parseEndpoint(getenv("MERON_SERVER_SMTP")); err != nil {
		return cfg, fmt.Errorf("MERON_SERVER_SMTP: %w", err)
	}
	if value := getenv("MERON_SERVER_MAX_WORKERS"); value != "" {
		if cfg.MaxWorkers, err = strconv.Atoi(value); err != nil || cfg.MaxWorkers < 1 {
			return cfg, fmt.Errorf("MERON_SERVER_MAX_WORKERS: %q", value)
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

func or(value, fallback string) string {
	if value == "" {
		return fallback
	}
	return value
}
