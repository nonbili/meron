// Command meron-server serves Meron's web app to many users: it signs each in
// against the configured IMAP server and runs their requests in a short-lived
// meron-core worker of their own.
package main

import (
	"context"
	"errors"
	"log"
	"net/http"
	"os"
	"os/signal"
	"syscall"
	"time"
)

// sessionIdle signs a browser out after this long without a request.
const sessionIdle = 12 * time.Hour

func main() {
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
	events := newHub()
	pool := newPool(cfg, keys, events)
	pool.accounts = users.accountsOf
	gateway := newServer(cfg, sessions, users, pool, events)
	gateway.watchers.accounts = users.accountsOf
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
				sweepCache(cfg.Cache, func(user string) bool {
					return sessions.active(user) || pool.running(user)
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
