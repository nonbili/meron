package main

import (
	"bufio"
	"context"
	"crypto/tls"
	"errors"
	"fmt"
	"net"
	"strings"
	"time"
)

// errBadCredentials is the mail server turning the user's password down, as
// opposed to the server being unreachable.
var errBadCredentials = errors.New("wrong email or password")

// checkIMAPLogin signs in to the mail server as the user and out again: how
// the gateway checks a password it never stores.
func checkIMAPLogin(ctx context.Context, server Endpoint, user, password string) error {
	if strings.ContainsAny(user+password, "\r\n\x00") {
		return errBadCredentials
	}
	ctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	dialer := &net.Dialer{}
	conn, err := dialer.DialContext(ctx, "tcp", server.Addr())
	if err != nil {
		return fmt.Errorf("mail server unreachable: %w", err)
	}
	defer func() { _ = conn.Close() }()
	if deadline, ok := ctx.Deadline(); ok {
		_ = conn.SetDeadline(deadline)
	}
	if server.Security == "tls" {
		conn = tls.Client(conn, &tls.Config{ServerName: server.Host})
	}
	session := &imapSession{conn: conn, reader: bufio.NewReader(conn)}
	if _, err := session.line(); err != nil { // greeting
		return err
	}
	if server.Security == "starttls" {
		if err := session.command("STARTTLS"); err != nil {
			return err
		}
		conn = tls.Client(conn, &tls.Config{ServerName: server.Host})
		session = &imapSession{conn: conn, reader: bufio.NewReader(conn), tag: session.tag}
	}
	// Synchronizing literals: any byte a password can hold, without quoting.
	if err := session.login(user, password); err != nil {
		return err
	}
	_ = session.command("LOGOUT")
	return nil
}

type imapSession struct {
	conn   net.Conn
	reader *bufio.Reader
	tag    int
}

func (s *imapSession) line() (string, error) {
	line, err := s.reader.ReadString('\n')
	if err != nil {
		return "", fmt.Errorf("mail server: %w", err)
	}
	return strings.TrimRight(line, "\r\n"), nil
}

func (s *imapSession) nextTag() string {
	s.tag++
	return fmt.Sprintf("m%d", s.tag)
}

// finish reads up to the tagged reply for tag and reports whether it was OK.
func (s *imapSession) finish(tag string) (ok bool, err error) {
	for {
		line, err := s.line()
		if err != nil {
			return false, err
		}
		if rest, found := strings.CutPrefix(line, tag+" "); found {
			return strings.HasPrefix(strings.ToUpper(rest), "OK"), nil
		}
	}
}

func (s *imapSession) command(command string) error {
	tag := s.nextTag()
	if _, err := fmt.Fprintf(s.conn, "%s %s\r\n", tag, command); err != nil {
		return err
	}
	ok, err := s.finish(tag)
	if err != nil {
		return err
	}
	if !ok {
		return fmt.Errorf("mail server refused %s", command)
	}
	return nil
}

func (s *imapSession) login(user, password string) error {
	tag := s.nextTag()
	if _, err := fmt.Fprintf(s.conn, "%s LOGIN {%d}\r\n", tag, len(user)); err != nil {
		return err
	}
	if err := s.continuation(); err != nil {
		return err
	}
	if _, err := fmt.Fprintf(s.conn, "%s {%d}\r\n", user, len(password)); err != nil {
		return err
	}
	if err := s.continuation(); err != nil {
		return err
	}
	if _, err := fmt.Fprintf(s.conn, "%s\r\n", password); err != nil {
		return err
	}
	ok, err := s.finish(tag)
	if err != nil {
		return err
	}
	if !ok {
		return errBadCredentials
	}
	return nil
}

// continuation waits for the server's go-ahead to send a literal.
func (s *imapSession) continuation() error {
	line, err := s.line()
	if err != nil {
		return err
	}
	if !strings.HasPrefix(line, "+") {
		// A tagged NO here turns the login down before the password is sent.
		return errBadCredentials
	}
	return nil
}
