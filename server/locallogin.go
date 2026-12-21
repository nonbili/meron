package main

import (
	"crypto/hmac"
	"crypto/pbkdf2"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"strings"
)

// With MERON_SERVER_SIGNIN=local, users sign in with a user name and password
// of the gateway's own rather than with a mailbox: the password's hash is
// kept in their record, sealed as the rest of it, and the sign-in index leads
// from the name to the user. Every mailbox is then one they add, on whatever
// servers the gateway allows, and none is special: they remove any.

// LocalLogin is how a user of the gateway's own signs in.
type LocalLogin struct {
	Name       string `json:"name"`
	Salt       []byte `json:"salt"`
	Iterations int    `json:"iterations"`
	Hash       []byte `json:"hash"`
	// Generation counts the password's changes (meron-server passwd): a
	// session or device signed in under another, which holds an old
	// password, isn't brought back.
	Generation int `json:"generation,omitempty"`
}

// loginIterations is how hard a stored password hash is to guess from.
const loginIterations = 600_000

// validUserName is what a user name may be, once folded to lower case.
var validUserName = regexp.MustCompile(`^[a-z0-9][a-z0-9._@+-]{0,63}$`)

// normalizeUserName folds a user name as the gateway tells them apart.
func normalizeUserName(name string) string { return strings.ToLower(strings.TrimSpace(name)) }

var (
	// errUserExists is a user name taken already.
	errUserExists = errors.New("this user name is taken")
	// errBadUserName is a user name that can't be one.
	errBadUserName = errors.New("a user name is 1 to 64 letters, digits and . _ @ + -, starting with a letter or digit")
)

func (u *Users) localIndex(name string) string {
	return filepath.Join(u.data, "signins", u.keys.signInKey("local:"+name))
}

func (u *Users) loginIterations() int {
	if u.iterations != 0 {
		return u.iterations
	}
	return loginIterations
}

func hashPassword(password string, salt []byte, iterations int) ([]byte, error) {
	return pbkdf2.Key(sha256.New, password, salt, iterations, 32)
}

// createLocal makes a user of the gateway's own, signing in as name with
// password, with no mailbox yet.
func (u *Users) createLocal(name, password string) (*User, error) {
	name = normalizeUserName(name)
	if !validUserName.MatchString(name) {
		return nil, errBadUserName
	}
	if password == "" || len(password) > 1024 {
		return nil, errors.New("a password is 1 to 1024 bytes")
	}
	salt := make([]byte, 16)
	if _, err := rand.Read(salt); err != nil {
		return nil, err
	}
	iterations := u.loginIterations()
	hash, err := hashPassword(password, salt, iterations)
	if err != nil {
		return nil, err
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	index := u.localIndex(name)
	if _, err := os.Stat(index); err == nil {
		return nil, errUserExists
	} else if !errors.Is(err, fs.ErrNotExist) {
		return nil, err
	}
	random := make([]byte, 16)
	if _, err := rand.Read(random); err != nil {
		return nil, err
	}
	user := &User{
		ID:       hex.EncodeToString(random),
		Created:  u.now().UTC(),
		Accounts: []MailAccount{},
		Login:    &LocalLogin{Name: name, Salt: salt, Iterations: iterations, Hash: hash},
	}
	if err := u.save(user); err != nil {
		return nil, err
	}
	if err := writeFileAtomic(index, []byte(user.ID+"\n")); err != nil {
		return nil, err
	}
	return user, nil
}

// signInLocal returns the user name signs in as with password, or
// errBadCredentials, whether no such user or a wrong password: which isn't
// told, and takes as long either way.
func (u *Users) signInLocal(name, password string) (*User, error) {
	name = normalizeUserName(name)
	user, err := u.localUser(name, "")
	if errors.Is(err, errNoUser) {
		// As long as a wrong password takes.
		_, _ = hashPassword(password, make([]byte, 16), u.loginIterations())
		return nil, errBadCredentials
	}
	if err != nil {
		return nil, err
	}
	login := user.Login
	if login == nil || login.Name != name {
		return nil, fmt.Errorf("user record: not a local user")
	}
	hash, err := hashPassword(password, login.Salt, login.Iterations)
	if err != nil {
		return nil, err
	}
	if !hmac.Equal(hash, login.Hash) {
		return nil, errBadCredentials
	}
	return user, nil
}

// localUser returns the user name leads to, if that is want (any, when
// empty), else errNoUser.
func (u *Users) localUser(name, want string) (*User, error) {
	if !validUserName.MatchString(name) {
		return nil, errNoUser
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	raw, err := os.ReadFile(u.localIndex(name))
	if errors.Is(err, fs.ErrNotExist) {
		return nil, errNoUser
	}
	if err != nil {
		return nil, err
	}
	id := strings.TrimSpace(string(raw))
	if !validUserID.MatchString(id) {
		return nil, fmt.Errorf("sign-in index: bad user id")
	}
	if want != "" && id != want {
		return nil, errNoUser
	}
	return u.load(id)
}
