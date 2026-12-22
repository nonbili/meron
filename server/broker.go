package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"sync"
	"syscall"
	"time"
)

// The gateway makes its workers' connections (meron-core/src/net_broker.rs):
// a worker's sandbox lets it open no socket, so one taken over by a crafted
// message reaches only what the gateway connects it to, mail servers and web
// sites on public addresses (netGuard), never the gateway's own network. A
// worker asks over a socket pair it is started with, and gets the connected
// socket itself: its traffic doesn't pass through the gateway.
const (
	// brokerFD is the worker's end: the first of exec.Cmd.ExtraFiles.
	brokerFD = 3
	// brokerTimeout bounds a connection or lookup: the core's own bound on a
	// connection (TCP_CONNECT_TIMEOUT in meron-core/src/imap/connect.rs).
	brokerTimeout = 20 * time.Second
	// maxBrokered bounds how many of them a worker may have under way.
	maxBrokered = 128
	// maxBrokerRecords bounds the records of a DNS answer, and maxBrokerText
	// the bytes of its TXT ones: as JSON, up to six times as many, they fit the
	// 64 KiB the core reads.
	maxBrokerRecords = 50
	maxBrokerText    = 8 << 10
)

type brokerRequest struct {
	ID   uint64 `json:"id"`
	Op   string `json:"op"`
	Host string `json:"host"`
	Port int    `json:"port"`
	Name string `json:"name"`
	Type string `json:"type"`
}

type brokerAnswer struct {
	ID    uint64 `json:"id"`
	Error string `json:"error,omitempty"`
	// Kind tells the core which of its own errors this is.
	Kind    string         `json:"kind,omitempty"`
	Records []brokerRecord `json:"records,omitempty"`
}

type brokerRecord struct {
	Priority uint16 `json:"priority,omitempty"`
	Weight   uint16 `json:"weight,omitempty"`
	Port     uint16 `json:"port,omitempty"`
	Target   string `json:"target,omitempty"`
	Text     string `json:"text,omitempty"`
}

// serveBroker answers a worker's requests on conn, its end of the pair, until
// the worker exits or conn is closed.
func serveBroker(conn *net.UnixConn, guard *netGuard) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	defer func() { _ = conn.Close() }()
	answers := &brokerAnswers{conn: conn, timeout: brokerTimeout}
	busy := make(chan struct{}, maxBrokered)
	packet := make([]byte, 4<<10)
	for {
		n, err := conn.Read(packet)
		if err != nil || n == 0 {
			return
		}
		var request brokerRequest
		if json.Unmarshal(packet[:n], &request) != nil {
			continue
		}
		select {
		case busy <- struct{}{}:
		default:
			answers.send(brokerAnswer{ID: request.ID, Error: "too many connections at once"}, nil)
			continue
		}
		go func() {
			defer func() { <-busy }()
			ctx, cancel := context.WithTimeout(ctx, brokerTimeout)
			defer cancel()
			answer := brokerAnswer{ID: request.ID}
			switch request.Op {
			case "connect":
				made, err := brokerDial(ctx, guard, request.Host, request.Port)
				if err == nil {
					defer func() { _ = made.Close() }()
					answers.send(answer, made)
					return
				}
				answer.Error, answer.Kind = err.Error(), brokerErrorKind(err)
			case "dns":
				records, err := brokerLookup(ctx, request.Type, request.Name)
				if err != nil {
					answer.Error, answer.Kind = err.Error(), "dns"
				}
				answer.Records = records[:min(len(records), maxBrokerRecords)]
			default:
				answer.Error = fmt.Sprintf("unknown request %q", request.Op)
			}
			answers.send(answer, nil)
		}()
	}
}

func brokerDial(ctx context.Context, guard *netGuard, host string, port int) (net.Conn, error) {
	// Without a host, Go would dial this machine.
	if host == "" || port < 1 || port > 65535 {
		return nil, fmt.Errorf("no server %q port %d", host, port)
	}
	server := Endpoint{Host: host, Port: port}
	dialer := guard.dialer(server)
	// As the core's own connections are.
	dialer.KeepAlive = -1
	return dialer.DialContext(ctx, "tcp", server.Addr())
}

func brokerErrorKind(err error) string {
	var dns *net.DNSError
	var timeout net.Error
	switch {
	case errors.Is(err, errPrivateHost):
		return "private"
	case errors.As(err, &timeout) && timeout.Timeout():
		return "timeout"
	case errors.As(err, &dns):
		return "dns"
	case errors.Is(err, syscall.ECONNREFUSED):
		return "refused"
	case errors.Is(err, syscall.ENETUNREACH), errors.Is(err, syscall.EHOSTUNREACH):
		return "unreachable"
	}
	return ""
}

func brokerLookup(ctx context.Context, kind, name string) (records []brokerRecord, err error) {
	switch kind {
	case "MX":
		found, err := net.DefaultResolver.LookupMX(ctx, name)
		for _, mx := range found {
			records = append(records, brokerRecord{Priority: mx.Pref, Target: mx.Host})
		}
		if len(records) == 0 {
			return nil, err
		}
	case "SRV":
		_, found, err := net.DefaultResolver.LookupSRV(ctx, "", "", name)
		for _, srv := range found {
			records = append(records, brokerRecord{Priority: srv.Priority, Weight: srv.Weight, Port: srv.Port, Target: srv.Target})
		}
		if len(records) == 0 {
			return nil, err
		}
	case "TXT":
		found, err := net.DefaultResolver.LookupTXT(ctx, name)
		if err != nil {
			return nil, err
		}
		room := maxBrokerText
		for _, text := range found {
			if len(text) <= min(255, room) {
				room -= len(text)
				records = append(records, brokerRecord{Text: text})
			}
		}
	default:
		return nil, fmt.Errorf("no lookup of %q records", kind)
	}
	return records, nil
}

// brokerAnswers sends a worker its answers, one at a time.
type brokerAnswers struct {
	mu   sync.Mutex
	conn *net.UnixConn
	// timeout is how long the worker may leave one unread, with no room for it.
	timeout time.Duration
}

// send sends answer, with a copy of made, a connection, attached if there is
// one. A worker that reads no answers mustn't keep them, and their
// connections, waiting here: it gets no more.
func (a *brokerAnswers) send(answer brokerAnswer, made net.Conn) {
	packet, err := json.Marshal(answer)
	if err != nil {
		return
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	_ = a.conn.SetWriteDeadline(time.Now().Add(a.timeout))
	if made == nil {
		_, _, err = a.conn.WriteMsgUnix(packet, nil, nil)
	} else {
		var raw syscall.RawConn
		if raw, err = made.(syscall.Conn).SyscallConn(); err != nil {
			return
		}
		// Not made.File(): its copy may change the connection to blocking.
		controlErr := raw.Control(func(fd uintptr) {
			_, _, err = a.conn.WriteMsgUnix(packet, syscall.UnixRights(int(fd)), nil)
		})
		if controlErr != nil {
			return
		}
	}
	if err != nil {
		// Ends serveBroker, and so the rest under way.
		_ = a.conn.Close()
	}
}

// brokerPair makes the two ends of a worker's pair: the gateway's, and the
// file its worker is started with, which the gateway closes once it is.
func brokerPair() (*net.UnixConn, *os.File, error) {
	ours, theirs, err := brokerSockets()
	if err != nil {
		return nil, nil, fmt.Errorf("worker's connections: %w", err)
	}
	child := os.NewFile(uintptr(theirs), "worker-net")
	file := os.NewFile(uintptr(ours), "gateway-net")
	conn, err := net.FileConn(file)
	_ = file.Close()
	if err != nil {
		_ = child.Close()
		return nil, nil, fmt.Errorf("worker's connections: %w", err)
	}
	return conn.(*net.UnixConn), child, nil
}
