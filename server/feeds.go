package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"
)

// Feed accounts hold no credentials, so the gateway keeps none of them: a
// user's are in their worker's store alone, which adds, fetches and removes
// them. The worker reaches a feed as it does any host, through the broker, so
// on public addresses only unless the administrator allows others
// (hosts.go).
//
// Feeds are fetched whether or not an app of the user's is open, by each
// account's sync interval, which the worker goes by: the gateway keeps when
// each user's next are due, and has their worker fetch them then. What came is
// pushed to their devices as new mail is (workerEvent). It takes no mailbox's
// secrets, so for a user whose credentials aren't kept for background work
// (background.go) none are: their worker is started without (noCredentials).

// feedCommands are the commands for whole feed accounts that the worker runs
// for a client, besides those for one feed, which the core's manifest lists
// (workerCommands). An account.remove of a feed account is the worker's too
// (namesFeedAccount).
var feedCommands = map[string]bool{
	"account.addRSS": true,
	// The document itself goes and comes, no file.
	"rss.importOpml": true,
	"rss.exportOpml": true,
}

// feedAccountPrefix starts the id of every feed account and of no other
// (new_account_id in meron-core/src/rss.rs).
const feedAccountPrefix = "rss-"

// feedAccountParam is the account an account.remove names, as the worker reads
// it: by account, then id.
func feedAccountParam(params json.RawMessage) string {
	var named struct {
		Account *string `json:"account"`
		ID      string  `json:"id"`
	}
	if json.Unmarshal(params, &named) != nil {
		return ""
	}
	if named.Account != nil {
		return *named.Account
	}
	return named.ID
}

// editsFeeds are the commands that change which feeds an account shows, or how,
// with no event of the worker's: its answer goes to the app that asked alone.
var editsFeeds = map[string]bool{
	"rss.importOpml":    true,
	"rss.addFeed":       true,
	"rss.removeFeed":    true,
	"rss.moveFeed":      true,
	"rss.renameFeed":    true,
	"rss.setFeedFolder": true,
	"rss.feedSettings":  true,
}

// readsFeedSettings reports whether a request only reads a feed's settings,
// which the command that writes them does without any.
func readsFeedSettings(method string, params json.RawMessage) bool {
	var given struct {
		Settings json.RawMessage `json:"settings"`
	}
	return method == "rss.feedSettings" && json.Unmarshal(params, &given) == nil &&
		(len(given.Settings) == 0 || string(given.Settings) == "null")
}

// editedFeedAccounts are the accounts params of one of editsFeeds name: the
// account, or a feed's (<account>#rss#<feed>), and the one it moves to.
func editedFeedAccounts(params json.RawMessage) []string {
	var named struct {
		Account         string `json:"account"`
		AccountID       string `json:"account_id"`
		ThreadID        string `json:"thread_id"`
		TargetAccount   string `json:"target_account"`
		TargetAccountID string `json:"target_account_id"`
	}
	_ = json.Unmarshal(params, &named)
	of, _, _ := strings.Cut(named.ThreadID, "#")
	var accounts []string
	for _, account := range []string{named.Account, named.AccountID, of, named.TargetAccount, named.TargetAccountID} {
		if strings.HasPrefix(account, feedAccountPrefix) && !slices.Contains(accounts, account) {
			accounts = append(accounts, account)
		}
	}
	return accounts
}

// announceFeeds has the user's open apps read accounts' feeds again, as they do
// once a sync of theirs ends.
func (s *Server) announceFeeds(user string, accounts []string) {
	for _, account := range accounts {
		line, _ := json.Marshal(map[string]any{
			"event":  "mail.synced",
			"detail": map[string]string{"account": account, "folder": "inbox"},
		})
		s.events.publish(user, line)
	}
}

// namesFeedAccount reports whether an account.remove is of a feed account.
func namesFeedAccount(params json.RawMessage) bool {
	return strings.HasPrefix(feedAccountParam(params), feedAccountPrefix)
}

// addedFeedAccount is the id of the account an account.addRSS answered with.
func addedFeedAccount(result json.RawMessage) string {
	var added struct {
		Account struct {
			ID string `json:"id"`
		} `json:"account"`
	}
	_ = json.Unmarshal(result, &added)
	return added.Account.ID
}

const (
	// feedsRun is the worker's command that fetches the feeds due, and says
	// when the next are (meron-core/src/sidecar/spawn.rs), never a client's.
	feedsRun = "worker.feedsRun"
	// feedsPause is the least time between two runs of one user's: with more
	// due than one has time for, or nothing to show for the last.
	feedsPause = time.Minute
	// feedsSettle is how long after a change to a user's feeds, or an app of
	// theirs opening, their worker is asked: the app comes first.
	feedsSettle = 5 * time.Second
	// feedsNotAllowed is how long until it is seen again whether the gateway
	// may work in the background for a user it may not.
	feedsNotAllowed = time.Hour
	// maxFeedsRuns bounds how many users' feeds are fetched at once.
	maxFeedsRuns = 4
)

// changesFeeds are the commands that may change when a user's feeds are due,
// besides an account.remove of a feed account.
var changesFeeds = map[string]bool{
	"account.addRSS":             true,
	"account.setRSSSyncInterval": true,
	"rss.importOpml":             true,
	"rss.addFeed":                true,
	"rss.removeFeed":             true,
	"rss.moveFeed":               true,
	"rss.feedSettings":           true,
}

// Feeds keeps when each user's feeds are due, in memory and, for those who
// have any, in users/<id>/feeds.json, sealed under the record key for a
// purpose of its own (feeds:<id>).
type Feeds struct {
	data string
	keys *Keys
	mu   sync.Mutex
	// byUser has the users with feeds, or to be asked whether they have.
	byUser map[string]*feedsState
	// open counts each user's open apps, by session.
	open map[string]map[*Session]int
	// wake has the scheduler look again; turns are maxFeedsRuns.
	wake  chan struct{}
	turns chan struct{}
	// settle and pause are feedsSettle and feedsPause; shorter in tests.
	settle, pause time.Duration
}

type feedsState struct {
	// at is when the user's worker is to be asked next.
	at time.Time
	// busy is set while it is; changed, if something changed meanwhile.
	busy, changed bool
	failures      int
	// opened is set once an app of theirs opened, or opened its event stream
	// again, till it is told to read the feeds: what came while it was away it
	// never heard of, and doesn't ask for.
	opened bool
	// saved is the due time on disk, 0 for none.
	saved int64
}

// feedsFile is feeds.json, opened.
type feedsFile struct {
	Due int64 `json:"due"`
}

func newFeeds(data string, keys *Keys) *Feeds {
	return &Feeds{
		data:   data,
		keys:   keys,
		byUser: map[string]*feedsState{},
		open:   map[string]map[*Session]int{},
		wake:   make(chan struct{}, 1),
		turns:  make(chan struct{}, maxFeedsRuns),
		settle: feedsSettle,
		pause:  feedsPause,
	}
}

func (f *Feeds) path(user string) string {
	return filepath.Join(profileDir(f.data, user), "feeds.json")
}

// load reads who has feeds, as the gateway starts. One whose file can't be
// read is due at once: their worker knows better.
func (f *Feeds) load() error {
	paths, err := userFiles(f.data, "feeds.json")
	if err != nil {
		return err
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	for _, path := range paths {
		user := filepath.Base(filepath.Dir(path))
		var file feedsFile
		sealed, err := os.ReadFile(path)
		if err == nil {
			var plain []byte
			if plain, err = f.keys.open(sealed, "feeds:"+user); err == nil {
				err = json.Unmarshal(plain, &file)
			}
		}
		if err != nil {
			log.Printf("feeds of %s: %v; asking their worker", shortUser(user), err)
			file = feedsFile{}
		}
		f.byUser[user] = &feedsState{at: time.Unix(file.Due, 0), saved: file.Due}
	}
	return nil
}

// save writes when user's feeds are due, or that they have none. Called with
// f.mu held.
func (f *Feeds) save(user string, state *feedsState, due *int64) error {
	if due == nil {
		if err := os.Remove(f.path(user)); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		state.saved = 0
		return nil
	}
	if *due == state.saved {
		return nil
	}
	plain, err := json.Marshal(feedsFile{Due: *due})
	if err != nil {
		return err
	}
	sealed, err := f.keys.seal(plain, "feeds:"+user)
	if err != nil {
		return err
	}
	if err := writeFileAtomic(f.path(user), sealed); err != nil {
		return err
	}
	state.saved = *due
	return nil
}

func (f *Feeds) nudge() {
	select {
	case f.wake <- struct{}{}:
	default:
	}
}

// changed has user's worker asked soon, after a change to their feeds, and
// notes it on disk until the worker has answered: a gateway that restarts
// meanwhile knows of their feeds.
func (f *Feeds) changed(user string) {
	if f == nil {
		return
	}
	f.ask(user)
	f.mu.Lock()
	defer f.mu.Unlock()
	state := f.byUser[user]
	if state == nil {
		return
	}
	now := time.Now().Unix()
	if state.saved != 0 && state.saved <= now {
		return
	}
	if err := f.save(user, state, &now); err != nil {
		log.Printf("feeds of %s: %v", shortUser(user), err)
	}
}

// ask has user's worker asked soon.
func (f *Feeds) ask(user string) {
	if f == nil {
		return
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	at := time.Now().Add(f.settle)
	state := f.byUser[user]
	if state == nil {
		state = &feedsState{at: at}
		f.byUser[user] = state
	}
	if state.busy {
		state.changed = true
		return
	}
	state.failures = 0
	if at.Before(state.at) {
		state.at = at
	}
	f.nudge()
}

// attach counts an open app of s; the returned func counts it closed. The
// user's worker is asked then too: their feeds may have come with a backup.
func (f *Feeds) attach(s *Session) (detach func()) {
	if f == nil {
		return func() {}
	}
	f.mu.Lock()
	if f.open[s.User] == nil {
		f.open[s.User] = map[*Session]int{}
	}
	f.open[s.User][s]++
	f.mu.Unlock()
	f.ask(s.User)
	f.setOpened(s.User, true)
	return func() {
		f.mu.Lock()
		defer f.mu.Unlock()
		if f.open[s.User][s]--; f.open[s.User][s] <= 0 {
			delete(f.open[s.User], s)
		}
		if len(f.open[s.User]) == 0 {
			delete(f.open, s.User)
		}
	}
}

// setOpened notes whether an app of user's is to be told to read the feeds,
// and returns whether one was.
func (f *Feeds) setOpened(user string, opened bool) (was bool) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if state := f.byUser[user]; state != nil {
		was, state.opened = state.opened, opened
	}
	return was
}

// session is one of user's sessions with an app open, nil with none.
func (f *Feeds) session(user string) *Session {
	f.mu.Lock()
	defer f.mu.Unlock()
	for s := range f.open[user] {
		select {
		case <-s.Ended():
		default:
			return s
		}
	}
	return nil
}

// next is when the scheduler has something to do at the latest, and the users
// whose workers are to be asked now, marked as being asked.
func (f *Feeds) next(now time.Time) (wait time.Duration, due []string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	// Bounded, for a clock set anew or a machine that was suspended.
	wait = time.Minute
	for user, state := range f.byUser {
		if state.busy {
			continue
		}
		if !state.at.After(now) {
			state.busy = true
			due = append(due, user)
			continue
		}
		wait = min(wait, state.at.Sub(now))
	}
	return wait, due
}

// ran takes up when user's feeds are due next, nil for never: they have none.
func (f *Feeds) ran(user string, next *int64) {
	f.mu.Lock()
	defer f.mu.Unlock()
	defer f.nudge()
	state := f.byUser[user]
	if state == nil {
		return
	}
	now := time.Now()
	changed := state.changed
	// What the worker said before a change since is out of date.
	if !changed {
		if err := f.save(user, state, next); err != nil {
			// Known here still, until the gateway restarts.
			log.Printf("feeds of %s: %v", shortUser(user), err)
		}
	}
	state.busy, state.changed, state.failures = false, false, 0
	switch {
	case changed:
		state.at = now.Add(f.settle)
	case next == nil:
		delete(f.byUser, user)
	default:
		state.at = time.Unix(*next, 0)
		if soonest := now.Add(f.pause); state.at.Before(soonest) {
			state.at = soonest
		}
	}
}

// later has user's worker asked again after wait, or as something changes.
func (f *Feeds) later(user string, wait time.Duration) {
	f.mu.Lock()
	defer f.mu.Unlock()
	defer f.nudge()
	state := f.byUser[user]
	if state == nil {
		return
	}
	if state.changed {
		wait = min(wait, f.settle)
	}
	state.busy, state.changed = false, false
	state.at = time.Now().Add(wait)
}

// failed has user's worker asked again later, longer each time.
func (f *Feeds) failed(user string) {
	f.mu.Lock()
	failures := 0
	if state := f.byUser[user]; state != nil {
		failures = state.failures
		state.failures++
	}
	f.mu.Unlock()
	f.later(user, outboxRetry(failures))
}

// runFeeds has users' feeds fetched as they fall due, until ctx ends. With
// background work off, open apps ask for them as they do for mail.
func (s *Server) runFeeds(ctx context.Context) {
	if s.feeds == nil || !s.cfg.Background {
		return
	}
	for {
		wait, due := s.feeds.next(time.Now())
		for _, user := range due {
			go func() {
				select {
				case s.feeds.turns <- struct{}{}:
				case <-ctx.Done():
					return
				}
				defer func() { <-s.feeds.turns }()
				s.fetchFeeds(user)
			}()
		}
		timer := time.NewTimer(wait)
		select {
		case <-ctx.Done():
			timer.Stop()
			return
		case <-s.feeds.wake:
			timer.Stop()
		case <-timer.C:
		}
	}
}

// fetchFeeds has user's worker fetch the feeds due, and notes when the next
// are.
func (s *Server) fetchFeeds(user string) {
	allowed, err := s.users.backgroundAllowed(user, s.cfg.Background)
	if err == nil && !allowed {
		s.feeds.later(user, feedsNotAllowed)
		return
	}
	var next *int64
	var accounts []string
	// Before the worker is asked: an app that opens meanwhile is told next time.
	opened := s.feeds.setOpened(user, false)
	if err == nil {
		next, accounts, err = s.askFeeds(user)
	}
	if err != nil {
		if opened {
			s.feeds.setOpened(user, true)
		}
		if !errors.Is(err, errBusy) && !errors.Is(err, errSignedOut) {
			log.Printf("feeds of %s: %v; trying again", shortUser(user), err)
		}
		s.feeds.failed(user)
		return
	}
	s.feeds.ran(user, next)
	if opened {
		s.announceFeeds(user, accounts)
	}
}

// feedsSession is what user's worker is asked for feeds as: an open app of
// theirs, or the background's; without credentials if none are kept.
func (s *Server) feedsSession(user string) *Session {
	if session := s.feeds.session(user); session != nil {
		return session
	}
	session := &Session{User: user, Credentials: noCredentials{}, ended: s.neverEnded}
	if s.background.has(user) {
		session.Credentials = s.background.credentials(user)
	}
	return session
}

// askFeeds has user's worker fetch the feeds due, and returns when the next
// are, nil for never, and the accounts they are in.
func (s *Server) askFeeds(user string) (*int64, []string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), callTimeout(feedsRun))
	defer cancel()
	raw, err := s.pool.Call(ctx, s.feedsSession(user), feedsRun, nil)
	s.pool.closeBare(user)
	if err != nil {
		return nil, nil, err
	}
	var answer struct {
		Next     json.RawMessage `json:"next"`
		Accounts []string        `json:"accounts"`
	}
	// Its absence isn't having no feeds: only a null says that.
	if err := json.Unmarshal(raw, &answer); err != nil || len(answer.Next) == 0 {
		return nil, nil, fmt.Errorf("%s: unexpected answer", feedsRun)
	}
	var next *int64
	if err := json.Unmarshal(answer.Next, &next); err != nil {
		return nil, nil, fmt.Errorf("%s: %w", feedsRun, err)
	}
	return next, answer.Accounts, nil
}
