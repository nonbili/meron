package main

import (
	"context"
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
	"strings"
)

// userID is the id users who signed in before user records existed were
// given, derived from their address; their profile folders are named by it.
// New users get a random id (Users.create).
func userID(email string) string {
	sum := sha256.Sum256([]byte("meron-user:" + mailboxIdentity(email)))
	return hex.EncodeToString(sum[:16])
}

// mailboxIdentity is the address as the IMAP server tells mailboxes apart:
// domains ignore case, local parts may not.
func mailboxIdentity(email string) string {
	email = strings.TrimSpace(email)
	at := strings.LastIndex(email, "@")
	if at < 0 {
		return email
	}
	return email[:at] + strings.ToLower(email[at:])
}

// normalizeEmail folds an address entirely: for rate limits, where two
// spellings of one mailbox must count as one.
func normalizeEmail(email string) string { return strings.ToLower(strings.TrimSpace(email)) }

// Keys derives each user's store key from one master key the gateway keeps
// beside the profiles, so no per-user key is ever written down.
type Keys struct{ master []byte }

// loadKeys reads the master key at path, creating it on first start.
func loadKeys(path string) (*Keys, error) {
	key, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		key = make([]byte, 32)
		if _, err := rand.Read(key); err != nil {
			return nil, err
		}
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			return nil, err
		}
		file, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
		if err != nil {
			return nil, err
		}
		if _, err := file.Write(key); err != nil {
			_ = file.Close()
			return nil, err
		}
		if err := file.Close(); err != nil {
			return nil, err
		}
		return &Keys{master: key}, nil
	}
	if err != nil {
		return nil, err
	}
	if len(key) != 32 {
		return nil, fmt.Errorf("%s: want 32 bytes, found %d", path, len(key))
	}
	if err := checkKeyPrivate(path); err != nil {
		return nil, err
	}
	return &Keys{master: key}, nil
}

// openKeys loads the master key at path for the data folder, which must be
// the one its users' records are sealed with. With another, or a new one made
// because the file is missing (a backup restored without its key, a volume
// not mounted), everyone would be a new user, and what the gateway can't read
// would be dropped.
func openKeys(data, path string) (*Keys, error) {
	records, err := userFiles(data, "user.json")
	if err != nil {
		return nil, err
	}
	if len(records) > 0 {
		if _, err := os.Stat(path); errors.Is(err, fs.ErrNotExist) {
			return nil, fmt.Errorf("%s is missing, and %s has users whose data only it opens: put it back from its backup", path, data)
		}
	}
	keys, err := loadKeys(path)
	if err != nil || len(records) == 0 {
		return keys, err
	}
	// One that opens will do: another may be damaged on its own.
	for _, record := range records {
		sealed, err := os.ReadFile(record)
		if err != nil {
			return nil, err
		}
		if _, err := keys.open(sealed, filepath.Base(filepath.Dir(record))); err == nil {
			return keys, nil
		}
	}
	return nil, fmt.Errorf("%s opens none of the users' records in %s: it isn't the key they were made with", path, data)
}

// checkKeyPrivate refuses a key others may read: it opens every user's data
// for them. One systemd hands over (LoadCredential) is the service's alone
// whatever its mode shows: systemd lets the service's user read it through
// an ACL, whose mask is the mode's group bits.
func checkKeyPrivate(path string) error {
	if dir := os.Getenv("CREDENTIALS_DIRECTORY"); dir != "" {
		// Where both lead, not how they're spelled: a link then ".." may
		// lead out of the credentials.
		resolvedDir, dirErr := filepath.EvalSymlinks(dir)
		resolved, pathErr := filepath.EvalSymlinks(path)
		if dirErr == nil && pathErr == nil {
			if rel, err := filepath.Rel(resolvedDir, resolved); err == nil && filepath.IsLocal(rel) {
				return nil
			}
		}
	}
	info, err := os.Stat(path)
	if err != nil {
		return err
	}
	if perm := info.Mode().Perm(); perm&0o077 != 0 {
		return fmt.Errorf("%s can be read by other users (mode %04o): chmod 600 it", path, perm)
	}
	return nil
}

// storeKey is the user's raw SQLCipher key, as the worker bootstrap takes it.
func (k *Keys) storeKey(user string) string {
	mac := hmac.New(sha256.New, k.master)
	mac.Write([]byte("meron-store:" + user))
	return hex.EncodeToString(mac.Sum(nil))
}

// profileDir is where a user's store, media and caches live.
func profileDir(data, user string) string { return filepath.Join(data, "users", user) }

// cacheDir is the folder of the user's files kept only while the gateway
// runs: their worker's (workerFolder) and composer uploads (outgoingFolder).
func cacheDir(cache, user string) string { return filepath.Join(cache, "media-cache", user) }

// workerFolder is the worker's own folder in the user's cache folder, all of
// it the worker may write: mail images and attachments (media/, secure-media/),
// its other caches (cache/) and temporary files (tmp/). Uploads are beside it,
// out of its reach.
const workerFolder = "worker"

// MailAccount is one mailbox in a user's store, as the worker bootstrap
// takes it: the one a user signs in with, or one they added.
type MailAccount struct {
	ID    string   `json:"id"`
	Email string   `json:"email"`
	Name  string   `json:"name"`
	IMAP  Endpoint `json:"imap"`
	SMTP  Endpoint `json:"smtp"`
	// Username is who the mailbox signs in as, when not its address.
	Username string `json:"username,omitempty"`
	// Auth is how it signs in: a password (empty), or through its
	// provider's OAuth (authGmail, authOutlook), with tokens for secrets.
	Auth string `json:"auth,omitempty"`
	// Shared is set, in a user's list of accounts, on one that is shared
	// (mailboxes.go); records don't keep it.
	Shared *SharedAccount `json:"shared,omitempty"`
}

// ofAnother reports whether the mailbox is someone else's, shared with the
// user whose list it is in.
func (a MailAccount) ofAnother() bool { return a.Shared != nil && a.Shared.Member }

// The ways other than a password a mailbox signs in, as the core names them.
const (
	authGmail   = "gmail_oauth"
	authOutlook = "outlook_oauth"
)

// passwordSecret is a password account's secret, in the core's shape.
func passwordSecret(password string) json.RawMessage {
	secret, _ := json.Marshal(map[string]string{"password": password})
	return secret
}

// user is who the mailbox signs in to its servers as.
func (a MailAccount) user() string {
	if a.Username != "" {
		return a.Username
	}
	return a.Email
}

// Credentials gives a worker the secrets of a user's mail accounts, in the
// core's shape ({"password":..}). Where they come from is the provider's
// business: today the password typed at sign-in, kept with the session; later
// encrypted stored secrets, OAuth tokens or IMAP master-user auth.
type Credentials interface {
	Secrets(ctx context.Context, account string) (json.RawMessage, error)
}

// sessionPassword is the password the user signed in with, held for the
// session only (sealed on disk by sessionStore), for every account they have.
type sessionPassword string

func (p sessionPassword) Secrets(context.Context, string) (json.RawMessage, error) {
	return json.Marshal(map[string]string{"password": string(p)})
}

// signedInAccounts is what a web sign-in gives a user: the one mailbox they
// signed in with, on the administrator's servers.
func signedInAccounts(cfg Config, email string) []MailAccount {
	return []MailAccount{{ID: mailAccount, Email: email, Name: email, IMAP: cfg.IMAP, SMTP: cfg.SMTP}}
}
