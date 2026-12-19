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

func newNetGuard(cfg Config) *netGuard {
	return &netGuard{
		allowPrivate: cfg.AllowPrivateHosts,
		configured:   map[string]bool{endpointKey(cfg.IMAP): true, endpointKey(cfg.SMTP): true},
	}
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

// cgnat is the shared address space carriers put behind NAT, and some
// networks use inside.
var cgnat = netip.MustParsePrefix("100.64.0.0/10")

// privateAddr reports whether addr is no public internet address: one of the
// machine itself, its network, a link (where cloud metadata services answer)
// or none at all.
func privateAddr(addr netip.Addr) bool {
	addr = addr.Unmap()
	return !addr.IsValid() || addr.IsLoopback() || addr.IsPrivate() || addr.IsLinkLocalUnicast() ||
		addr.IsLinkLocalMulticast() || addr.IsInterfaceLocalMulticast() || addr.IsMulticast() ||
		addr.IsUnspecified() || cgnat.Contains(addr) ||
		(addr.Is4() && (addr.As4()[0] == 0 || addr == netip.AddrFrom4([4]byte{255, 255, 255, 255})))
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
