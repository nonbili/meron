package main

import (
	"bufio"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"log"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"
)

// Chat, where the administrator offers it (MERON_SERVER_CHAT=on). A chat
// service only tells what is new to who is connected, so a user with chat
// accounts has a process of their own that stays (meron-core/src/sidecar/
// chat_worker.rs), across restarts and whether or not any session of theirs is
// around. It is apart from their mail worker: it takes none of the worker
// slots, and is given none of their mailboxes' secrets. What signs it in to
// their chats, and the keys to the encrypted ones, are in its store
// (users/<id>/core/chat), encrypted with a key derived from the master key: who
// has that and the data folder can read them.

const (
	// chatIdle is how long a chat process of a user without chat accounts
	// stays: they may be signing in to one.
	chatIdle = 10 * time.Minute
	// chatRetryMin and chatRetryMax bound the wait before one that ended by
	// itself is started again; one that ran for chatHealthy waits the least.
	chatRetryMin = 2 * time.Second
	chatRetryMax = 5 * time.Minute
	chatHealthy  = time.Minute
	// chatWriteTimeout is how long a chat process may take to read a request,
	// which it does at once unless it hangs.
	chatWriteTimeout = 30 * time.Second
	// chatFolder is the chat process's folder in the user's cache.
	chatFolder = "chat"
	// chatDownloadTimeout bounds getting an attachment from its service.
	chatDownloadTimeout = 10 * time.Minute
	// maxChatFiles bounds the files sent with one message.
	maxChatFiles = 50
)

// chatServices are those a user can add an account on: as chat_worker.rs has
// them, for a user without a process to ask.
var chatServices = []string{"matrix"}

// Chats runs the chat processes.
type Chats struct {
	cfg    Config
	keys   *Keys
	users  *Users
	events *Hub
	guard  *netGuard
	// onEvent sees each event of a user's process, in order; it must not wait.
	onEvent func(user, event string, detail json.RawMessage)
	// retryMin is chatRetryMin; shorter in tests.
	retryMin time.Duration
	// writeTimeout is chatWriteTimeout; shorter in tests.
	writeTimeout time.Duration

	mu     sync.Mutex
	live   map[string]*chatProcess
	waits  map[string]time.Duration
	closed bool
	all    sync.WaitGroup
}

type chatProcess struct {
	user string
	// ready closes once it takes requests, or failed to start (startErr).
	ready    chan struct{}
	startErr error
	exited   chan struct{}
	// writeMu keeps lines written to stdin whole; it is never held with mu.
	writeMu sync.Mutex

	mu      sync.Mutex
	stdin   io.WriteCloser
	process *os.Process
	nextID  uint64
	pending map[uint64]chan reply
	// used is when it last had a request.
	used time.Time
	// stopped marks one that was told to end, and restart one that another
	// is to follow.
	stopped, restart bool
}

func newChats(cfg Config, keys *Keys, users *Users, events *Hub) *Chats {
	return &Chats{
		cfg: cfg, keys: keys, users: users, events: events, guard: newNetGuard(cfg),
		retryMin: chatRetryMin, writeTimeout: chatWriteTimeout, live: map[string]*chatProcess{}, waits: map[string]time.Duration{},
	}
}

func chatAccountsDir(data, user string) string {
	return filepath.Join(workerHome(profileDir(data, user)), "chat")
}

// hasAccounts reports whether the user has a chat account, or is adding one.
func (c *Chats) hasAccounts(user string) bool {
	dir := chatAccountsDir(c.cfg.Data, user)
	accounts, _ := os.ReadDir(dir)
	return slices.ContainsFunc(accounts, func(account os.DirEntry) bool {
		_, err := os.Stat(filepath.Join(dir, account.Name(), "chat.db"))
		return err == nil
	})
}

// known reports whether there still is such a user: the administrator may have
// removed them, which happens in another process.
func (c *Chats) known(user string) bool {
	_, err := os.Stat(c.users.recordPath(user))
	return !errors.Is(err, fs.ErrNotExist)
}

// Run keeps a process for each user with chat accounts until ctx ends.
func (c *Chats) Run(ctx context.Context) {
	entries, err := os.ReadDir(filepath.Join(c.cfg.Data, "users"))
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		log.Printf("chat: %v", err)
	}
	for _, entry := range entries {
		if entry.IsDir() && c.known(entry.Name()) && c.hasAccounts(entry.Name()) {
			c.start(entry.Name())
		}
	}
	ticker := time.NewTicker(time.Minute)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			c.sweep(time.Now())
		}
	}
}

// sweep ends the processes nobody needs any more.
func (c *Chats) sweep(now time.Time) {
	c.mu.Lock()
	processes := make([]*chatProcess, 0, len(c.live))
	for _, p := range c.live {
		processes = append(processes, p)
	}
	c.mu.Unlock()
	for _, p := range processes {
		if !c.known(p.user) {
			p.stop()
			continue
		}
		p.mu.Lock()
		idle := len(p.pending) == 0 && now.Sub(p.used) > chatIdle
		p.mu.Unlock()
		if idle && !c.hasAccounts(p.user) {
			p.stop()
		}
	}
}

// running reports whether the user has a chat process, which needs its cache.
func (c *Chats) running(user string) bool {
	if c == nil {
		return false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.live[user] != nil
}

// start returns the user's process, a new one if there is none; nil once the
// gateway shuts down.
func (c *Chats) start(user string) *chatProcess {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.closed {
		return nil
	}
	if p, ok := c.live[user]; ok {
		return p
	}
	p := &chatProcess{
		user: user, ready: make(chan struct{}), exited: make(chan struct{}),
		pending: map[uint64]chan reply{}, used: time.Now(),
	}
	c.live[user] = p
	c.all.Add(1)
	go func() {
		defer c.all.Done()
		began := time.Now()
		if err := c.run(p); err != nil {
			log.Printf("chat %s: %v", shortUser(user), err)
		}
		c.ended(p, time.Since(began))
	}()
	return p
}

// ended has p's user started again, if they still have chat accounts and it
// wasn't told to end.
func (c *Chats) ended(p *chatProcess, ran time.Duration) {
	p.mu.Lock()
	stopped := p.stopped && !p.restart
	p.mu.Unlock()
	again := !stopped && c.known(p.user) && c.hasAccounts(p.user)
	c.mu.Lock()
	defer c.mu.Unlock()
	delete(c.live, p.user)
	close(p.exited)
	if !again || c.closed {
		delete(c.waits, p.user)
		return
	}
	wait := min(max(c.waits[p.user]*2, c.retryMin), chatRetryMax)
	if ran >= chatHealthy {
		wait = c.retryMin
	}
	c.waits[p.user] = wait
	time.AfterFunc(wait, func() {
		if c.known(p.user) && c.hasAccounts(p.user) {
			c.start(p.user)
		}
	})
}

// run runs p's process until it exits.
func (c *Chats) run(p *chatProcess) (err error) {
	started := false
	defer func() {
		p.mu.Lock()
		pending := p.pending
		p.pending = nil
		p.mu.Unlock()
		for _, ch := range pending {
			ch <- reply{err: errWorkerGone}
		}
		if !started {
			if err == nil {
				err = errors.New("ended before it was ready")
			}
			p.startErr = err
			close(p.ready)
		}
	}()
	home := workerHome(profileDir(c.cfg.Data, p.user))
	cache := filepath.Join(cacheDir(c.cfg.Cache, p.user), chatFolder)
	cacheMu.RLock()
	for _, dir := range []string{chatAccountsDir(c.cfg.Data, p.user), filepath.Join(cache, "tmp")} {
		if err := os.MkdirAll(dir, 0o700); err != nil {
			cacheMu.RUnlock()
			return err
		}
	}
	cacheMu.RUnlock()
	bootstrap := map[string]any{"db_key": c.keys.storeKey(p.user)}
	if !c.cfg.AllowPrivateHosts {
		// None is trusted: a chat server is always the user's own choice.
		bootstrap["guard"] = map[string]any{"trusted": []any{}}
	}
	line, err := json.Marshal(map[string]any{"bootstrap": bootstrap})
	if err != nil {
		return err
	}
	cmd := exec.Command(c.cfg.Core)
	if cmd.Env, err = workerEnv(home, cache, c.cfg); err != nil {
		return err
	}
	cmd.Env = append(cmd.Env, "MERON_WORKER_CHAT=1")
	if zone := c.users.timeZone(p.user); zone != "" {
		cmd.Env = append(cmd.Env, "TZ="+zone)
	}
	cmd.Stderr = &prefixWriter{prefix: "chat " + shortUser(p.user) + ": "}
	if brokered {
		conn, theirs, err := brokerPair()
		if err != nil {
			return err
		}
		cmd.ExtraFiles = []*os.File{theirs}
		defer func() { _ = conn.Close() }()
		defer func() { _ = theirs.Close() }()
		go serveBroker(conn, c.guard)
	}
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return err
	}
	if err := cmd.Start(); err != nil {
		return err
	}
	// It has its own copy: with this one closed, its exit ends serveBroker.
	for _, file := range cmd.ExtraFiles {
		_ = file.Close()
	}
	p.mu.Lock()
	p.stdin, p.process = stdin, cmd.Process
	stopped := p.stopped
	p.mu.Unlock()
	if stopped {
		_ = cmd.Process.Kill()
	}
	stalled := time.AfterFunc(startTimeout, func() { _ = cmd.Process.Kill() })
	defer stalled.Stop()
	_, _ = stdin.Write(append(line, '\n'))

	lines := bufio.NewScanner(stdout)
	lines.Buffer(make([]byte, 64*1024), 64*1024*1024)
	var fatal error
	for lines.Scan() {
		var line struct {
			ID     *uint64         `json:"id"`
			Result json.RawMessage `json:"result"`
			Error  *struct {
				Message string `json:"message"`
			} `json:"error"`
			Event  string          `json:"event"`
			Detail json.RawMessage `json:"detail"`
		}
		if err := json.Unmarshal(lines.Bytes(), &line); err != nil {
			continue
		}
		switch {
		case line.ID != nil:
			answer := reply{result: line.Result}
			if line.Error != nil {
				answer = reply{err: &CoreError{Message: line.Error.Message}}
			}
			p.answer(*line.ID, answer)
		case line.Event == "ready" && !started:
			started = true
			stalled.Stop()
			close(p.ready)
		case line.Event == "core.fatal":
			var detail struct {
				Message string `json:"message"`
			}
			_ = json.Unmarshal(line.Detail, &detail)
			fatal = errors.New(detail.Message)
		case strings.HasPrefix(line.Event, "chat."):
			c.events.publish(p.user, lines.Bytes())
			if c.onEvent != nil {
				c.onEvent(p.user, line.Event, line.Detail)
			}
		}
	}
	if err := lines.Err(); err != nil {
		_ = cmd.Process.Kill()
		fatal = errors.Join(fatal, err)
	}
	return errors.Join(fatal, cmd.Wait())
}

func (p *chatProcess) answer(id uint64, answer reply) {
	p.mu.Lock()
	ch, ok := p.pending[id]
	delete(p.pending, id)
	p.mu.Unlock()
	if ok {
		ch <- answer
	}
}

// stop ends the process; what waits to be sent goes when the next one starts.
func (p *chatProcess) stop() {
	p.mu.Lock()
	first := !p.stopped
	p.stopped = true
	stdin, process := p.stdin, p.process
	p.mu.Unlock()
	if !first || process == nil {
		return
	}
	time.AfterFunc(evictGrace, func() {
		select {
		case <-p.exited:
		default:
			_ = process.Kill()
		}
	})
	// Not waited for: it may have stopped reading.
	go func() {
		p.writeMu.Lock()
		defer p.writeMu.Unlock()
		_ = stdin.Close()
	}()
}

// Restart has the user's process, if there is one, follow by another, which
// starts with the user's settings as they are now.
func (c *Chats) Restart(user string) {
	if c == nil {
		return
	}
	c.mu.Lock()
	p := c.live[user]
	c.mu.Unlock()
	if p == nil {
		return
	}
	p.mu.Lock()
	if !p.stopped {
		p.restart = true
	}
	p.mu.Unlock()
	p.stop()
}

// Close ends every process and waits for them.
func (c *Chats) Close(ctx context.Context) {
	c.mu.Lock()
	c.closed = true
	for _, p := range c.live {
		p.stop()
	}
	c.mu.Unlock()
	done := make(chan struct{})
	go func() { c.all.Wait(); close(done) }()
	select {
	case <-done:
	case <-ctx.Done():
	}
}

// Call has the user's chat process run method.
func (c *Chats) Call(ctx context.Context, user, method string, params json.RawMessage) (json.RawMessage, error) {
	if !c.hasAccounts(user) {
		// Every page asks as it opens, most of them for users without any.
		switch method {
		case "chat.accounts":
			return json.Marshal(map[string]any{"services": chatServices, "accounts": []any{}})
		case "chat.list":
			return json.RawMessage(`{"chats":[],"folders":[]}`), nil
		}
	}
	p := c.start(user)
	if p == nil {
		return nil, errBusy
	}
	select {
	case <-p.ready:
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	if p.startErr != nil {
		return nil, p.startErr
	}
	ch := make(chan reply, 1)
	p.mu.Lock()
	if p.stopped || p.pending == nil {
		p.mu.Unlock()
		return nil, errBusy
	}
	p.nextID++
	id := p.nextID
	p.pending[id] = ch
	p.used = time.Now()
	stdin, process := p.stdin, p.process
	p.mu.Unlock()
	forget := func() {
		p.mu.Lock()
		delete(p.pending, id)
		p.mu.Unlock()
	}
	line, err := json.Marshal(map[string]any{"id": id, "method": method, "params": params})
	if err != nil {
		forget()
		return nil, err
	}
	p.writeMu.Lock()
	// One that hangs would hold up this request and all after it. Its end
	// fails them, and another is started.
	hung := time.AfterFunc(c.writeTimeout, func() {
		log.Printf("chat %s: takes no requests, ending it", shortUser(user))
		_ = process.Kill()
	})
	_, err = stdin.Write(append(line, '\n'))
	hung.Stop()
	p.writeMu.Unlock()
	if err != nil {
		forget()
		return nil, errWorkerGone
	}
	select {
	case r := <-ch:
		return r.result, r.err
	case <-ctx.Done():
		forget()
		return nil, ctx.Err()
	}
}

// chatCommand answers a chat command of the signed-in user's.
func (s *Server) chatCommand(w http.ResponseWriter, r *http.Request, session *Session, method string, params json.RawMessage) {
	done, ok := s.inflight.take(session.User)
	if !ok {
		apiError(w, http.StatusTooManyRequests, "too many requests at once")
		return
	}
	defer done()
	parent, timeout := r.Context(), callTimeout(method)
	// attached is a chat.send as the page asked for it.
	var attached json.RawMessage
	switch method {
	case "chat.send":
		// Its files are only there until it is answered.
		parent = context.WithoutCancel(parent)
		staged, remove, err := withChatFiles(cacheDir(s.cfg.Cache, session.User), params)
		defer remove()
		if err != nil {
			fileError(w, method, err)
			return
		}
		attached, params = params, staged
	case "chat.download", "chat.forward":
		timeout = chatDownloadTimeout
	}
	ctx, cancel := context.WithTimeout(parent, timeout)
	defer cancel()
	result, err := s.chats.Call(ctx, session.User, method, params)
	var coreErr *CoreError
	switch {
	case err == nil:
		if attached != nil {
			// The core has them now. After a failure the page may try again.
			releaseChatFiles(cacheDir(s.cfg.Cache, session.User), attached)
		}
		writeJSON(w, http.StatusOK, map[string]json.RawMessage{"result": result})
	case errors.As(err, &coreErr):
		apiError(w, http.StatusUnprocessableEntity, coreErr.Message)
	case errors.Is(err, errBusy):
		apiError(w, http.StatusServiceUnavailable, err.Error())
	case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
		apiError(w, http.StatusGatewayTimeout, "timed out")
	default:
		log.Printf("call %s: %v", method, err)
		apiError(w, http.StatusBadGateway, "chat failed")
	}
}

// withChatFiles is a chat.send's params with its files, which the page names by
// key, copied to where the chat process can read them; remove deletes the
// copies. A path in them is the gateway's only: one from outside is taken for a
// key, or dropped.
func withChatFiles(profile string, params json.RawMessage) (_ json.RawMessage, remove func(), err error) {
	var copies []string
	var reserved int64
	remove = func() {
		reserveChatFiles(profile, -reserved)
		if len(copies) == 0 {
			return
		}
		_ = inCacheFolder(profile, chatFolder, func(root *os.Root) error {
			for _, name := range copies {
				_ = root.Remove(name)
			}
			return nil
		})
	}
	var request map[string]json.RawMessage
	if err := json.Unmarshal(params, &request); err != nil {
		return nil, remove, userErrorf("invalid request")
	}
	type chatFile struct {
		Key    string `json:"key,omitempty"`
		Path   string `json:"path"`
		Name   string `json:"name"`
		Mime   string `json:"mime"`
		Width  int64  `json:"width"`
		Height int64  `json:"height"`
		// A recording to go as a voice message, and how long it is.
		Voice      bool  `json:"voice"`
		DurationMs int64 `json:"duration_ms"`
	}
	var files []chatFile
	if raw, ok := request["files"]; ok {
		if err := json.Unmarshal(raw, &files); err != nil {
			return nil, remove, userErrorf("files must be a list")
		}
	}
	if len(files) == 0 {
		delete(request, "files")
		params, err = json.Marshal(request)
		return params, remove, err
	}
	if len(files) > maxChatFiles {
		return nil, remove, userErrorf("at most %d files at once", maxChatFiles)
	}
	cacheMu.RLock()
	err = os.MkdirAll(filepath.Join(profile, chatFolder, "tmp"), 0o700)
	cacheMu.RUnlock()
	if err != nil {
		return nil, remove, err
	}
	for i := range files {
		file := &files[i]
		if file.Key == "" {
			// The Android app has only the core's name for it.
			file.Key = file.Path
		}
		if !strings.HasPrefix(file.Key, outgoingMediaPrefix) {
			return nil, remove, userErrorf("%q can't be sent", file.Name)
		}
		_, rel, ok := mediaPath(profile, file.Key)
		if !ok {
			return nil, remove, userErrorf("%q can't be sent", file.Name)
		}
		name := filepath.Join("tmp", "send-"+randomID())
		copies = append(copies, name)
		reserve := func(size int64) error {
			if !reserveChatFiles(profile, size) {
				return userErrorf("too many files being sent at once: send fewer, or wait for some to finish")
			}
			reserved += size
			return nil
		}
		if err := copyChatFile(profile, rel, name, reserve); err != nil {
			if errors.Is(err, fs.ErrNotExist) {
				return nil, remove, userErrorf("%q is no longer available", file.Name)
			}
			return nil, remove, err
		}
		path, err := filepath.Abs(filepath.Join(profile, chatFolder, name))
		if err != nil {
			return nil, remove, err
		}
		file.Key, file.Path = "", path
	}
	if request["files"], err = json.Marshal(files); err != nil {
		return nil, remove, err
	}
	params, err = json.Marshal(request)
	return params, remove, err
}

// releaseChatFiles removes the files that a chat.send's params name from the
// composer's folder.
func releaseChatFiles(profile string, params json.RawMessage) {
	var request struct {
		Files []struct{ Key, Path string }
	}
	_ = json.Unmarshal(params, &request)
	keys := make([]string, 0, len(request.Files))
	for _, file := range request.Files {
		keys = append(keys, cmp.Or(file.Key, file.Path))
	}
	raw, _ := json.Marshal(map[string]any{"keys": keys})
	_, _ = composerAnswers["composer.releaseFiles"](profile, raw)
}

// chatFilesReserved counts, per user folder, the bytes of the copies that
// chat.sends in progress have.
var chatFilesReserved = struct {
	sync.Mutex
	bytes map[string]int64
}{bytes: map[string]int64{}}

// reserveChatFiles counts size more bytes of copies for profile, or fewer if it
// is negative; false if they would be more than may be attached (maxOutgoing).
func reserveChatFiles(profile string, size int64) bool {
	chatFilesReserved.Lock()
	defer chatFilesReserved.Unlock()
	total := chatFilesReserved.bytes[profile] + size
	if size > 0 && total > maxOutgoing {
		return false
	}
	if total <= 0 {
		delete(chatFilesReserved.bytes, profile)
	} else {
		chatFilesReserved.bytes[profile] = total
	}
	return true
}

// copyChatFile copies the user's file rel (mediaPath) to name in the chat
// process's cache, once reserve has room for its size.
func copyChatFile(profile, rel, name string, reserve func(size int64) error) error {
	from, err := openInCache(profile, rel)
	if err != nil {
		return err
	}
	defer func() { _ = from.Close() }()
	info, err := from.Stat()
	if err != nil {
		return err
	}
	if !info.Mode().IsRegular() {
		return fs.ErrNotExist
	}
	if err := reserve(info.Size()); err != nil {
		return err
	}
	return inCacheFolder(profile, chatFolder, func(root *os.Root) error {
		to, err := root.OpenFile(name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
		if err != nil {
			return err
		}
		_, err = io.Copy(to, io.LimitReader(from, info.Size()))
		return errors.Join(err, to.Close())
	})
}

// chatFileKey is the key of a file attached to a chat message, as the core
// names it: chats/<account>/<name>.
var chatFileKey = regexp.MustCompile(`^chats/([0-9a-f-]{32,36})/([0-9a-z][0-9a-z.]*)$`)

// openChatFile opens the file of a chat message by its key, in the user's
// own folder only, whatever links there are in it.
func openChatFile(data, user, key string) (*os.File, error) {
	match := chatFileKey.FindStringSubmatch(key)
	if match == nil {
		return nil, fs.ErrNotExist
	}
	root, err := os.OpenRoot(workerHome(profileDir(data, user)))
	if err != nil {
		return nil, err
	}
	defer func() { _ = root.Close() }()
	return root.OpenFile(filepath.Join("chat", match[1], "files", match[2]), os.O_RDONLY|syscall.O_NONBLOCK, 0)
}

// chatOffered reads MERON_SERVER_CHAT.
func chatOffered(value string) (bool, error) {
	if !slices.Contains([]string{"", "on", "off"}, value) {
		return false, fmt.Errorf("MERON_SERVER_CHAT: %q, want on or off", value)
	}
	return value == "on", nil
}
