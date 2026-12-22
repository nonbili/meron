package main

import (
	"bufio"
	"bytes"
	"context"
	"crypto/tls"
	"encoding/base64"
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
	session, err := dialIMAP(ctx, guard, server, user, imapSecret{password: password})
	if err != nil {
		return err
	}
	defer func() { _ = session.conn.Close() }()
	_ = session.command("LOGOUT")
	return nil
}

// imapSecret is what a mailbox signs in with: its password, or an OAuth
// access token (bearer), sent with XOAUTH2.
type imapSecret struct {
	password string
	bearer   string
}

// dialIMAP connects to server, as guard allows, and signs in as user. The
// connection's deadline is ctx's, if it has one; the caller closes the
// connection.
func dialIMAP(ctx context.Context, guard *netGuard, server Endpoint, user string, secret imapSecret) (*imapSession, error) {
	if strings.ContainsAny(user+secret.password+secret.bearer, "\r\n\x00\x01") {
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
	var login error
	if secret.bearer != "" {
		login = session.xoauth2(user, secret.bearer)
	} else {
		login = session.login(user, secret.password)
	}
	if login != nil {
		return nil, login
	}
	ok = true
	return session, nil
}

type imapSession struct {
	conn   net.Conn
	reader *bufio.Reader
	tag    int
}

const (
	// maxIMAPLine bounds one line of a mail server's, and maxIMAPReply the
	// lines kept of one command's reply: the server may be one a user named,
	// and this is the gateway's own memory, not a worker's. What the gateway
	// asks for (a sign-in, CAPABILITY, EXAMINE, IDLE) is answered in far less.
	maxIMAPLine  = 64 << 10
	maxIMAPReply = 1 << 20
	// maxRefusal bounds what is kept, for the log, of a server's refusal.
	maxRefusal = 200
)

var errIMAPTooLong = errors.New("the mail server's answer is too long")

func (s *imapSession) line() (string, error) {
	var line []byte
	for {
		part, err := s.reader.ReadSlice('\n')
		if len(line)+len(part) > maxIMAPLine {
			return "", errIMAPTooLong
		}
		line = append(line, part...)
		if err == nil {
			// Trimmed before it is made a string, which would else keep all
			// of the line in memory, and count for less (commandLines).
			return string(bytes.TrimRight(line, "\r\n")), nil
		}
		if !errors.Is(err, bufio.ErrBufferFull) {
			return "", fmt.Errorf("mail server: %w", err)
		}
	}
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
	size := 0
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
			// A string's own size too, so short lines count for what they take.
			if size += len(line) + 16; size > maxIMAPReply {
				return nil, errIMAPTooLong
			}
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
	// Quoted strings, as the core's IMAP client sends them: some servers
	// (mail.mailo.com) answer literals in LOGIN with BAD. dialIMAP has
	// refused line breaks and NUL, which no quoted string may hold.
	tag := s.nextTag()
	if _, err := fmt.Fprintf(s.conn, "%s LOGIN %s %s\r\n", tag, imapQuoted(user), imapQuoted(password)); err != nil {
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

// xoauth2 signs in as user with an OAuth access token (AUTHENTICATE
// XOAUTH2, its initial response in the command, as the core sends it).
func (s *imapSession) xoauth2(user, token string) error {
	response := base64.StdEncoding.EncodeToString([]byte("user=" + user + "\x01auth=Bearer " + token + "\x01\x01"))
	tag := s.nextTag()
	if _, err := fmt.Fprintf(s.conn, "%s AUTHENTICATE XOAUTH2 %s\r\n", tag, response); err != nil {
		return err
	}
	for {
		line, err := s.line()
		if err != nil {
			return err
		}
		if strings.HasPrefix(line, "+") {
			// A refusal's details (RFC 7628): answered with an empty line,
			// the server then says NO.
			if _, err := fmt.Fprint(s.conn, "\r\n"); err != nil {
				return err
			}
			continue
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
	if len(rest) > maxRefusal {
		rest = strings.ToValidUTF8(rest[:maxRefusal], "") + "…"
	}
	upper := strings.ToUpper(rest)
	// BAD is a command the server couldn't take, no word on the password.
	if strings.HasPrefix(upper, "BAD") {
		return fmt.Errorf("mail server didn't take the sign-in: %s", rest)
	}
	for _, code := range []string{"[UNAVAILABLE]", "[INUSE]", "[LIMIT]", "[SERVERBUG]"} {
		if strings.Contains(upper, code) {
			return fmt.Errorf("mail server can't sign in now: %s", rest)
		}
	}
	// The server's words stay with the error, for the log: they tell a
	// password turned down from one the server wants elsewhere (an app
	// password, a sign-in it disabled).
	return fmt.Errorf("%w: %s", errBadCredentials, rest)
}

// imapQuoted is value as an IMAP quoted string: backslash and double
// quote escaped, the rest as is.
func imapQuoted(value string) string {
	return `"` + strings.NewReplacer(`\`, `\\`, `"`, `\"`).Replace(value) + `"`
}
