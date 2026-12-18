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
	"path/filepath"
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
	keys, err := loadKeys(filepath.Join(cfg.Data, "master.key"))
	if err != nil {
		log.Fatalf("master key: %v", err)
	}
	users := newUsers(cfg.Data, keys)
	sessions := newSessions(sessionIdle, newSessionStore(cfg.Data, keys), func(email, user string) (*User, error) {
		return users.find(cfg, email, user)
	})
	sessions.sweep()
	events := newHub()
	pool := newPool(cfg, keys, events)
	server := &http.Server{
		Addr:              cfg.Listen,
		Handler:           newServer(cfg, sessions, users, pool, events).routes(),
		ReadHeaderTimeout: 10 * time.Second,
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
		pool.Close(shutdown)
	}()
	log.Printf("meron-server listening on %s", cfg.Listen)
	if err := server.ListenAndServe(); !errors.Is(err, http.ErrServerClosed) {
		log.Fatal(err)
	}
	<-done
}
