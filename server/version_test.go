package main

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestVersionCommandNeedsNoSettings(t *testing.T) {
	version = "0.6.9"
	t.Cleanup(func() { version = "" })
	var out strings.Builder
	if err := command([]string{"version"}, func(string) string { return "" }, nil, &out); err != nil {
		t.Fatal(err)
	}
	if out.String() != "0.6.9\n" {
		t.Fatalf("version: %q", out.String())
	}
}

func TestHealthCommandAsksTheGateway(t *testing.T) {
	g := newGateway(t, "")
	run := func(server *httptest.Server, cert string) error {
		env := map[string]string{
			"MERON_SERVER_LISTEN":   server.Listener.Addr().String(),
			"MERON_SERVER_TLS_CERT": cert,
		}
		return command([]string{"health"}, func(key string) string { return env[key] }, nil, &strings.Builder{})
	}
	if err := run(g.server, ""); err != nil {
		t.Fatalf("a running gateway: %v", err)
	}
	secure := httptest.NewTLSServer(g.srv.routes())
	defer secure.Close()
	if err := run(secure, "cert.pem"); err != nil {
		t.Fatalf("one serving HTTPS: %v", err)
	}
	other := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write([]byte("hello"))
	}))
	defer other.Close()
	if err := run(other, ""); err == nil {
		t.Fatal("another server passed for the gateway")
	}
	other.Close()
	if err := run(other, ""); err == nil {
		t.Fatal("a stopped gateway is healthy")
	}
}
