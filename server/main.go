// Command meron-server serves Meron's web app to many users: it signs each in
// against the configured IMAP server and runs their requests in a short-lived
// meron-core worker of their own.
package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
	"time"
)

// sessionIdle signs a browser out after this long without a request.
const sessionIdle = 12 * time.Hour

func main() {
	if len(os.Args) > 1 {
		if err := command(os.Args[1:], os.Getenv, os.Stdin, os.Stdout); err != nil {
			log.Fatal(err)
		}
		return
	}
	cfg, err := configFromEnv(os.Getenv)
	if err != nil {
		log.Fatal(err)
	}
	keys, err := loadKeys(cfg.MasterKey)
	if err != nil {
		log.Fatalf("master key: %v", err)
	}
	cache, err := prepareCache(cfg)
	if err != nil {
		log.Fatal(err)
	}
	defer removeCache(cfg, cache)
	cfg.Cache = cache
	maxOutgoing = cfg.MediaCap
	users := newUsers(cfg.Data, keys)
	sessions := newSessions(sessionIdle, newSessionStore(cfg.Data, keys), func(email, user string) (*User, error) {
		return users.find(cfg, email, user)
	})
	sessions.credentials = func(user, password string) Credentials { return users.credentials(user, password) }
	sessions.sweep()
	devices := newSessions(deviceIdle, newDeviceStore(cfg.Data, keys), sessions.lookup)
	devices.maxLife = maxDeviceLife
	devices.credentials = sessions.credentials
	devices.sweep()
	events := newHub()
	pool := newPool(cfg, keys, events)
	pool.accounts = users.accountsOf
	gateway := newServer(cfg, sessions, users, pool, events)
	gateway.devices = devices
	gateway.watchers.accounts = users.accountsOf
	if err := gateway.enableBackground(keys); err != nil {
		log.Fatal(err)
	}
	server := &http.Server{
		Addr:              cfg.Listen,
		Handler:           gateway.routes(),
		ReadHeaderTimeout: 10 * time.Second,
		// Served to clients directly, without a proxy closing idle
		// connections, a connection left idle is closed.
		IdleTimeout: 2 * time.Minute,
	}

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	go func() {
		ticker := time.NewTicker(time.Minute)
		defer ticker.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-ticker.C:
				sessions.sweep()
				devices.sweep()
				gateway.prunePushes()
				sweepCache(cfg.Cache, func(user string) bool {
					return sessions.active(user) || devices.active(user) || pool.running(user)
				})
			}
		}
	}()
	// Event streams never end on their own: end them once shutdown starts.
	server.RegisterOnShutdown(events.closeAll)
	done := make(chan struct{})
	go func() {
		defer close(done)
		<-ctx.Done()
		shutdown, cancel := context.WithTimeout(context.Background(), 70*time.Second)
		defer cancel()
		_ = server.Shutdown(shutdown)
		gateway.watchers.stop()
		pool.Close(shutdown)
	}()
	serve := server.ListenAndServe
	if cfg.TLSCert != "" {
		serve = func() error { return server.ListenAndServeTLS(cfg.TLSCert, cfg.TLSKey) }
		log.Printf("meron-server listening on %s (HTTPS)", cfg.Listen)
	} else {
		log.Printf("meron-server listening on %s", cfg.Listen)
	}
	if err := serve(); !errors.Is(err, http.ErrServerClosed) {
		log.Fatal(err)
	}
	<-done
}

// command runs an administrator's command:
//
//	meron-server adduser <name>   make a user of the gateway's own
//	                              (MERON_SERVER_SIGNIN=local), the password
//	                              read from the first line on stdin
//
// It needs MERON_SERVER_DATA (and MERON_SERVER_MASTER_KEY where the key is
// kept apart) only.
func command(args []string, getenv func(string) string, stdin io.Reader, stdout io.Writer) error {
	usage := errors.New("usage: meron-server adduser <name> < password")
	if len(args) != 2 || args[0] != "adduser" {
		return usage
	}
	data := getenv("MERON_SERVER_DATA")
	if data == "" {
		return errors.New("MERON_SERVER_DATA is required")
	}
	keys, err := loadKeys(or(getenv("MERON_SERVER_MASTER_KEY"), filepath.Join(data, "master.key")))
	if err != nil {
		return fmt.Errorf("master key: %w", err)
	}
	line, err := bufio.NewReader(io.LimitReader(stdin, 4096)).ReadString('\n')
	if err != nil && !errors.Is(err, io.EOF) {
		return err
	}
	password := strings.TrimRight(line, "\r\n")
	if password == "" {
		return errors.New("give the password on stdin")
	}
	user, err := newUsers(data, keys).createLocal(args[1], password)
	if err != nil {
		return err
	}
	_, err = fmt.Fprintf(stdout, "created %s (%s)\n", normalizeUserName(args[1]), user.ID)
	return err
}
