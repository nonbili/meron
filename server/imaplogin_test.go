package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"net"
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
