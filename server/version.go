package main

import (
	"context"
	"crypto/tls"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"runtime/debug"
	"time"
)

// version is the release, as its build gives it (-ldflags "-X main.version=").
var version string

// buildVersion is the version, or what Go recorded of a build that was given
// none: a version made of the commit, "(devel)" where it couldn't tell.
func buildVersion() string {
	if version != "" {
		return version
	}
	if info, ok := debug.ReadBuildInfo(); ok && info.Main.Version != "" {
		return info.Main.Version
	}
	return "(devel)"
}

// healthPath answers whoever asks, signed in or not, that the gateway serves.
// It tells nothing else: no version, no users.
const healthPath = "/healthz"

func health(w http.ResponseWriter, _ *http.Request) {
	w.Header().Set("Content-Type", "text/plain; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	_, _ = io.WriteString(w, "ok\n")
}

// checkHealth asks the gateway running with these settings for its health,
// for a container, whose image has no curl to ask with.
func checkHealth(getenv func(string) string) error {
	address := or(getenv("MERON_SERVER_LISTEN"), defaultListen)
	scheme := "http"
	if getenv("MERON_SERVER_TLS_CERT") != "" {
		scheme = "https"
	}
	client := &http.Client{
		Timeout: 5 * time.Second,
		Transport: &http.Transport{
			// The address listened on, whatever a proxy setting says; Go
			// dials one that means every address (0.0.0.0) as this machine.
			DialContext: func(ctx context.Context, network, _ string) (net.Conn, error) {
				return (&net.Dialer{}).DialContext(ctx, network, address)
			},
			// Its certificate names the address users reach it at, not this
			// one, and nothing secret is sent.
			TLSClientConfig: &tls.Config{InsecureSkipVerify: true}, //nolint:gosec // see above
		},
	}
	response, err := client.Get(scheme + "://localhost" + healthPath)
	if err != nil {
		return err
	}
	defer func() { _ = response.Body.Close() }()
	body, err := io.ReadAll(io.LimitReader(response.Body, 64))
	if err != nil {
		return err
	}
	if response.StatusCode != http.StatusOK {
		return fmt.Errorf("health: %s", response.Status)
	}
	if string(body) != "ok\n" {
		return errors.New("health: another server answers there")
	}
	return nil
}
