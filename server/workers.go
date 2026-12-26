package main

import (
	"bufio"
	"bytes"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"log"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

// The account id of the mailbox a web user signs in with. Keep it stable:
// existing stores hold their account under it.
const mailAccount = "mail"

// startTimeout bounds a worker's start, from launch to ready.
const startTimeout = 30 * time.Second

var (
	// errWorkerGone is a worker that closed or died before answering.
	errWorkerGone = errors.New("worker gone")
	// errNotSent is a request a closing worker never got: safe to send again.
	errNotSent = errors.New("worker closing")
	errBusy    = errors.New("server busy, try again")
	// errSignedOut is a request of a session signed out while it ran.
	errSignedOut = errors.New("signed out")
)

// Pool runs each signed-in user's requests in a meron-core worker of their own
// (meron-core/src/sidecar/worker.rs): at most one per user, at most
// cfg.MaxWorkers at once, each closed after cfg.WorkerIdle without a request.
type Pool struct {
	cfg    Config
	keys   *Keys
	events *Hub
	// guard checks the connections made for workers (broker.go).
	guard *netGuard
	// accounts is a user's mail accounts as their record has them now; nil
	// takes the session's.
	accounts func(user string) ([]MailAccount, error)
	// onEvent sees each event a worker sends its user's pages; nil sees none.
	onEvent func(user, event string, detail json.RawMessage)
	// latest is the copy of user's account's secret to start a worker with:
	// secret, or one of the same sign-in renewed since; nil takes secret.
	latest func(user, account string, secret json.RawMessage) json.RawMessage
	// onSecrets sees the secrets a worker of session's renewed for a grant,
	// the refresh token it had; nil sees none.
	onSecrets func(s *Session, detail json.RawMessage, grant string)

	// timeZone is the zone a user's worker runs in, empty for the server's;
	// nil has them all in that.
	timeZone func(user string) string

	// slotsTaken counts the worker slots in use, slotQueue has the workers
	// waiting for one, each told by its channel closing (takeSlot), and
	// evicting counts those evicted for them that still hold theirs. One lock
	// for all, so that no more are evicted than are waited for.
	slotMu     sync.Mutex
	slotsTaken int
	slotQueue  []chan struct{}
	evicting   int
	// turn and grace are workerTurn and evictGrace; shorter in tests.
	turn, grace time.Duration

	// delivering counts each user's deliveries under way, and deliveryQueue
	// has those waiting for a turn, in order (takeDelivery).
	deliverMu     sync.Mutex
	delivering    map[string]int
	deliveryQueue []*deliveryWait

	mu   sync.Mutex
	live map[string]*worker
	// closed stops new workers once the gateway shuts down.
	closed bool
	all    sync.WaitGroup
}

func newPool(cfg Config, keys *Keys, events *Hub) *Pool {
	return &Pool{
		cfg:    cfg,
		keys:   keys,
		events: events,
		guard:  newNetGuard(cfg),
		live:   map[string]*worker{},
		turn:   workerTurn,
		grace:  evictGrace,

		delivering: map[string]int{},
	}
}

// Call runs method for the session's user and returns the core's result.
// A core error comes back as a *CoreError.
func (p *Pool) Call(ctx context.Context, s *Session, method string, params json.RawMessage) (json.RawMessage, error) {
	// Held through w.call, which drops it once sent: from then on nothing
	// here keeps the bytes (params, unused past this line, is no root).
	held := params
	for range 3 {
		w, err := p.worker(ctx, s)
		if err != nil {
			return nil, err
		}
		if vaultCredentials(s.Credentials) != nil {
			w.mu.Lock()
			w.vaulted = s
			w.mu.Unlock()
		}
		result, err := w.call(ctx, method, &held)
		// Closed for idleness between being found and being called: start
		// another rather than fail a request that was never sent.
		if errors.Is(err, errNotSent) {
			continue
		}
		return result, err
	}
	return nil, errBusy
}

// CoreError is an error the core answered a request with.
type CoreError struct{ Message string }

func (e *CoreError) Error() string { return e.Message }

// worker returns the user's running worker, starting one if there is none.
func (p *Pool) worker(ctx context.Context, s *Session) (*worker, error) {
	bare := s.Credentials == noCredentials{}
	p.mu.Lock()
	for {
		if p.closed {
			p.mu.Unlock()
			return nil, errBusy
		}
		w, ok := p.live[s.User]
		if !ok || !w.isClosing() && (bare || !w.bare) {
			break
		}
		if bare {
			// Whoever closed it may be about to start one with secrets.
			p.mu.Unlock()
			return nil, errBusy
		}
		// One worker per profile: a closing one finishes its work on the
		// store before the next opens it.
		p.mu.Unlock()
		if w.bare {
			w.makeWay()
		}
		select {
		case <-w.exited:
		case <-ctx.Done():
			return nil, ctx.Err()
		}
		p.mu.Lock()
	}
	w, ok := p.live[s.User]
	if !ok {
		// Checked under the pool's lock: sign-out ends the session before
		// it stops the user's worker, so a worker started from here is one
		// Stop will find.
		select {
		case <-s.Ended():
			p.mu.Unlock()
			return nil, errSignedOut
		default:
		}
		w = &worker{pool: p, user: s.User, ready: make(chan struct{}), exited: make(chan struct{}), pending: map[uint64]chan reply{}, grants: map[string]string{}, bare: bare}
		p.live[s.User] = w
		p.all.Add(1)
		go w.run(s)
	}
	p.mu.Unlock()
	select {
	case <-w.ready:
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	if w.startErr != nil {
		return nil, w.startErr
	}
	return w, nil
}

func (w *worker) isClosing() bool { return w.closing.Load() }

// forget drops w from the live workers, if it is still the user's: once it
// has exited, or failed to start.
func (p *Pool) forget(w *worker) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.live[w.user] == w {
		delete(p.live, w.user)
	}
}

// Stop closes the user's worker, if one runs: it finishes the requests it
// was given and exits, taking their credentials with it. Their next request,
// from another session of theirs, starts a fresh one once it has exited.
// Stop doesn't wait.
func (p *Pool) Stop(user string) {
	p.mu.Lock()
	w, ok := p.live[user]
	p.mu.Unlock()
	if !ok {
		return
	}
	// Closing at once: no further request reaches it, and one starting
	// closes its stdin once ready.
	w.close(true)
}

// noCredentials are of a session whose work needs none of its user's
// mailboxes' secrets. A worker started for one is bare: it can open the user's
// store, and sign in to no mailbox, so it serves such sessions only.
type noCredentials struct{}

func (noCredentials) Secrets(context.Context, string) (json.RawMessage, error) {
	return nil, errNoSecret
}

// bareGrace is how long a bare worker in the way of its user's own request may
// take to finish.
const bareGrace = time.Second

// makeWay closes a bare worker for one with the user's secrets to start. What
// it was at (feeds) is taken up again later.
func (w *worker) makeWay() {
	go w.close(true)
	go func() {
		// Its process is there once it is ready.
		<-w.ready
		w.killAfter(bareGrace)
	}()
}

// closeBare closes the user's worker if it is bare and has nothing left to do,
// rather than leave it in the way of their next request.
func (p *Pool) closeBare(user string) {
	p.mu.Lock()
	w, ok := p.live[user]
	p.mu.Unlock()
	if ok && w.bare {
		w.close(false)
	}
}

const (
	// slotWait bounds how long a worker waits to start while all slots are
	// taken: longer than workerTurn and evictGrace together, and than
	// filingGrace, so that one that had its turn has made room by then.
	slotWait = 60 * time.Second
	// workerTurn is how long a worker may be at work before it can be closed
	// in the middle of a request for another user's: a mail server that never
	// answers mustn't hold a slot for good.
	workerTurn = 30 * time.Second
	// turnGap is how long a worker must have no request for its next to start
	// a new turn: requests in close succession are one.
	turnGap = 5 * time.Second
	// evictGrace is how long a worker closed to free its slot may take to
	// finish before it is killed.
	evictGrace = 15 * time.Second
	// filingGrace is how long after a delivery its worker isn't killed when
	// evicted: it may still be filing the sent copy.
	filingGrace = 45 * time.Second
	// drainLimit is when any other closed worker is killed: a little after it
	// gives up by itself (DRAIN_TIMEOUT in meron-core/src/sidecar/worker.rs).
	drainLimit = 75 * time.Second
)

// takeSlot takes a worker slot for w, in the order they asked. With all taken,
// others are closed to make room (evictOthers). It gives up after slotWait, or
// once w itself is closed (its user signed out).
func (p *Pool) takeSlot(w *worker) bool {
	granted := make(chan struct{})
	p.slotMu.Lock()
	p.slotQueue = append(p.slotQueue, granted)
	p.grantSlots()
	p.slotMu.Unlock()
	deadline := time.NewTimer(slotWait)
	defer deadline.Stop()
	// Looked at again for workers gone idle, or past their turn, meanwhile,
	// and for w closed.
	again := time.NewTicker(250 * time.Millisecond)
	defer again.Stop()
	for waiting := true; waiting && !w.isClosing(); {
		p.slotMu.Lock()
		p.evictOthers()
		p.slotMu.Unlock()
		select {
		case <-granted:
			return true
		case <-deadline.C:
			waiting = false
		case <-again.C:
		}
	}
	p.slotMu.Lock()
	defer p.slotMu.Unlock()
	if i := slices.Index(p.slotQueue, granted); i >= 0 {
		p.slotQueue = slices.Delete(p.slotQueue, i, i+1)
		return false
	}
	// Granted just as it gave up.
	if w.isClosing() {
		p.slotsTaken--
		p.grantSlots()
		return false
	}
	return true
}

// releaseSlot gives w's slot to the worker waiting longest.
func (p *Pool) releaseSlot(w *worker) {
	p.slotMu.Lock()
	defer p.slotMu.Unlock()
	p.slotsTaken--
	p.settleEviction(w)
	p.grantSlots()
}

// settleEviction no longer counts w, if it was evicted, as about to free its
// slot: it has, or takes longer than one waiting may wait. Called with p.slotMu
// held.
func (p *Pool) settleEviction(w *worker) {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.evicted {
		w.evicted = false
		p.evicting--
	}
}

// grantSlots gives free slots to those waiting. Called with p.slotMu held.
func (p *Pool) grantSlots() {
	for len(p.slotQueue) > 0 && p.slotsTaken < p.cfg.MaxWorkers {
		p.slotsTaken++
		close(p.slotQueue[0])
		p.slotQueue = p.slotQueue[1:]
	}
}

// evictOthers closes workers until one is on its way out for each waiting for
// a slot: idle ones first, the longest idle before the others, as they only
// save their users a sign-in; then those at work past their turn, the longest
// at it first. Never one delivering a message, which can't be taken back:
// takeDelivery keeps those from holding every slot. Called with p.slotMu held.
func (p *Pool) evictOthers() {
	for p.evicting < len(p.slotQueue) {
		p.mu.Lock()
		workers := make([]*worker, 0, len(p.live))
		for _, w := range p.live {
			workers = append(workers, w)
		}
		p.mu.Unlock()
		now := time.Now()
		var pick *worker
		var pickSince time.Time
		pickIdle := false
		for _, w := range workers {
			w.mu.Lock()
			since, idle, ok := w.evictable(now)
			w.mu.Unlock()
			if !ok || (pickIdle && !idle) {
				continue
			}
			if pick == nil || (idle && !pickIdle) || since.Before(pickSince) {
				pick, pickSince, pickIdle = w, since, idle
			}
		}
		if pick == nil || !pick.evict() {
			return
		}
		p.evicting++
	}
}

// deliveryWait is a delivery of user's waiting for a turn, closed as it gets
// one.
type deliveryWait struct {
	user    string
	granted chan struct{}
}

// takeDelivery lets user's worker deliver a message, waiting for another
// user's to end while as many deliver as may; done ends it. A delivery lasts
// as long as its mail server takes, up to its callTimeout, and isn't cut short
// for another user's request, so at most half the slots (one, of one) go to
// workers delivering, and the rest stay for everyone's reading. Deliveries of
// one user share a worker, and so a turn; users get theirs in the order they
// asked.
func (p *Pool) takeDelivery(ctx context.Context, user string) (done func(), err error) {
	var once sync.Once
	done = func() {
		once.Do(func() {
			p.deliverMu.Lock()
			defer p.deliverMu.Unlock()
			if p.delivering[user]--; p.delivering[user] == 0 {
				delete(p.delivering, user)
				p.grantDeliveries()
			}
		})
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	p.deliverMu.Lock()
	if p.delivering[user] > 0 {
		p.delivering[user]++
		p.deliverMu.Unlock()
		return done, nil
	}
	wait := &deliveryWait{user: user, granted: make(chan struct{})}
	p.deliveryQueue = append(p.deliveryQueue, wait)
	p.grantDeliveries()
	p.deliverMu.Unlock()
	deadline := time.NewTimer(slotWait)
	defer deadline.Stop()
	select {
	case <-wait.granted:
		// Given up on as it got its turn: nothing has been sent yet.
		if err := ctx.Err(); err != nil {
			done()
			return nil, err
		}
		return done, nil
	case <-deadline.C:
		err = errBusy
	case <-ctx.Done():
		err = ctx.Err()
	}
	p.deliverMu.Lock()
	i := slices.Index(p.deliveryQueue, wait)
	if i >= 0 {
		p.deliveryQueue = slices.Delete(p.deliveryQueue, i, i+1)
	}
	p.deliverMu.Unlock()
	if i < 0 {
		// Granted just as it gave up.
		if ctx.Err() == nil {
			return done, nil
		}
		done()
	}
	return nil, err
}

// grantDeliveries gives free turns to the users waiting longest, each for all
// the deliveries of theirs that wait. Called with p.deliverMu held.
func (p *Pool) grantDeliveries() {
	for len(p.deliveryQueue) > 0 && len(p.delivering) < max(1, p.cfg.MaxWorkers/2) {
		user := p.deliveryQueue[0].user
		p.deliveryQueue = slices.DeleteFunc(p.deliveryQueue, func(wait *deliveryWait) bool {
			if wait.user != user {
				return false
			}
			p.delivering[user]++
			close(wait.granted)
			return true
		})
	}
}

// Close lets every worker finish what it was asked and waits for them.
func (p *Pool) Close(ctx context.Context) {
	p.mu.Lock()
	p.closed = true
	workers := make([]*worker, 0, len(p.live))
	for _, w := range p.live {
		workers = append(workers, w)
	}
	p.mu.Unlock()
	for _, w := range workers {
		select {
		case <-w.ready:
			w.close(true)
		case <-ctx.Done():
		}
	}
	done := make(chan struct{})
	go func() { p.all.Wait(); close(done) }()
	select {
	case <-done:
	case <-ctx.Done():
	}
}

type reply struct {
	result json.RawMessage
	err    error
}

type worker struct {
	pool *Pool
	user string
	// bare is set for a worker started without secrets (noCredentials).
	bare bool
	// ready closes once the worker answered its bootstrap, or failed to start
	// (startErr).
	ready    chan struct{}
	startErr error
	exited   chan struct{}

	mu    sync.Mutex
	stdin io.WriteCloser
	// writeMu keeps lines written to stdin whole; it is never held with mu.
	writeMu  sync.Mutex
	nextID   uint64
	pending  map[uint64]chan reply
	inflight int
	// closing is read under the pool's lock, which never waits on mu.
	closing atomic.Bool
	idle    *time.Timer
	// idleSince is when the worker may be evicted for another user's
	// (Pool.evictOthers): when it last ran out of requests, or shortly after it
	// started, so the request it was started for reaches it first. Zero while
	// it has a request, or before it is ready.
	idleSince time.Time
	// turnSince is when its turn began (workerTurn): with its first request
	// after turnGap without any. delivering is how many of its requests
	// deliver a message, and delivered when the last that may have ended.
	turnSince  time.Time
	delivering int
	delivered  time.Time
	// wipe has what the worker wrote into its cache removed once it has
	// exited (overfull).
	wipe bool
	// forwarding is how many messages a rule of the user's is forwarding, as
	// the worker says.
	forwarding int
	// process is the running worker, to kill one that doesn't exit.
	process *os.Process
	// evicted marks a worker closed to free its slot, while it is counted on
	// to (Pool.evicting).
	evicted bool
	// grants are the refresh tokens of the OAuth mailboxes the worker signs
	// in to, as it was started with them or renewed them since: whose
	// renewals the gateway keeps (onSecrets).
	grants map[string]string
	// vaulted is the session that last sent a request whose credentials open
	// the user's vault, if any: where renewed tokens are kept.
	vaulted *Session
}

// startGrace is how long a worker that just started can't be evicted.
const startGrace = 2 * time.Second

// bootstrap is the first line a worker reads: its store key, the user's
// accounts and their secrets. A provider that stalls is cut off after
// startTimeout, so it can't hold the user's slot for good.
func (w *worker) bootstrap(s *Session) ([]byte, error) {
	accounts := s.Accounts
	if w.pool.accounts != nil {
		current, err := w.pool.accounts(w.user)
		if err != nil {
			return nil, fmt.Errorf("accounts: %w", err)
		}
		accounts = current
	}
	secrets := map[string]json.RawMessage{}
	if len(accounts) > 0 && s.Credentials == nil {
		return nil, errors.New("session has no credentials")
	}
	ctx, cancel := context.WithTimeout(context.Background(), startTimeout)
	defer cancel()
	for _, account := range accounts {
		secret, err := s.Credentials.Secrets(ctx, account.ID)
		if errors.Is(err, errNoSecret) {
			// An added mailbox whose password the vault no longer gives: it
			// fails to sign in, and the user reconnects it.
			continue
		}
		if err != nil {
			return nil, fmt.Errorf("credentials for %s: %w", account.ID, err)
		}
		secret = bytes.TrimSpace(secret)
		if !json.Valid(secret) || secret[0] != '{' {
			return nil, fmt.Errorf("credentials for %s: not an object", account.ID)
		}
		if w.pool.latest != nil {
			secret = w.pool.latest(w.user, account.ID, secret)
		}
		secrets[account.ID] = secret
		var grant struct {
			RefreshToken string `json:"refresh_token"`
		}
		if json.Unmarshal(secret, &grant) == nil && grant.RefreshToken != "" {
			w.grants[account.ID] = grant.RefreshToken
		}
	}
	bootstrap := map[string]any{
		"db_key":   w.pool.keys.storeKey(w.user),
		"secrets":  secrets,
		"any_host": w.pool.cfg.MailboxHosts == mailboxHostsAny,
	}
	// Servers a user named are reached on public addresses only, unless the
	// administrator allows private ones; their own servers wherever they are.
	if !w.pool.cfg.AllowPrivateHosts {
		type server struct {
			Host string `json:"host"`
			Port int    `json:"port"`
		}
		bootstrap["guard"] = map[string]any{"trusted": []server{
			{w.pool.cfg.IMAP.Host, w.pool.cfg.IMAP.Port},
			{w.pool.cfg.SMTP.Host, w.pool.cfg.SMTP.Port},
		}}
	}
	// A given list is every account the user has: the worker deletes stored
	// ones it leaves out, with their mail. Read from the user's record, an
	// empty list is theirs (a user of the gateway's own who removed their
	// last mailbox); from a session without accounts it is none known, so
	// leave it out and the stored accounts stay.
	if len(accounts) > 0 || w.pool.accounts != nil {
		if accounts == nil {
			accounts = []MailAccount{}
		}
		bootstrap["accounts"] = accounts
	}
	return json.Marshal(map[string]any{"bootstrap": bootstrap})
}

func (w *worker) run(s *Session) {
	defer w.pool.all.Done()
	defer close(w.exited)
	fail := func(err error) {
		w.startErr = err
		w.pool.forget(w)
		close(w.ready)
	}
	if !w.pool.takeSlot(w) {
		fail(errBusy)
		return
	}
	defer w.pool.releaseSlot(w)

	profile := profileDir(w.pool.cfg.Data, w.user)
	cache := filepath.Join(cacheDir(w.pool.cfg.Cache, w.user), workerFolder)
	cacheMu.RLock()
	// Its temporary files go in its cache (TMPDIR, workerEnv), made here:
	// the worker's sandbox grants the cache, not a folder of its own.
	for _, dir := range []string{profile, cache, filepath.Join(cache, "tmp")} {
		if err := os.MkdirAll(dir, 0o700); err != nil {
			cacheMu.RUnlock()
			fail(err)
			return
		}
	}
	cacheMu.RUnlock()
	// No worker of the user runs (this one starts it): theirs to move.
	if err := moveWorkerFiles(profile); err != nil {
		fail(err)
		return
	}
	bootstrap, err := w.bootstrap(s)
	if err != nil {
		fail(err)
		return
	}
	cmd := exec.Command(w.pool.cfg.Core)
	cmd.Env, err = workerEnv(workerHome(profile), cache, w.pool.cfg)
	if err != nil {
		fail(err)
		return
	}
	if w.pool.timeZone != nil {
		if zone := w.pool.timeZone(w.user); zone != "" {
			cmd.Env = append(cmd.Env, "TZ="+zone)
		}
	}
	cmd.Stderr = &prefixWriter{prefix: "worker " + w.user[:8] + ": "}
	if brokered {
		conn, theirs, err := brokerPair()
		if err != nil {
			fail(err)
			return
		}
		cmd.ExtraFiles = []*os.File{theirs}
		defer func() { _ = conn.Close() }()
		defer func() { _ = theirs.Close() }()
		go serveBroker(conn, w.pool.guard)
	}
	stdin, err := cmd.StdinPipe()
	if err != nil {
		fail(err)
		return
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		fail(err)
		return
	}
	err = cmd.Start()
	// The worker has its own copy: with this one closed, its exit ends
	// serveBroker.
	for _, file := range cmd.ExtraFiles {
		_ = file.Close()
	}
	if err != nil {
		fail(fmt.Errorf("start worker: %w", err))
		return
	}
	w.mu.Lock()
	w.stdin = stdin
	w.process = cmd.Process
	if w.wipe {
		// Found overfull while it waited to start.
		_ = cmd.Process.Kill()
	}
	w.mu.Unlock()
	// A worker that neither starts nor fails would hold its slot, and its
	// user's requests, for good.
	stalled := time.AfterFunc(startTimeout, func() { _ = cmd.Process.Kill() })
	defer stalled.Stop()
	_, _ = stdin.Write(append(bootstrap, '\n'))

	lines := bufio.NewScanner(stdout)
	lines.Buffer(make([]byte, 64*1024), 64*1024*1024)
	started := false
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
			w.answer(*line.ID, line.Result, line.Error)
		case line.Event == "ready" && !started:
			started = true
			stalled.Stop()
			// Idle from the start: the request it was started for may have
			// been given up on while it started.
			w.mu.Lock()
			w.idle = time.AfterFunc(w.pool.cfg.WorkerIdle, func() { w.close(false) })
			if w.inflight == 0 {
				w.idleSince = time.Now().Add(startGrace)
			}
			w.mu.Unlock()
			close(w.ready)
			// Stopped while it started: Stop couldn't close its stdin. Not
			// here: this loop drains stdout, which a write holding writeMu
			// may be waiting on.
			if w.isClosing() {
				w.killAfter(drainLimit)
				go w.closeStdin(stdin)
			}
		case line.Event == "core.fatal" && !started:
			var detail struct{ Message string }
			_ = json.Unmarshal(line.Detail, &detail)
			started = true
			w.startErr = fmt.Errorf("worker: %s", detail.Message)
			w.pool.forget(w)
			close(w.ready)
		case line.Event == "worker.secrets":
			// Credentials stay out of the browser: kept for the next worker.
			var report struct {
				Account string `json:"account"`
				Secrets struct {
					RefreshToken string `json:"refresh_token"`
				} `json:"secrets"`
			}
			if json.Unmarshal(line.Detail, &report) == nil && report.Account != "" {
				// The session that last asked, if it opens the vault: a worker
				// started for background work may outlive what was kept for it.
				w.mu.Lock()
				renewer := w.vaulted
				w.mu.Unlock()
				if renewer == nil {
					renewer = s
				}
				if w.pool.onSecrets != nil {
					w.pool.onSecrets(renewer, line.Detail, w.grants[report.Account])
				}
				if report.Secrets.RefreshToken != "" {
					w.grants[report.Account] = report.Secrets.RefreshToken
				}
			}
		case line.Event == "worker.forwarding":
			var forward struct{ Active bool }
			if json.Unmarshal(line.Detail, &forward) == nil {
				w.mu.Lock()
				if forward.Active {
					w.forwarding++
				} else {
					w.forwarding--
				}
				w.mu.Unlock()
			}
		case line.Event != "":
			w.pool.events.publish(w.user, lines.Bytes())
			if w.pool.onEvent != nil {
				// The scanner reuses its buffer: the detail is copied.
				w.pool.onEvent(w.user, line.Event, append(json.RawMessage(nil), line.Detail...))
			}
		}
	}
	if err := lines.Err(); err != nil {
		// Too long a line, or a broken pipe: either way nothing more can be
		// read, and a worker left writing would never exit.
		log.Printf("worker %s: %v", w.user[:8], err)
		_ = cmd.Process.Kill()
	}
	_ = cmd.Wait()
	// The worker empties it on exit; a worker that crashed couldn't. Nor does
	// one that was killed remove its temporary files.
	w.mu.Lock()
	wipe := w.wipe
	w.mu.Unlock()
	if wipe {
		emptyWorkerCache(w.pool.cfg.Cache, w.user)
	} else {
		emptyWorkerCache(w.pool.cfg.Cache, w.user, "secure-media", "tmp")
	}
	w.pool.forget(w)
	w.mu.Lock()
	w.closing.Store(true)
	pending := w.pending
	w.pending = map[uint64]chan reply{}
	if w.idle != nil {
		w.idle.Stop()
	}
	w.mu.Unlock()
	for _, ch := range pending {
		ch <- reply{err: errWorkerGone}
	}
	if !started {
		w.startErr = errors.New("worker exited before it was ready")
		close(w.ready)
	}
}

func (w *worker) answer(id uint64, result json.RawMessage, coreErr *struct {
	Message string `json:"message"`
}) {
	w.mu.Lock()
	ch, ok := w.pending[id]
	delete(w.pending, id)
	w.mu.Unlock()
	if !ok {
		return
	}
	if coreErr != nil {
		ch <- reply{err: &CoreError{Message: coreErr.Message}}
		return
	}
	ch <- reply{result: result}
}

// call sends method to the worker and waits for its answer. *params is
// dropped once written (set to nil), so a large one (attachments) isn't held
// in memory while the worker works on it; it stays if the request wasn't
// sent (errNotSent), for the caller to send again.
func (w *worker) call(ctx context.Context, method string, params *json.RawMessage) (json.RawMessage, error) {
	if len(*params) == 0 {
		*params = json.RawMessage("{}")
	}
	w.mu.Lock()
	if w.closing.Load() {
		w.mu.Unlock()
		return nil, errNotSent
	}
	w.nextID++
	id := w.nextID
	ch := make(chan reply, 1)
	w.pending[id] = ch
	now := time.Now()
	if w.inflight == 0 && (w.turnSince.IsZero() || now.Sub(w.idleSince) >= turnGap) {
		w.turnSince = now
	}
	w.inflight++
	if delivers[method] {
		w.delivering++
	}
	w.idleSince = time.Time{}
	if w.idle != nil {
		w.idle.Stop()
	}
	stdin := w.stdin
	w.mu.Unlock()
	answered := errWorkerGone
	defer func() { w.done(method, answered) }()
	// Written outside w.mu: a worker whose stdout is full stops reading its
	// stdin until that is drained, and draining (answer) takes w.mu. Lines
	// are written whole, one at a time.
	line, _ := json.Marshal(map[string]any{"id": id, "method": method, "params": *params})
	kept := *params
	*params = nil
	w.writeMu.Lock()
	written, err := stdin.Write(append(line, '\n'))
	w.writeMu.Unlock()
	if err != nil && written == 0 && w.isClosing() {
		// Closed (a sign-out of another session, an eviction) before any of
		// it went: never sent, so another worker may take it.
		*params = kept
		w.mu.Lock()
		delete(w.pending, id)
		w.mu.Unlock()
		return nil, errNotSent
	}
	if err != nil {
		w.mu.Lock()
		delete(w.pending, id)
		w.mu.Unlock()
		// A write that failed is a worker that exited: whatever reached it
		// was cut short, so this request isn't sent again.
		return nil, errWorkerGone
	}
	if sent, ok := ctx.Value(sentKey{}).(func()); ok {
		sent()
	}
	select {
	case r := <-ch:
		answered = r.err
		return r.result, r.err
	case <-ctx.Done():
		w.mu.Lock()
		delete(w.pending, id)
		w.mu.Unlock()
		return nil, ctx.Err()
	}
}

// done ends one call, answered with err, and starts the idle countdown once
// none is left.
func (w *worker) done(method string, err error) {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.inflight--
	if delivers[method] {
		w.delivering--
		// One the core refused left nothing to file.
		if !errors.As(err, new(*CoreError)) {
			w.delivered = time.Now()
		}
	}
	if w.inflight == 0 && !w.closing.Load() {
		w.idle = time.AfterFunc(w.pool.cfg.WorkerIdle, func() { w.close(false) })
		w.idleSince = time.Now()
	}
}

// evictable reports whether the worker may be closed for another user's now,
// whether it is idle, and since when it is that, or at work. Called with w.mu
// held.
func (w *worker) evictable(now time.Time) (since time.Time, idle, ok bool) {
	switch {
	case w.closing.Load():
		return time.Time{}, false, false
	case w.inflight == 0:
		return w.idleSince, true, !w.idleSince.IsZero() && !w.idleSince.After(now)
	default:
		return w.turnSince, false, w.delivering == 0 && now.Sub(w.turnSince) >= w.pool.turn
	}
}

// evict closes the worker to free its slot, if it still may be, and reports
// whether it did. It is killed if it takes long to finish.
func (w *worker) evict() bool {
	w.mu.Lock()
	now := time.Now()
	if _, _, ok := w.evictable(now); !ok {
		w.mu.Unlock()
		return false
	}
	w.closing.Store(true)
	w.evicted = true
	stdin := w.stdin
	grace := max(w.pool.grace, w.delivered.Add(filingGrace).Sub(now))
	w.mu.Unlock()
	select {
	case <-w.ready:
		w.killAfter(grace)
		if stdin != nil {
			// Not waited for: a busy worker may have stopped reading in the
			// middle of a line, which ends only when it is killed.
			go w.closeStdin(stdin)
		}
	default:
	}
	return true
}

// killAfter kills the worker unless it exits within wait, or, while a rule of
// its user's is forwarding a message, until that ends, drainLimit at most: cut
// short, the message could be out and go again.
func (w *worker) killAfter(wait time.Duration) {
	w.mu.Lock()
	process := w.process
	w.mu.Unlock()
	if process == nil {
		return
	}
	go func() {
		closed := time.Now()
		timer := time.NewTimer(wait)
		defer timer.Stop()
		for {
			select {
			case <-w.exited:
				return
			case <-timer.C:
			}
			w.mu.Lock()
			forwarding := w.forwarding > 0
			w.mu.Unlock()
			if after := time.Since(closed); !forwarding || after >= drainLimit {
				log.Printf("worker %s: still running %s after it was closed; killed", shortUser(w.user), after.Round(time.Millisecond))
				_ = process.Kill()
				return
			}
			// Another may make room sooner.
			w.pool.slotMu.Lock()
			w.pool.settleEviction(w)
			w.pool.slotMu.Unlock()
			timer.Reset(100 * time.Millisecond)
		}
	}()
}

// close closes the worker's stdin: it finishes what it was asked, then exits.
// Unless forced, a worker that got a request meanwhile stays.
func (w *worker) close(force bool) {
	w.mu.Lock()
	if w.closing.Load() || (!force && w.inflight > 0) {
		w.mu.Unlock()
		return
	}
	w.closing.Store(true)
	stdin := w.stdin
	w.mu.Unlock()
	// Not ready yet, its stdin is closed once it is (run); closing it before
	// would cut off its bootstrap.
	select {
	case <-w.ready:
		w.killAfter(drainLimit)
		if stdin != nil {
			w.closeStdin(stdin)
		}
	default:
	}
}

// workerHome is the worker's own folder in the user's profile, all of it the
// worker may write: the profile's other files are the gateway's records of
// the user (user.json, vault.json, background.json, push.json), which a
// worker must neither change nor replace.
func workerHome(profile string) string { return filepath.Join(profile, "core") }

// workerFamily is the store a file of a worker's belongs to, kept in the
// profile itself by gateways before workerHome: its database or its archive,
// with SQLite's companions (-wal, -shm, -journal), or its keyring or
// configuration folder. Empty for the rest: the gateway's own files, and
// copies an administrator or the core made (meron.db.bak-…), which a worker
// needs not and which stay where they are.
func workerFamily(name string) string {
	for _, family := range []string{"meron.db", "archive.db"} {
		for _, suffix := range []string{"", "-wal", "-shm", "-journal"} {
			if name == family+suffix {
				return family
			}
		}
	}
	if name == "keyring" || name == "config" {
		return name
	}
	return ""
}

// moveWorkerFiles moves into workerHome what workers kept in the profile
// before it, with no worker of the user running. A database moves with its
// companions, and last: one interrupted is finished next time, and a
// database is never paired with another's journal. One already in
// workerHome is the worker's: the profile's copy, all of its family, stays
// for the administrator to look at.
func moveWorkerFiles(profile string) error {
	home := workerHome(profile)
	if err := os.Mkdir(home, 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return err
	}
	// A folder, not a link: a worker from before could write the profile,
	// and with it put one there for files to be moved through.
	if info, err := os.Lstat(home); err != nil {
		return err
	} else if !info.IsDir() {
		return fmt.Errorf("%s is not a folder: move it away", home)
	}
	entries, err := os.ReadDir(profile)
	if err != nil {
		return err
	}
	families := map[string][]string{}
	for _, entry := range entries {
		if family := workerFamily(entry.Name()); family != "" {
			families[family] = append(families[family], entry.Name())
		}
	}
	moved := false
	for family, names := range families {
		if _, err := os.Lstat(filepath.Join(home, family)); err == nil {
			log.Printf("profile %s: %s is in both it and core/; core/'s is used, the other left as it is", filepath.Base(profile), family)
			continue
		} else if !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		// The database (or folder) itself last.
		slices.SortFunc(names, func(a, b string) int {
			return cmp.Compare(boolInt(a == family), boolInt(b == family))
		})
		for _, name := range names {
			if err := os.Rename(filepath.Join(profile, name), filepath.Join(home, name)); err != nil {
				return err
			}
			moved = true
		}
	}
	if moved {
		for _, dir := range []string{home, profile} {
			if err := syncDir(dir); err != nil {
				return err
			}
		}
	}
	return nil
}

func boolInt(b bool) int {
	if b {
		return 1
	}
	return 0
}

// workerEnv points a worker at its own folder and cache, and at nothing
// else of the gateway's environment: its temporary files too go in its
// cache, which its sandbox lets it write, not in the folder all share. Its
// sandbox is told what no rule of it may let it read: the master key, the
// TLS key (not its certificate, which is public), and the folders of every
// user's data and cache.
func workerEnv(profile, cache string, cfg Config) ([]string, error) {
	mediaCap := cfg.MediaCap
	env := []string{
		"PATH=/usr/bin:/bin",
		"HOME=" + profile,
		"XDG_CONFIG_HOME=" + filepath.Join(profile, "config"),
		"XDG_CACHE_HOME=" + filepath.Join(cache, "cache"),
		"MERON_CORE_DB=" + filepath.Join(profile, "meron.db"),
		"MERON_ARCHIVE_DB=" + filepath.Join(profile, "archive.db"),
		"MERON_MEDIA_DIR=" + filepath.Join(cache, "media"),
		"MERON_SECURE_MEDIA_DIR=" + filepath.Join(cache, "secure-media"),
		"MERON_MEDIA_CAP=" + strconv.FormatInt(mediaCap, 10),
		// Feed images are left on their sites, which the app loads them from:
		// one refresh of many feeds would fill the cache. Icons are kept.
		"MERON_FEED_IMAGES=off",
		"MERON_FEED_MEDIA_CAP=" + strconv.FormatInt(mediaCap/4, 10),
		"MERON_KEYRING=off",
		"MERON_WORKER=1",
		"TMPDIR=" + filepath.Join(cache, "tmp"),
	}
	if cfg.WorkerMemory > 0 {
		env = append(env, "MERON_WORKER_MEMORY="+strconv.FormatInt(cfg.WorkerMemory, 10))
	}
	if brokered {
		env = append(env, "MERON_WORKER_NET="+strconv.Itoa(brokerFD))
	}
	if cfg.NoWorkerSandbox {
		return append(env, "MERON_WORKER_SANDBOX=off"), nil
	}
	if cfg.RequireWorkerSandbox {
		env = append(env, "MERON_WORKER_SANDBOX=required")
	}
	// Checked at start (main) too, but a key's link may have changed since:
	// a worker is never told less than all, or not started.
	private, err := privatePaths(cfg)
	if err != nil {
		return nil, err
	}
	return append(env, "MERON_WORKER_PRIVATE="+strings.Join(private, "\n")), nil
}

// privatePaths are the paths a worker's sandbox must not let it read, one a
// line for MERON_WORKER_PRIVATE; an error for one that can't be a line, so
// the gateway doesn't start with a sandbox that would not check it.
func privatePaths(cfg Config) ([]string, error) {
	if cfg.NoWorkerSandbox {
		return nil, nil
	}
	var private []string
	// The users' folder too, which may lead elsewhere than the data's.
	users := ""
	if cfg.Data != "" {
		users = filepath.Join(cfg.Data, "users")
	}
	for i, path := range []string{cfg.MasterKey, cfg.TLSKey, cfg.Data, cfg.Cache, users} {
		if path == "" {
			continue
		}
		abs, err := filepath.Abs(path)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", path, err)
		}
		// Where the path leads, as the gateway goes there: a key's opened
		// as given (a link followed by ".." is not where cleaning says); the
		// folders' paths are cleaned first (filepath.Join) by every user of
		// them.
		reached := path
		if i >= 2 {
			reached = abs
		}
		if resolved, err := filepath.EvalSymlinks(reached); err == nil {
			if abs, err = filepath.Abs(resolved); err != nil {
				return nil, fmt.Errorf("%s: %w", path, err)
			}
		}
		if strings.ContainsRune(abs, '\n') {
			return nil, fmt.Errorf("%q: workers' sandbox takes no path with a line break: rename it, or set MERON_SERVER_WORKER_SANDBOX=off", path)
		}
		private = append(private, abs)
	}
	return private, nil
}

// checkSandbox reports why a worker can't have the whole of its sandbox, where
// the administrator requires it: before the gateway serves anyone, rather than
// as each worker fails to start.
func checkSandbox(cfg Config) error {
	if !cfg.RequireWorkerSandbox {
		return nil
	}
	if !brokered {
		return errors.New("MERON_SERVER_WORKER_SANDBOX=required: workers have a sandbox on Linux only")
	}
	folder := filepath.Join(cfg.Cache, "sandbox-check")
	defer func() { _ = removeTree(folder) }()
	env, err := workerEnv(filepath.Join(folder, "home"), filepath.Join(folder, "cache"), cfg)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.Background(), startTimeout)
	defer cancel()
	cmd := exec.CommandContext(ctx, cfg.Core)
	cmd.Env = append(env, "MERON_WORKER_CHECK=1")
	out, err := cmd.CombinedOutput()
	if err != nil {
		return fmt.Errorf("MERON_SERVER_WORKER_SANDBOX=required: %w: %s", err, strings.TrimSpace(string(out)))
	}
	// An older core knows no such check, and ends as well.
	if !strings.Contains(string(out), "sandboxed") {
		return errors.New("MERON_SERVER_WORKER_SANDBOX=required: this meron-core is older than the gateway: update both")
	}
	return nil
}

type prefixWriter struct{ prefix string }

func (p *prefixWriter) Write(b []byte) (int, error) {
	for _, line := range splitLines(b) {
		log.Print(p.prefix + line)
	}
	return len(b), nil
}

func splitLines(b []byte) []string {
	var out []string
	start := 0
	for i, c := range b {
		if c == '\n' {
			if i > start {
				out = append(out, string(b[start:i]))
			}
			start = i + 1
		}
	}
	if start < len(b) {
		out = append(out, string(b[start:]))
	}
	return out
}

// sentKey carries a func to call once a request is written to the worker.
type sentKey struct{}

// withSent has a call made with ctx call sent once its request has reached
// the worker: its bytes are the worker's from then on.
func withSent(ctx context.Context, sent func()) context.Context {
	return context.WithValue(ctx, sentKey{}, sent)
}

// perUser bounds what each user may have going at once.
type perUser struct {
	mu    sync.Mutex
	max   int
	count map[string]int
}

func newPerUser(max int) *perUser { return &perUser{max: max, count: map[string]int{}} }

// take counts one more for user, unless they have max going; done counts it
// finished.
func (p *perUser) take(user string) (done func(), ok bool) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.count[user] >= p.max {
		return nil, false
	}
	p.count[user]++
	var once sync.Once
	return func() {
		once.Do(func() {
			p.mu.Lock()
			defer p.mu.Unlock()
			if p.count[user]--; p.count[user] <= 0 {
				delete(p.count, user)
			}
		})
	}, true
}

// running reports whether user has a worker.
func (p *Pool) running(user string) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	_, ok := p.live[user]
	return ok
}

// closeStdin closes the worker's stdin between lines, never in the middle
// of one being written. Never called with w.mu held: a write waits on the
// worker reading, which waits on its stdout being drained, which takes w.mu.
func (w *worker) closeStdin(stdin io.WriteCloser) {
	w.writeMu.Lock()
	defer w.writeMu.Unlock()
	_ = stdin.Close()
}
