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
func checkIMAPLogin(ctx context.Context, guard *netGuard, server Endpoint, user, password string) error {
	ctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	session, err := dialIMAP(ctx, guard, server, user, password)
	if err != nil {
		return err
	}
	defer func() { _ = session.conn.Close() }()
	_ = session.command("LOGOUT")
	return nil
}

// dialIMAP connects to server, as guard allows, and signs in as user. The
// connection's deadline is ctx's, if it has one; the caller closes the
// connection.
func dialIMAP(ctx context.Context, guard *netGuard, server Endpoint, user, password string) (*imapSession, error) {
	if strings.ContainsAny(user+password, "\r\n\x00") {
		return nil, errBadCredentials
	}
	conn, err := guard.dialer(server).DialContext(ctx, "tcp", server.Addr())
	if errors.Is(err, errPrivateHost) {
		return nil, err
	}
	if err != nil {
		return nil, fmt.Errorf("mail server unreachable: %w", err)
	}
	ok := false
	defer func() {
		if !ok {
			_ = conn.Close()
		}
	}()
	if deadline, has := ctx.Deadline(); has {
		_ = conn.SetDeadline(deadline)
	}
	// Closing the connection is how a cancelled sign-in stops reading: the
	// TCP connection, which TLS below wraps without changing.
	tcp := conn
	stop := context.AfterFunc(ctx, func() { _ = tcp.Close() })
	defer stop()
	if server.Security == "tls" {
		conn = tls.Client(conn, tlsConfig(server))
	}
	session := &imapSession{conn: conn, reader: bufio.NewReader(conn)}
	if _, err := session.line(); err != nil { // greeting
		return nil, err
	}
	if server.Security == "starttls" {
		if err := session.command("STARTTLS"); err != nil {
			return nil, err
		}
		conn = tls.Client(conn, tlsConfig(server))
		session = &imapSession{conn: conn, reader: bufio.NewReader(conn), tag: session.tag}
	}
	// Synchronizing literals: any byte a password can hold, without quoting.
	if err := session.login(user, password); err != nil {
		return nil, err
	}
	ok = true
	return session, nil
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

// commandLines sends command and returns the untagged lines it got back.
func (s *imapSession) commandLines(command string) ([]string, error) {
	tag := s.nextTag()
	if _, err := fmt.Fprintf(s.conn, "%s %s\r\n", tag, command); err != nil {
		return nil, err
	}
	var untagged []string
	for {
		line, err := s.line()
		if err != nil {
			return nil, err
		}
		if rest, found := strings.CutPrefix(line, tag+" "); found {
			if !strings.HasPrefix(strings.ToUpper(rest), "OK") {
				return nil, fmt.Errorf("mail server refused %s", command)
			}
			return untagged, nil
		}
		if strings.HasPrefix(line, "* ") {
			untagged = append(untagged, line)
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
	if err := s.continuation(tag); err != nil {
		return err
	}
	if _, err := fmt.Fprintf(s.conn, "%s {%d}\r\n", user, len(password)); err != nil {
		return err
	}
	if err := s.continuation(tag); err != nil {
		return err
	}
	if _, err := fmt.Fprintf(s.conn, "%s\r\n", password); err != nil {
		return err
	}
	for {
		line, err := s.line()
		if err != nil {
			return err
		}
		rest, found := strings.CutPrefix(line, tag+" ")
		if !found {
			continue
		}
		if strings.HasPrefix(strings.ToUpper(rest), "OK") {
			return nil
		}
		return loginRefusal(rest)
	}
}

// loginRefusal is the error for a sign-in the server turned down with rest
// (what follows the tag). A server that is busy or limits sign-ins says so
// (RFC 5530): that is no verdict on the password, and signs no session out.
func loginRefusal(rest string) error {
	upper := strings.ToUpper(rest)
	for _, code := range []string{"[UNAVAILABLE]", "[INUSE]", "[LIMIT]", "[SERVERBUG]"} {
		if strings.Contains(upper, code) {
			return fmt.Errorf("mail server can't sign in now: %s", rest)
		}
	}
	return errBadCredentials
}

// continuation waits for the server's go-ahead to send a literal of the
// LOGIN tagged tag, passing over untagged lines.
func (s *imapSession) continuation(tag string) error {
	for {
		line, err := s.line()
		if err != nil {
			return err
		}
		switch {
		case strings.HasPrefix(line, "+"):
			return nil
		case strings.HasPrefix(line, "* BYE"):
			return fmt.Errorf("mail server closed the connection: %s", line)
		case strings.HasPrefix(line, "* "):
			continue
		}
		if rest, found := strings.CutPrefix(line, tag+" "); found {
			// Turned down before the password was sent.
			return loginRefusal(rest)
		}
		return fmt.Errorf("mail server: unexpected %q", line)
	}
}
