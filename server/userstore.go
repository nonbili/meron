package main

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"time"
)

// User is a gateway user's record: an id of the server's own, which names
// their profile folder, the mail accounts their store holds, and for a user
// of the gateway's own (MERON_SERVER_SIGNIN=local) how they sign in. A
// sign-in leads to it through the sign-in index; other ways to sign in (a
// device token) can lead to the same user later.
type User struct {
	ID       string        `json:"id"`
	Created  time.Time     `json:"created"`
	Accounts []MailAccount `json:"accounts"`
	// Shared are the IDs of the shared mailboxes the user may be in, their
	// own and others': the mailboxes say whether they are (mailboxes.go).
	Shared []string    `json:"shared,omitempty"`
	Login  *LocalLogin `json:"login,omitempty"`
	// OIDC is set for a user who signs in at a provider
	// (MERON_SERVER_SIGNIN=oidc).
	OIDC *OIDCLogin `json:"oidc,omitempty"`
	// Background says whether the gateway may work for the user while none
	// of their sessions is around (background.go); unset, the server's
	// setting (MERON_SERVER_BACKGROUND) decides.
	Background *bool `json:"background,omitempty"`
}

// backgroundAllowed reports whether the gateway may work for user in the
// background: as their record says, or by fallback, the server's setting.
func (u *Users) backgroundAllowed(user string, fallback bool) (bool, error) {
	if !fallback {
		// Off for the server is off for everyone.
		return false, nil
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	record, err := u.load(user)
	if err != nil {
		return false, err
	}
	if record.Background != nil {
		return *record.Background, nil
	}
	return fallback, nil
}

// Users keeps the records on disk, beside the profiles:
//
//	signins/<key>       the id of the user a sign-in leads to, under a keyed
//	                    hash of the address, so file names give no address away
//	users/<id>/user.json the record, sealed with a key derived from the master
//	                    key, since it holds the addresses
//	mailboxes/<id>/mailbox.json a shared mailbox, sealed likewise (mailboxes.go)
//
// One gateway process owns the data folder; the lock orders its sign-ins.
type Users struct {
	data string
	keys *Keys
	now  func() time.Time
	mu   sync.Mutex
	// maxMailboxes bounds each user's mailboxes, the one they sign in with
	// among them (Config.MaxMailboxes).
	maxMailboxes int
	// iterations is vaultIterations and loginIterations unless set; fewer
	// in tests.
	iterations int
}

func newUsers(data string, keys *Keys) *Users {
	return &Users{data: data, keys: keys, now: time.Now, maxMailboxes: defaultMaxMailboxes}
}

var validUserID = regexp.MustCompile(`^[0-9a-f]{32}$`)

// signIn returns the user an IMAP sign-in as email leads to, creating them on
// their first sign-in, with the mailbox they signed in with as account
// mailAccount on the administrator's current servers.
func (u *Users) signIn(cfg Config, email string) (*User, error) {
	return u.resolve(cfg, email, true, "")
}

// errNoUser is a sign-in that leads to no user.
var errNoUser = errors.New("no such user")

// find returns the user email already signs in as, as signIn does, if that
// is user (errNoUser otherwise), and creates or changes no one else: for a
// session of user's brought back without the password checked.
func (u *Users) find(cfg Config, email, user string) (*User, error) {
	switch cfg.SignIn {
	case signInLocal:
		return u.localUser(normalizeUserName(email), user)
	case signInOIDC:
		return u.findOIDC(cfg.OIDC.Issuer, user)
	}
	return u.resolve(cfg, email, false, user)
}

// resolve returns the user email signs in as, creating them if create, and
// failing with errNoUser unless it is want, when want is given.
func (u *Users) resolve(cfg Config, email string, create bool, want string) (*User, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	index := filepath.Join(u.data, "signins", u.keys.signInKey("imap:"+mailboxIdentity(email)))
	var user *User
	raw, err := os.ReadFile(index)
	switch {
	case err == nil:
		id := strings.TrimSpace(string(raw))
		if !validUserID.MatchString(id) {
			return nil, fmt.Errorf("sign-in index: bad user id")
		}
		if want != "" && id != want {
			return nil, errNoUser
		}
		if user, err = u.load(id); err != nil {
			return nil, err
		}
	case errors.Is(err, fs.ErrNotExist) && !create:
		return nil, errNoUser
	case errors.Is(err, fs.ErrNotExist):
		if user, err = u.create(email); err != nil {
			return nil, err
		}
		if err := writeFileAtomic(index, []byte(user.ID+"\n")); err != nil {
			return nil, err
		}
	default:
		return nil, err
	}
	if signedIn(user, cfg, email) {
		if err := u.save(user); err != nil {
			return nil, err
		}
	}
	return user, nil
}

// create makes the record of a user signing in for the first time. One who
// signed in before records existed keeps the id their profile folder was
// named by, so their store still opens.
func (u *Users) create(email string) (*User, error) {
	id := userID(email)
	if _, err := os.Stat(profileDir(u.data, id)); errors.Is(err, fs.ErrNotExist) {
		random := make([]byte, 16)
		if _, err := rand.Read(random); err != nil {
			return nil, err
		}
		id = hex.EncodeToString(random)
	} else if err != nil {
		return nil, err
	}
	user := &User{ID: id, Created: u.now().UTC()}
	if err := u.save(user); err != nil {
		return nil, err
	}
	return user, nil
}

// signedIn makes the sign-in mailbox account mailAccount, on the configured
// servers, which the administrator may have changed since, and so every
// account where mailboxes are on those servers only; it reports whether the
// record changed. The name is set once: after that it is the user's, kept in
// their store.
func signedIn(user *User, cfg Config, email string) bool {
	changed := onConfiguredServers(user, cfg)
	found := false
	for i := range user.Accounts {
		account := &user.Accounts[i]
		if account.ID == mailAccount {
			found = true
			if account.Email != email {
				account.Email = email
				changed = true
			}
		}
	}
	if !found {
		// First, as it always was: the account a user's store opens with.
		user.Accounts = append(signedInAccounts(cfg, email), user.Accounts...)
		changed = true
	}
	return changed
}

// onConfiguredServers puts the user's accounts that must be on the
// configured servers there: the sign-in mailbox, and every one where
// mailboxes are on those servers only. It reports whether that changed any.
func onConfiguredServers(user *User, cfg Config) bool {
	changed := false
	for i := range user.Accounts {
		account := &user.Accounts[i]
		onConfigured := account.ID == mailAccount || cfg.MailboxHosts != mailboxHostsAny
		if onConfigured && (account.IMAP != cfg.IMAP || account.SMTP != cfg.SMTP || account.Username != "") {
			account.Username = ""
			account.IMAP, account.SMTP = cfg.IMAP, cfg.SMTP
			changed = true
		}
	}
	return changed
}

// reconcile puts user's accounts on the servers the configuration has now,
// as a sign-in would: for work done for them before they sign in again, so
// their passwords go to no server the administrator has left.
func (u *Users) reconcile(cfg Config, user string) error {
	u.mu.Lock()
	defer u.mu.Unlock()
	record, err := u.load(user)
	if err != nil {
		return err
	}
	if !onConfiguredServers(record, cfg) {
		return nil
	}
	return u.save(record)
}

func (u *Users) recordPath(id string) string {
	return filepath.Join(profileDir(u.data, id), "user.json")
}

func (u *Users) load(id string) (*User, error) {
	sealed, err := os.ReadFile(u.recordPath(id))
	if err != nil {
		return nil, fmt.Errorf("user record: %w", err)
	}
	plain, err := u.keys.open(sealed, id)
	if err != nil {
		return nil, fmt.Errorf("user record: %w", err)
	}
	var user User
	if err := json.Unmarshal(plain, &user); err != nil {
		return nil, fmt.Errorf("user record: %w", err)
	}
	if user.ID != id {
		return nil, fmt.Errorf("user record: id doesn't match its folder")
	}
	return &user, nil
}

func (u *Users) save(user *User) error {
	plain, err := json.Marshal(user)
	if err != nil {
		return err
	}
	sealed, err := u.keys.seal(plain, user.ID)
	if err != nil {
		return err
	}
	return writeFileAtomic(u.recordPath(user.ID), sealed)
}

// signInKey names a sign-in in the index without giving it away.
func (k *Keys) signInKey(signIn string) string {
	mac := hmac.New(sha256.New, k.master)
	mac.Write([]byte("meron-signin:" + signIn))
	return hex.EncodeToString(mac.Sum(nil))
}

// logTag is a short tag for name in the log: the same for one name, so
// attempts at one account show as such, and no clue to the name without the
// master key.
func (k *Keys) logTag(name string) string {
	mac := hmac.New(sha256.New, k.master)
	mac.Write([]byte("meron-log-name:" + name))
	return "#" + hex.EncodeToString(mac.Sum(nil)[:4])
}

// recordAEAD seals user records under a key of their own, derived from the
// master key.
func (k *Keys) recordAEAD() (cipher.AEAD, error) {
	mac := hmac.New(sha256.New, k.master)
	mac.Write([]byte("meron-user-record"))
	block, err := aes.NewCipher(mac.Sum(nil))
	if err != nil {
		return nil, err
	}
	return cipher.NewGCM(block)
}

// seal encrypts plain for the user id, which binds it to that user's folder:
// a record copied into another user's folder doesn't open.
func (k *Keys) seal(plain []byte, id string) ([]byte, error) {
	aead, err := k.recordAEAD()
	if err != nil {
		return nil, err
	}
	return sealAEAD(aead, plain, []byte(id))
}

func (k *Keys) open(sealed []byte, id string) ([]byte, error) {
	aead, err := k.recordAEAD()
	if err != nil {
		return nil, err
	}
	return openAEAD(aead, sealed, []byte(id))
}

// sealAEAD encrypts plain under a fresh random nonce, which it puts first.
func sealAEAD(aead cipher.AEAD, plain, data []byte) ([]byte, error) {
	nonce := make([]byte, aead.NonceSize())
	if _, err := rand.Read(nonce); err != nil {
		return nil, err
	}
	return aead.Seal(nonce, nonce, plain, data), nil
}

func openAEAD(aead cipher.AEAD, sealed, data []byte) ([]byte, error) {
	if len(sealed) < aead.NonceSize() {
		return nil, errors.New("too short")
	}
	nonce, body := sealed[:aead.NonceSize()], sealed[aead.NonceSize():]
	return aead.Open(nil, nonce, body, data)
}

// writeFileAtomic replaces path with data, so a crash leaves the old file or
// the new one, never half of either. It returns once the file and every
// folder on its path are on disk: a record must be there before the index
// that points to it.
func writeFileAtomic(path string, data []byte) error {
	if err := mkdirAllSynced(filepath.Dir(path)); err != nil {
		return err
	}
	file, err := os.CreateTemp(filepath.Dir(path), ".tmp-*")
	if err != nil {
		return err
	}
	defer func() { _ = os.Remove(file.Name()) }()
	if _, err := file.Write(data); err != nil {
		_ = file.Close()
		return err
	}
	if err := file.Sync(); err != nil {
		_ = file.Close()
		return err
	}
	if err := file.Close(); err != nil {
		return err
	}
	if err := os.Rename(file.Name(), path); err != nil {
		return err
	}
	return syncDir(filepath.Dir(path))
}

// mkdirAllSynced makes dir and any missing parents, syncing the parent of
// each folder it makes, so the whole path is on disk once it returns.
func mkdirAllSynced(dir string) error {
	if _, err := os.Stat(dir); err == nil {
		return nil
	} else if !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	parent := filepath.Dir(dir)
	if parent != dir {
		if err := mkdirAllSynced(parent); err != nil {
			return err
		}
	}
	if err := os.Mkdir(dir, 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return err
	}
	return syncDir(parent)
}

func syncDir(dir string) error {
	file, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer func() { _ = file.Close() }()
	return file.Sync()
}
