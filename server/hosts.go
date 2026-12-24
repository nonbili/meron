package main

import (
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"encoding/hex"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"slices"
	"strings"
	"syscall"
)

// Where users' mailboxes may be (MERON_SERVER_MAILBOX_HOSTS).
const (
	// mailboxHostsConfigured: on the administrator's IMAP and SMTP servers
	// only, as a webmail of one mail server has them.
	mailboxHostsConfigured = "configured"
	// mailboxHostsAny: on any server a user names, as the app on a phone
	// reaches them; but for the configured servers, none on a private
	// network unless MERON_SERVER_ALLOW_PRIVATE_HOSTS says so.
	mailboxHostsAny = "any"
)

// errPrivateHost is a server of a user's choosing on a private network, which
// the gateway doesn't reach for them unless its administrator allows it.
var errPrivateHost = errors.New("servers on a private network aren't allowed here")

// netGuard is what the gateway checks as it connects to a mailbox's server:
// a server a user named must not be on the gateway's own network (loopback,
// private and link-local addresses, cloud metadata), whatever its name
// resolves to at the time, unless the administrator allows private hosts. The
// configured servers are the administrator's own, wherever they are.
type netGuard struct {
	allowPrivate bool
	// configured are the administrator's servers, as host:port.
	configured map[string]bool
}

// mailServers are the administrator's mail servers, if there are any.
func (cfg Config) mailServers() []Endpoint {
	if cfg.IMAP.Host == "" {
		return nil
	}
	return []Endpoint{cfg.IMAP, cfg.SMTP}
}

func newNetGuard(cfg Config) *netGuard {
	guard := &netGuard{allowPrivate: cfg.AllowPrivateHosts, configured: map[string]bool{}}
	for _, server := range cfg.mailServers() {
		guard.configured[endpointKey(server)] = true
	}
	return guard
}

func endpointKey(e Endpoint) string {
	return net.JoinHostPort(strings.ToLower(strings.TrimSuffix(e.Host, ".")), fmt.Sprint(e.Port))
}

// trusted reports whether the gateway connects to server wherever its
// addresses are.
func (g *netGuard) trusted(server Endpoint) bool {
	return g == nil || g.allowPrivate || g.configured[endpointKey(server)]
}

// dialer connects to server, refusing an address on a private network for a
// server the administrator doesn't trust: checked as each connection is
// made, so a name that resolves elsewhere later is checked again.
func (g *netGuard) dialer(server Endpoint) *net.Dialer {
	dialer := &net.Dialer{}
	if g.trusted(server) {
		return dialer
	}
	dialer.Control = func(_, address string, _ syscall.RawConn) error {
		addrPort, err := netip.ParseAddrPort(address)
		if err != nil {
			return err
		}
		if privateAddr(addrPort.Addr()) {
			return fmt.Errorf("%s: %w", server.Host, errPrivateHost)
		}
		return nil
	}
	return dialer
}

// notPublic are the networks beyond net/netip's own kinds that are no place
// on the public internet: this network, shared address space (carrier NAT,
// and some networks inside), protocol assignments, benchmarks, reserved
// addresses, and IPv6 ones that carry an IPv4 address, which may be private.
var notPublic = []netip.Prefix{
	netip.MustParsePrefix("0.0.0.0/8"),
	netip.MustParsePrefix("100.64.0.0/10"),
	netip.MustParsePrefix("192.0.0.0/24"),
	netip.MustParsePrefix("198.18.0.0/15"),
	netip.MustParsePrefix("240.0.0.0/4"),
	netip.MustParsePrefix("::/96"),
	netip.MustParsePrefix("64:ff9b:1::/48"),
	netip.MustParsePrefix("2002::/16"),
}

// nat64 are the addresses an IPv6-only network reaches IPv4 at, each with the
// IPv4 one in its last four bytes.
var nat64 = netip.MustParsePrefix("64:ff9b::/96")

// privateAddr reports whether addr is no public internet address: one of the
// machine itself, its network, a link (where cloud metadata services answer)
// or none at all.
func privateAddr(addr netip.Addr) bool {
	addr = addr.WithZone("").Unmap()
	if nat64.Contains(addr) {
		bytes := addr.As16()
		addr = netip.AddrFrom4([4]byte(bytes[12:]))
	}
	return !addr.IsValid() || addr.IsLoopback() || addr.IsPrivate() || addr.IsLinkLocalUnicast() ||
		addr.IsLinkLocalMulticast() || addr.IsInterfaceLocalMulticast() || addr.IsMulticast() ||
		addr.IsUnspecified() || slices.ContainsFunc(notPublic, func(network netip.Prefix) bool { return network.Contains(addr) })
}

// tlsConfig is how the gateway checks server's certificate: as usual, or
// with a pin (the hex SHA-256 of a leaf certificate the user inspected and
// accepted, as the app has for a server whose certificate can't be checked
// so, like a bridge's self-signed one) that one leaf too.
func tlsConfig(server Endpoint) *tls.Config {
	config := &tls.Config{ServerName: server.Host}
	pin := strings.ToLower(strings.TrimSpace(server.CertPin))
	if pin == "" {
		return config
	}
	// The usual checks, made below unless the leaf is the pinned one.
	config.InsecureSkipVerify = true
	config.VerifyConnection = func(state tls.ConnectionState) error {
		if len(state.PeerCertificates) == 0 {
			return errors.New("no certificate")
		}
		leaf := state.PeerCertificates[0]
		if certFingerprint(leaf.Raw) == pin {
			return nil
		}
		intermediates := x509.NewCertPool()
		for _, cert := range state.PeerCertificates[1:] {
			intermediates.AddCert(cert)
		}
		if _, err := leaf.Verify(x509.VerifyOptions{DNSName: server.Host, Intermediates: intermediates}); err != nil {
			// As the usual checks report it.
			return &tls.CertificateVerificationError{UnverifiedCertificates: state.PeerCertificates, Err: err}
		}
		return nil
	}
	return config
}

// certFingerprint is a certificate's pin: the hex SHA-256 of its DER bytes.
func certFingerprint(der []byte) string {
	sum := sha256.Sum256(der)
	return hex.EncodeToString(sum[:])
}
