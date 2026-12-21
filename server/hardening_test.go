package main

import (
	"crypto/tls"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// A master key others may read is refused: it opens every user's data.
func TestMasterKeyMustBePrivate(t *testing.T) {
	path := filepath.Join(t.TempDir(), "master.key")
	if _, err := loadKeys(path); err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(path, 0o640); err != nil {
		t.Fatal(err)
	}
	if _, err := loadKeys(path); err == nil || !strings.Contains(err.Error(), "chmod 600") {
		t.Fatalf("a key others read: %v", err)
	}
	if err := os.Chmod(path, 0o400); err != nil {
		t.Fatal(err)
	}
	if _, err := loadKeys(path); err != nil {
		t.Fatalf("a read-only key of its own: %v", err)
	}
	// systemd's credentials are the service's whatever the mode (an ACL's
	// mask shows as the group's bits), and only those.
	creds := t.TempDir()
	credential := filepath.Join(creds, "master.key")
	if err := os.WriteFile(credential, make([]byte, 32), 0o440); err != nil {
		t.Fatal(err)
	}
	t.Setenv("CREDENTIALS_DIRECTORY", creds)
	if _, err := loadKeys(credential); err != nil {
		t.Fatalf("a credential: %v", err)
	}
	if err := os.Chmod(path, 0o440); err != nil {
		t.Fatal(err)
	}
	if _, err := loadKeys(path); err == nil {
		t.Fatal("a shared key outside the credentials")
	}
	// Nor one reached from the credentials through a link then "..".
	if err := os.Symlink(filepath.Join(filepath.Dir(path), "sub"), filepath.Join(creds, "link")); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(filepath.Dir(path), "sub"), 0o700); err != nil {
		t.Fatal(err)
	}
	if _, err := loadKeys(creds + "/link/../master.key"); err == nil || !strings.Contains(err.Error(), "chmod 600") {
		t.Fatalf("a shared key through a link: %v", err)
	}
}

// Listening beyond the machine in plain HTTP, with no proxy named, is
// warned about; behind a proxy, with TLS, or on loopback, it isn't.
func TestPlainHTTPWarning(t *testing.T) {
	proxy := []netip.Prefix{netip.MustParsePrefix("10.0.0.1/32")}
	for _, c := range []struct {
		cfg  Config
		warn bool
	}{
		{Config{Listen: "127.0.0.1:8090"}, false},
		{Config{Listen: "[::1]:8090"}, false},
		{Config{Listen: "localhost:8090"}, false},
		{Config{Listen: ":8090"}, true},
		{Config{Listen: "0.0.0.0:8090"}, true},
		{Config{Listen: "100.98.239.118:8090"}, true},
		{Config{Listen: ":8090", TrustedProxies: proxy}, false},
		{Config{Listen: ":443", TLSCert: "cert.pem", TLSKey: "key.pem"}, false},
	} {
		if got := plainHTTPWarning(c.cfg) != ""; got != c.warn {
			t.Errorf("%+v: warned %v", c.cfg, got)
		}
	}
}

// HSTS goes with what the gateway serves over HTTPS itself, not over HTTP.
func TestHSTSOverTLSOnly(t *testing.T) {
	handler := headers(http.HandlerFunc(func(http.ResponseWriter, *http.Request) {}))
	for _, secure := range []bool{false, true} {
		r := httptest.NewRequest(http.MethodGet, "/", nil)
		if secure {
			r.TLS = &tls.ConnectionState{}
		}
		w := httptest.NewRecorder()
		handler.ServeHTTP(w, r)
		if got := w.Header().Get("Strict-Transport-Security") != ""; got != secure {
			t.Errorf("TLS %v: HSTS %v", secure, got)
		}
	}
}
