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
	if len(os.Args) > 1 {
		if err := command(os.Args[1:], os.Getenv, os.Stdin, os.Stdout); err != nil {
			log.Fatal(err)
		}
		return
	}
	log.Printf("meron-server %s", buildVersion())
	cfg, err := configFromEnv(os.Getenv)
	if err != nil {
		log.Fatal(err)
	}
	// Held while the gateway runs: the administrator's commands that change
	// what it holds in memory (passwd, deluser) refuse to run beside it.
	unlock, err := lockData(cfg.Data, false)
	if err != nil {
		log.Fatal(err)
	}
	defer unlock()
	if err := openFormat(cfg.Data); err != nil {
		log.Fatal(err)
	}
	if warning := plainHTTPWarning(cfg); warning != "" {
		log.Print(warning)
	}
	keys, err := openKeys(cfg.Data, cfg.MasterKey)
	if err != nil {
		log.Fatalf("master key: %v", err)
	}
	cache, err := prepareCache(cfg)
	if err != nil {
		log.Fatal(err)
	}
	defer removeCache(cfg, cache)
	cfg.Cache = cache
	if _, err := privatePaths(cfg); err != nil {
		removeCache(cfg, cache)
		log.Fatal(err)
	}
	if err := checkSandbox(cfg); err != nil {
		removeCache(cfg, cache)
		log.Fatal(err)
	}
	maxOutgoing, maxAllOutgoing = cfg.MediaCap, cfg.CacheCap/2
	users := newUsers(cfg.Data, keys)
	users.maxMailboxes = cfg.MaxMailboxes
	sessions := newSessions(sessionIdle, newSessionStore(cfg.Data, keys), func(email, user string) (*User, error) {
		return users.find(cfg, email, user)
	})
	sessions.credentials = func(user, password string) Credentials { return users.credentials(user, password) }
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
	gateway.enableMCP(keys)
	sweepMCP := func() {
		if gateway.mcp != nil {
			gateway.mcp.sessions.sweep()
			gateway.sweepUploads()
		}
	}
	sweepMCP()
	if err := gateway.enableBackground(keys); err != nil {
		log.Fatal(err)
	}
	// Once the pushes are loaded: the browsers registered for them stay
	// signed in however long unused.
	sessions.sweep()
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
				sweepMCP()
				gateway.prunePushes()
				sweepCache(cfg.Cache, func(user string) bool {
					return sessions.active(user) || devices.active(user) || gateway.mcp != nil && gateway.mcp.sessions.active(user) || pool.running(user) || gateway.chats.running(user)
				})
			}
		}
	}()
	go func() {
		ticker := time.NewTicker(cacheCheck)
		defer ticker.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-ticker.C:
				limitCache(cfg.Cache, cfg.CacheCap, cfg.MediaCap, pool.overfull)
			}
		}
	}()
	go gateway.runOutbox(ctx)
	go gateway.runReminders(ctx)
	go gateway.runFeeds(ctx)
	if gateway.chats != nil {
		go gateway.chats.Run(ctx)
	}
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
		if gateway.chats != nil {
			gateway.chats.Close(shutdown)
		}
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
