package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"runtime"
	"strings"
	"testing"
)

// fakeIMAP accepts one login: user with password. It reads quoted strings
// the way a server does, so a password holding quotes or spaces still
// matches, and answers literals with BAD, as some servers do.
func fakeIMAP(t *testing.T, user, password string) Endpoint {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = listener.Close() })
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			go serveFakeIMAP(conn, user, password)
		}
	}()
	addr := listener.Addr().(*net.TCPAddr)
	return Endpoint{Host: "127.0.0.1", Port: addr.Port, Security: "none"}
}

func serveFakeIMAP(conn net.Conn, user, password string) {
	defer func() { _ = conn.Close() }()
	reader := bufio.NewReader(conn)
	_, _ = fmt.Fprint(conn, "* OK fake ready\r\n")
	for {
		line, err := reader.ReadString('\n')
		if err != nil {
			return
		}
		line = strings.TrimRight(line, "\r\n")
		tag, command, _ := strings.Cut(line, " ")
		switch {
		case strings.HasPrefix(command, "LOGIN "):
			gotUser, gotPassword, ok := loginArgs(strings.TrimPrefix(command, "LOGIN "))
			switch {
			case !ok:
				_, _ = fmt.Fprintf(conn, "%s BAD LOGIN bad parameter\r\n", tag)
			case gotUser == user && gotPassword == password:
				_, _ = fmt.Fprintf(conn, "%s OK logged in\r\n", tag)
			default:
				_, _ = fmt.Fprintf(conn, "%s NO [AUTHENTICATIONFAILED] nope\r\n", tag)
			}
		case command == "LOGOUT":
			_, _ = fmt.Fprintf(conn, "* BYE\r\n%s OK bye\r\n", tag)
			return
		default:
			_, _ = fmt.Fprintf(conn, "%s BAD unknown\r\n", tag)
		}
	}
}

// loginArgs reads LOGIN's two arguments as quoted strings, false for
// anything else (a literal, an atom).
func loginArgs(args string) (user, password string, ok bool) {
	var out []string
	for len(out) < 2 {
		if !strings.HasPrefix(args, `"`) {
			return "", "", false
		}
		var value strings.Builder
		i := 1
		for ; i < len(args) && args[i] != '"'; i++ {
			if args[i] == '\\' && i+1 < len(args) {
				i++
			}
			value.WriteByte(args[i])
		}
		if i >= len(args) {
			return "", "", false
		}
		out = append(out, value.String())
		args = strings.TrimPrefix(args[i+1:], " ")
	}
	return out[0], out[1], args == ""
}

func TestIMAPLogin(t *testing.T) {
	const password = `pa "ss" {3}\ wörd`
	server := fakeIMAP(t, "user1@mail.localhost", password)
	ctx := context.Background()
	if err := checkIMAPLogin(ctx, nil, server, "user1@mail.localhost", password); err != nil {
		t.Fatalf("good password: %v", err)
	}
	if err := checkIMAPLogin(ctx, nil, server, "user1@mail.localhost", "wrong"); !errors.Is(err, errBadCredentials) {
		t.Fatalf("wrong password: %v", err)
	}
	if err := checkIMAPLogin(ctx, nil, server, "user1@mail.localhost", password+"\r\nm9 LOGOUT"); !errors.Is(err, errBadCredentials) {
		t.Fatalf("line break: %v", err)
	}
	closed := Endpoint{Host: "127.0.0.1", Port: 9, Security: "none"}
	if err := checkIMAPLogin(ctx, nil, closed, "user1@mail.localhost", password); err == nil || errors.Is(err, errBadCredentials) {
		t.Fatalf("unreachable server: %v", err)
	}
}

// A server busy or limiting sign-ins is no verdict on the password.
func TestLoginRefusalTellsTemporaryFromWrong(t *testing.T) {
	for rest, wrong := range map[string]bool{
		"NO [AUTHENTICATIONFAILED] Authentication failed.": true,
		"NO Login failed":                         true,
		"NO [UNAVAILABLE] Temporary failure":      false,
		"NO [LIMIT] Too many connections":         false,
		"no [inuse] mailbox locked":               false,
		"NO [SERVERBUG] Internal error occurred.": false,
		"BAD LOGIN bad parameter":                 false,
	} {
		if got := errors.Is(loginRefusal(rest), errBadCredentials); got != wrong {
			t.Errorf("%q: wrong password = %v", rest, got)
		}
	}
}

// repeatReader gives its text again and again, count bytes of it in all.
type repeatReader struct {
	text  string
	count int
	at    int
}

func (r *repeatReader) Read(p []byte) (int, error) {
	n := 0
	for n < len(p) && r.at < r.count {
		p[n] = r.text[r.at%len(r.text)]
		n++
		r.at++
	}
	if n == 0 {
		return 0, io.EOF
	}
	return n, nil
}

// A server that never ends its line, or its reply, is given up on early: what
// it sends stays out of the gateway's memory.
func TestIMAPAnswersAreBounded(t *testing.T) {
	client, server := net.Pipe()
	defer func() { _, _ = client.Close(), server.Close() }()
	go func() { _, _ = io.Copy(io.Discard, server) }()
	for name, text := range map[string]string{"an endless line": "A", "endless lines": "* X\r\n"} {
		sent := &repeatReader{text: text, count: 64 << 20}
		session := &imapSession{conn: client, reader: bufio.NewReader(sent)}
		if _, err := session.commandLines("CAPABILITY"); !errors.Is(err, errIMAPTooLong) {
			t.Errorf("%s: %v", name, err)
		}
		if sent.at > 2*maxIMAPReply {
			t.Errorf("%s: read %d bytes of it", name, sent.at)
		}
	}
	// Longer than the reader's buffer, a line within bounds comes whole.
	long := "* CAPABILITY " + strings.Repeat("X", 20<<10)
	session := &imapSession{reader: bufio.NewReader(strings.NewReader(long + "\r\n"))}
	if line, err := session.line(); err != nil || line != long {
		t.Fatalf("a long line: %d bytes, %v", len(line), err)
	}
	if err := loginRefusal("NO " + long); len(err.Error()) > 2*maxRefusal {
		t.Fatalf("a refusal of %d bytes kept", len(err.Error()))
	}
}

// What is trimmed off a line isn't kept in memory with it: lines of mostly
// line breaks would else hold far more than they count for.
func TestIMAPLinesKeepNoPadding(t *testing.T) {
	client, server := net.Pipe()
	defer func() { _, _ = client.Close(), server.Close() }()
	go func() { _, _ = io.Copy(io.Discard, server) }()
	const lines = 1000
	text := strings.Repeat("* X"+strings.Repeat("\r", 32<<10)+"\n", lines) + "m1 OK\r\n"
	session := &imapSession{conn: client, reader: bufio.NewReader(strings.NewReader(text))}
	var before, after runtime.MemStats
	runtime.GC()
	runtime.ReadMemStats(&before)
	got, err := session.commandLines("CAPABILITY")
	runtime.GC()
	runtime.ReadMemStats(&after)
	if err != nil || len(got) != lines || got[0] != "* X" {
		t.Fatalf("%d lines, %v", len(got), err)
	}
	if held := int64(after.HeapAlloc) - int64(before.HeapAlloc); held > 4<<20 {
		t.Fatalf("%d bytes held for %d short lines", held, lines)
	}
	runtime.KeepAlive(got)
	runtime.KeepAlive(text)
}
