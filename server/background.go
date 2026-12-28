package main

import (
	"bytes"
	"context"
	"crypto/aes"
	"crypto/cipher"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"sync"
)

// The gateway works for a user while none of their sessions is around (it
// watches their mail to push it to their devices) only with credentials of
// its own: their sessions' are sealed under tokens only the browser or the
// device holds. So for a user with background work, the gateway keeps a copy
// of their mailboxes' secrets that it can open by itself, in
// users/<id>/background.json: sealed under a key of the user's own, which
// is sealed under the master key. Anyone with the data folder and the
// master key can read it; deleting the file destroys it for good, and a new
// master key only re-seals the small keys. It is written from a session,
// which has every secret, when background work starts, and again as the user
// signs in or changes their mailboxes; it goes when their background work
// does, or the administrator turns background work off
// (MERON_SERVER_BACKGROUND=off).

// errNoBackground is a user whose secrets the gateway doesn't keep.
var errNoBackground = errors.New("no background credentials")

type Background struct {
	data string
	keys *Keys
	mu   sync.Mutex
	// shared gives the secret of a shared mailbox user is in, which is kept
	// with the mailbox and not here (mailboxes.go); errNotShared for others.
	shared func(user, account string) (json.RawMessage, error)
}

func newBackground(data string, keys *Keys) *Background {
	return &Background{data: data, keys: keys}
}

// backgroundFile is background.json: the user's key, sealed under the
// master key, and their secrets, sealed under it. Both are bound to the
// user's id, so neither opens copied into another user's folder.
type backgroundFile struct {
	Key     []byte `json:"key"`
	Secrets []byte `json:"secrets"`
}

func (b *Background) path(user string) string {
	return filepath.Join(profileDir(b.data, user), "background.json")
}

// wrapAEAD seals each user's key.
func (b *Background) wrapAEAD() (cipher.AEAD, error) {
	mac := hmac.New(sha256.New, b.keys.master)
	mac.Write([]byte("meron-background-wrap"))
	block, err := aes.NewCipher(mac.Sum(nil))
	if err != nil {
		return nil, err
	}
	return cipher.NewGCM(block)
}

// load is user's kept secrets by account. Called with b.mu held.
func (b *Background) load(user string) (map[string]json.RawMessage, error) {
	raw, err := os.ReadFile(b.path(user))
	if errors.Is(err, fs.ErrNotExist) {
		return nil, errNoBackground
	}
	if err != nil {
		return nil, err
	}
	var file backgroundFile
	if err := json.Unmarshal(raw, &file); err != nil {
		return nil, fmt.Errorf("background: %w", err)
	}
	wrap, err := b.wrapAEAD()
	if err != nil {
		return nil, err
	}
	key, err := openAEAD(wrap, file.Key, []byte("key:"+user))
	if err != nil {
		return nil, fmt.Errorf("background key: %w", err)
	}
	aead, err := vaultAEAD(key)
	if err != nil {
		return nil, err
	}
	plain, err := openAEAD(aead, file.Secrets, []byte("secrets:"+user))
	if err != nil {
		return nil, fmt.Errorf("background secrets: %w", err)
	}
	var secrets map[string]json.RawMessage
	if err := json.Unmarshal(plain, &secrets); err != nil {
		return nil, fmt.Errorf("background secrets: %w", err)
	}
	return secrets, nil
}

// write seals secrets as user's, under a fresh key: the old one goes with
// the old file. Called with b.mu held.
func (b *Background) write(user string, secrets map[string]json.RawMessage) error {
	key := make([]byte, 32)
	if _, err := rand.Read(key); err != nil {
		return err
	}
	plain, err := json.Marshal(secrets)
	if err != nil {
		return err
	}
	aead, err := vaultAEAD(key)
	if err != nil {
		return err
	}
	sealed, err := sealAEAD(aead, plain, []byte("secrets:"+user))
	if err != nil {
		return err
	}
	wrap, err := b.wrapAEAD()
	if err != nil {
		return err
	}
	wrapped, err := sealAEAD(wrap, key, []byte("key:"+user))
	if err != nil {
		return err
	}
	raw, err := json.Marshal(backgroundFile{Key: wrapped, Secrets: sealed})
	if err != nil {
		return err
	}
	return writeFileAtomic(b.path(user), raw)
}

// has reports whether the gateway keeps user's secrets.
func (b *Background) has(user string) bool {
	_, err := os.Stat(b.path(user))
	return err == nil
}

// secret is the kept secret of user's account.
func (b *Background) secret(user, account string) (json.RawMessage, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	// None kept at all (background work ended) is an error, not a mailbox
	// without a secret: a worker started on it must fail to start, not run
	// without passwords for whoever comes next.
	secrets, err := b.load(user)
	if err != nil {
		return nil, err
	}
	secret, ok := secrets[account]
	if !ok {
		return nil, errNoSecret
	}
	return secret, nil
}

// refresh keeps the secrets of user's accounts as creds, a session's, gives
// them, and reports whether that changed what was kept. An account whose
// secret the session doesn't have (an added mailbox in a vault sealed under
// an old password) keeps the one kept before; an account the user no longer
// has loses its.
func (b *Background) refresh(ctx context.Context, user string, accounts []MailAccount, creds Credentials) (bool, error) {
	if creds == nil {
		return false, errNoSecret
	}
	// Asked outside the lock: the first ask of a session derives its vault
	// key, which is slow on purpose.
	given := map[string]json.RawMessage{}
	accounts = slices.DeleteFunc(slices.Clone(accounts), func(account MailAccount) bool { return account.Shared != nil })
	for _, account := range accounts {
		secret, err := creds.Secrets(ctx, account.ID)
		if errors.Is(err, errNoSecret) {
			continue
		}
		if err != nil {
			return false, err
		}
		given[account.ID] = bytes.TrimSpace(secret)
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	old, err := b.load(user)
	if err != nil && !errors.Is(err, errNoBackground) {
		// Unreadable (a master key changed under it): start it afresh.
		old = nil
	}
	next := map[string]json.RawMessage{}
	for _, account := range accounts {
		given, ok := given[account.ID]
		kept, wasKept := old[account.ID]
		switch {
		case ok && wasKept && renewedLater(kept, given):
			// An OAuth mailbox's tokens a background worker renewed since
			// the session's were: newer (the refresh token may have been
			// replaced, the one before given up).
			next[account.ID] = kept
		case ok:
			next[account.ID] = given
		case wasKept:
			next[account.ID] = kept
		}
	}
	if err == nil && sameSecrets(old, next) {
		return false, nil
	}
	return true, b.write(user, next)
}

func sameSecrets(a, b map[string]json.RawMessage) bool {
	if len(a) != len(b) {
		return false
	}
	for id, secret := range a {
		if other, ok := b[id]; !ok || !bytes.Equal(secret, other) {
			return false
		}
	}
	return true
}

// renew replaces the secret kept for user's account by the one a worker
// renewed for grant, the refresh token it had, if that grant is kept: none
// kept at all stays none.
func (b *Background) renew(user, account string, secret json.RawMessage, grant string) error {
	b.mu.Lock()
	defer b.mu.Unlock()
	secrets, err := b.load(user)
	if errors.Is(err, errNoBackground) {
		return nil
	}
	if err != nil {
		return err
	}
	if !hasGrant(secrets[account], grant) {
		return nil
	}
	secrets[account] = sameGrant(secrets[account], secret)
	return b.write(user, secrets)
}

// remove destroys user's kept secrets.
func (b *Background) remove(user string) error {
	b.mu.Lock()
	defer b.mu.Unlock()
	err := os.Remove(b.path(user))
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	return err
}

// userFiles are the paths of name in every user's profile folder that has
// one, the data folder read as it is named, never as a pattern.
func userFiles(data, name string) ([]string, error) {
	entries, err := os.ReadDir(filepath.Join(data, "users"))
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var paths []string
	for _, entry := range entries {
		if !entry.IsDir() || !validUserID.MatchString(entry.Name()) {
			continue
		}
		path := filepath.Join(data, "users", entry.Name(), name)
		if _, err := os.Lstat(path); err == nil {
			paths = append(paths, path)
		} else if !errors.Is(err, fs.ErrNotExist) {
			return nil, err
		}
	}
	return paths, nil
}

// removeAll destroys every user's kept secrets: background work was turned
// off.
func (b *Background) removeAll() error {
	paths, err := userFiles(b.data, "background.json")
	if err != nil {
		return err
	}
	for _, path := range paths {
		if err := os.Remove(path); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
	}
	return nil
}

// users are the users whose secrets are kept.
func (b *Background) users() ([]string, error) {
	paths, err := userFiles(b.data, "background.json")
	if err != nil {
		return nil, err
	}
	var users []string
	for _, path := range paths {
		users = append(users, filepath.Base(filepath.Dir(path)))
	}
	return users, nil
}

// credentials are the kept secrets of user's, as a worker or a watch asks
// for them.
func (b *Background) credentials(user string) Credentials {
	return backgroundCredentials{b: b, user: user}
}

type backgroundCredentials struct {
	b    *Background
	user string
}

func (c backgroundCredentials) Secrets(_ context.Context, account string) (json.RawMessage, error) {
	// With none kept, no work goes on for the user, on a shared mailbox
	// either.
	if c.b.shared != nil && c.b.has(c.user) {
		if secret, err := c.b.shared(c.user, account); !errors.Is(err, errNotShared) {
			return secret, err
		}
	}
	return c.b.secret(c.user, account)
}

// fallbackCredentials are a session's, and for an account whose secret the
// session lacks (an added mailbox in a vault sealed under an old password),
// the one kept for background work.
type fallbackCredentials struct {
	first, then Credentials
}

func (c fallbackCredentials) Secrets(ctx context.Context, account string) (json.RawMessage, error) {
	secret, err := c.first.Secrets(ctx, account)
	if errors.Is(err, errNoSecret) {
		return c.then.Secrets(ctx, account)
	}
	return secret, err
}
