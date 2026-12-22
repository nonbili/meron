//go:build linux

package main

import (
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/netip"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"
)

// brokerClient is a worker's end, as the core uses it.
type brokerClient struct {
	t    *testing.T
	conn *net.UnixConn
}

func newBrokerClient(t *testing.T, guard *netGuard) *brokerClient {
	t.Helper()
	ours, theirs, err := brokerPair()
	if err != nil {
		t.Fatal(err)
	}
	go serveBroker(ours, guard)
	conn, err := net.FileConn(theirs)
	_ = theirs.Close()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close() })
	_ = conn.SetDeadline(time.Now().Add(20 * time.Second))
	return &brokerClient{t, conn.(*net.UnixConn)}
}

func (c *brokerClient) ask(request brokerRequest) (answer brokerAnswer, made net.Conn) {
	c.t.Helper()
	packet, _ := json.Marshal(request)
	if _, err := c.conn.Write(packet); err != nil {
		c.t.Fatal(err)
	}
	data, control := make([]byte, 64<<10), make([]byte, 64)
	n, controlled, _, _, err := c.conn.ReadMsgUnix(data, control)
	if err != nil {
		c.t.Fatal(err)
	}
	if err := json.Unmarshal(data[:n], &answer); err != nil || answer.ID != request.ID {
		c.t.Fatalf("answer to %d: %s %v", request.ID, data[:n], err)
	}
	if controlled == 0 {
		return answer, nil
	}
	messages, err := syscall.ParseSocketControlMessage(control[:controlled])
	if err != nil {
		c.t.Fatal(err)
	}
	fds, err := syscall.ParseUnixRights(&messages[0])
	if err != nil {
		c.t.Fatal(err)
	}
	file := os.NewFile(uintptr(fds[0]), "made")
	defer func() { _ = file.Close() }()
	if made, err = net.FileConn(file); err != nil {
		c.t.Fatal(err)
	}
	return answer, made
}

func listen(t *testing.T) (net.Listener, int) {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = listener.Close() })
	return listener, listener.Addr().(*net.TCPAddr).Port
}

// A worker gets a connection only where the gateway may make it one.
func TestBrokerConnectsWhereAllowed(t *testing.T) {
	listener, port := listen(t)
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			_, _ = io.WriteString(conn, "* OK\r\n")
			_ = conn.Close()
		}
	}()
	trusted := newNetGuard(Config{IMAP: Endpoint{Host: "localhost", Port: port}})
	client := newBrokerClient(t, trusted)
	_, made := client.ask(brokerRequest{ID: 1, Op: "connect", Host: "localhost", Port: port})
	if made == nil {
		t.Fatal("no connection to the configured server")
	}
	greeting, err := io.ReadAll(made)
	_ = made.Close()
	if err != nil || string(greeting) != "* OK\r\n" {
		t.Fatalf("%q %v", greeting, err)
	}
	for _, request := range []brokerRequest{
		// The same server by another name, and another port of its host.
		{Op: "connect", Host: "127.0.0.1", Port: port},
		{Op: "connect", Host: "localhost", Port: port - 1},
		{Op: "connect", Host: "169.254.169.254", Port: 80},
		{Op: "connect", Host: "::ffff:127.0.0.1", Port: port},
		{Op: "connect", Host: "64:ff9b::7f00:1", Port: port},
		{Op: "connect", Host: "0.0.0.0", Port: port},
	} {
		request.ID = 7
		answer, made := client.ask(request)
		if made != nil || answer.Kind != "private" {
			t.Errorf("%s:%d: %+v", request.Host, request.Port, answer)
		}
	}
	for _, request := range []brokerRequest{
		// "0" is this machine to some resolvers, no name to others.
		{Op: "connect", Host: "0", Port: port},
		{Op: "connect", Port: port}, {Op: "connect", Host: "localhost"},
		{Op: "listen", Host: "localhost", Port: port}, {Op: "dns", Type: "A", Name: "localhost."},
	} {
		if answer, made := client.ask(request); made != nil || answer.Error == "" {
			t.Errorf("%+v: %+v", request, answer)
		}
	}
	// Where private hosts are allowed, a refusal is the server's.
	free, _ := net.Listen("tcp", "127.0.0.1:0")
	closed := free.Addr().(*net.TCPAddr).Port
	_ = free.Close()
	client = newBrokerClient(t, &netGuard{allowPrivate: true})
	if answer, _ := client.ask(brokerRequest{Op: "connect", Host: "127.0.0.1", Port: closed}); answer.Kind != "refused" {
		t.Errorf("closed port: %+v", answer)
	}
}

// A worker that reads no answers gets no more, and holds nothing here.
func TestBrokerGivesUpOnADeafWorker(t *testing.T) {
	ours, theirs, err := brokerPair()
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = theirs.Close() }()
	answers := &brokerAnswers{conn: ours, timeout: 100 * time.Millisecond}
	done := make(chan struct{})
	go func() {
		defer close(done)
		for range 100_000 {
			answers.send(brokerAnswer{Error: strings.Repeat("x", 1000)}, nil)
		}
	}()
	select {
	case <-done:
	case <-time.After(20 * time.Second):
		t.Fatal("still sending")
	}
	if _, err := ours.Write([]byte("{}")); !errors.Is(err, net.ErrClosed) {
		t.Errorf("still open: %v", err)
	}
}

func TestBrokerNamesTheCoresErrors(t *testing.T) {
	for _, c := range []struct {
		err  error
		kind string
	}{
		{&net.OpError{Err: &net.DNSError{IsNotFound: true}}, "dns"},
		{&net.OpError{Err: &net.DNSError{IsTimeout: true}}, "timeout"},
		{&net.OpError{Err: os.NewSyscallError("connect", syscall.EHOSTUNREACH)}, "unreachable"},
		{errors.New("other"), ""},
	} {
		if kind := brokerErrorKind(c.err); kind != c.kind {
			t.Errorf("%v: %q", c.err, kind)
		}
	}
}

func TestPrivateAddressesInOtherClothes(t *testing.T) {
	for addr, private := range map[string]bool{
		"198.18.0.1": true, "240.0.0.1": true, "192.0.0.1": true, "::7f00:1": true, "2002:7f00:1::": true,
		"64:ff9b::a00:1": true, "64:ff9b:1::1": true, "fe80::1%eth0": true,
		"64:ff9b::5db8:d822": false, "2606:4700::1111": false, "93.184.216.34": false,
	} {
		if got := privateAddr(netip.MustParseAddr(addr)); got != private {
			t.Errorf("%s: private %v", addr, got)
		}
	}
}

// Real workers: they have the limits and the sandbox, reach the mail server
// through the gateway, and none without it.
func TestWorkersAreLimited(t *testing.T) {
	core := coreBinary(t)
	g := newGateway(t, core, func(cfg *Config) {
		cfg.WorkerMemory = 512 << 20
		cfg.RequireWorkerSandbox = true
		cfg.WorkerIdle = time.Minute
	})
	if err := checkSandbox(g.cfg); err != nil {
		t.Skipf("no sandbox here: %v", err)
	}
	client := g.client()
	g.signIn(client, "user1@mail.localhost", "user1password")
	g.call(client, "account.list", nil)
	g.pool.mu.Lock()
	var pid int
	for _, w := range g.pool.live {
		w.mu.Lock()
		pid = w.process.Pid
		w.mu.Unlock()
	}
	g.pool.mu.Unlock()
	if pid == 0 {
		t.Fatal("no worker")
	}
	stat, err := os.ReadFile(filepath.Join("/proc", strconv.Itoa(pid), "stat"))
	if err != nil {
		t.Fatal(err)
	}
	// After the name in parentheses: nice is the 19th field of all.
	fields := strings.Fields(string(stat[strings.LastIndexByte(string(stat), ')')+1:]))
	if fields[16] != "10" {
		t.Errorf("nice %s", fields[16])
	}
	if score, err := os.ReadFile(filepath.Join("/proc", strconv.Itoa(pid), "oom_score_adj")); err != nil || strings.TrimSpace(string(score)) != "500" {
		t.Errorf("oom_score_adj %q %v", score, err)
	}
	status, err := os.ReadFile(filepath.Join("/proc", strconv.Itoa(pid), "status"))
	if err != nil || !strings.Contains(string(status), "Seccomp:\t2\n") {
		t.Errorf("no filter: %v", err)
	}
	// prlimit(1), as /proc/<pid>/limits is the not-dumpable worker's own.
	out, err := exec.Command("prlimit", "--pid", strconv.Itoa(pid), "--data", "--output", "HARD", "--noheadings", "--raw").Output()
	if !errors.Is(err, exec.ErrNotFound) && strings.TrimSpace(string(out)) != strconv.Itoa(512<<20) {
		t.Errorf("memory limit %q %v", out, err)
	}
}

// A sandbox that can't be had stops the gateway where it is required.
func TestRequiredSandboxIsChecked(t *testing.T) {
	core := filepath.Join(t.TempDir(), "core")
	if err := os.WriteFile(core, []byte("#!/bin/sh\necho no Landlock here >&2\nexit 1\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	cfg := Config{Core: core, Cache: t.TempDir(), Data: t.TempDir()}
	if err := checkSandbox(cfg); err != nil {
		t.Errorf("not required: %v", err)
	}
	cfg.RequireWorkerSandbox = true
	if err := checkSandbox(cfg); err == nil || !strings.Contains(err.Error(), "no Landlock here") {
		t.Errorf("required: %v", err)
	}
	cfg.Core = "/bin/true"
	if err := checkSandbox(cfg); err == nil || !strings.Contains(err.Error(), "older") {
		t.Errorf("an older core: %v", err)
	}
}
