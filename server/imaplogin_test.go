package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"strings"
	"testing"
)

// fakeIMAP accepts one login: user with password. It reads the literals the
// way a server does, so a password holding quotes or spaces still matches.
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
	literal := func(line string) (string, bool) {
		var n int
		open := strings.LastIndex(line, "{")
		if open < 0 || !strings.HasSuffix(line, "}") {
			return "", false
		}
		if _, err := fmt.Sscanf(line[open:], "{%d}", &n); err != nil {
			return "", false
		}
		_, _ = fmt.Fprint(conn, "+ go ahead\r\n")
		buf := make([]byte, n)
		if _, err := io.ReadFull(reader, buf); err != nil {
			return "", false
		}
		return string(buf), true
	}
	for {
		line, err := reader.ReadString('\n')
		if err != nil {
			return
		}
		line = strings.TrimRight(line, "\r\n")
		tag, command, _ := strings.Cut(line, " ")
		switch {
		case strings.HasPrefix(command, "LOGIN "):
			gotUser, ok := literal(line)
			if !ok {
				return
			}
			rest, _ := reader.ReadString('\n')
			rest = strings.TrimRight(rest, "\r\n")
			gotPassword, ok := literal(rest)
			if !ok {
				return
			}
			_, _ = reader.ReadString('\n')
			if gotUser == user && gotPassword == password {
				_, _ = fmt.Fprintf(conn, "%s OK logged in\r\n", tag)
			} else {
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

func TestIMAPLogin(t *testing.T) {
	const password = `pa "ss" {3}\ word`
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
	} {
		if got := errors.Is(loginRefusal(rest), errBadCredentials); got != wrong {
			t.Errorf("%q: wrong password = %v", rest, got)
		}
	}
}
