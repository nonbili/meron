package main

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"time"
)

// sessionStore keeps sessions on disk so a restart of the gateway signs no
// one out. A session needs the password the user signed in with, so each is
// sealed under a key derived from the master key and the session's token: the
// token lives only in the browser's cookie, so the disk, master key and all,
// gives no password away without it. Files are named by a keyed hash of the
// token, and their modification time is when the session was last used.
type sessionStore struct {
	dir  string
	keys *Keys
}

// storedSession is what a session needs to be brought back: the user is
// looked up again for their accounts.
type storedSession struct {
	User     string `json:"user"`
	Email    string `json:"email"`
	Device   string `json:"device,omitempty"`
	Password string `json:"password"`
	// Created is when the user signed in, in Unix seconds; 0 in sessions
	// stored before it was kept.
	Created int64 `json:"created,omitempty"`
	// Generation is the generation of the password signed in with, for a
	// user of the gateway's own (LocalLogin.Generation).
	Generation int `json:"generation,omitempty"`
}

func newSessionStore(data string, keys *Keys) *sessionStore {
	return &sessionStore{dir: filepath.Join(data, "sessions"), keys: keys}
}

// newDeviceStore keeps the sessions of devices apps signed in on, apart from
// browsers': they last longer, and a token is good for one kind only.
func newDeviceStore(data string, keys *Keys) *sessionStore {
	return &sessionStore{dir: filepath.Join(data, "devices"), keys: keys}
}

// validToken is the shape Sessions.create gives tokens: 32 random bytes,
// base64url without padding.
func validToken(token string) bool { return len(token) == 43 }

func (st *sessionStore) path(token string) string {
	mac := hmac.New(sha256.New, st.keys.master)
	mac.Write([]byte("meron-session-file:" + token))
	return filepath.Join(st.dir, hex.EncodeToString(mac.Sum(nil)))
}

func (st *sessionStore) aead(token string) (cipher.AEAD, error) {
	mac := hmac.New(sha256.New, st.keys.master)
	mac.Write([]byte("meron-session-key:" + token))
	block, err := aes.NewCipher(mac.Sum(nil))
	if err != nil {
		return nil, err
	}
	return cipher.NewGCM(block)
}

func (st *sessionStore) save(token string, session storedSession) error {
	plain, err := json.Marshal(session)
	if err != nil {
		return err
	}
	aead, err := st.aead(token)
	if err != nil {
		return err
	}
	sealed, err := sealAEAD(aead, plain, nil)
	if err != nil {
		return err
	}
	return writeFileAtomic(st.path(token), sealed)
}

// load returns the stored session for token and when it was last used.
func (st *sessionStore) load(token string) (*storedSession, time.Time, error) {
	path := st.path(token)
	info, err := os.Stat(path)
	if err != nil {
		return nil, time.Time{}, err
	}
	sealed, err := os.ReadFile(path)
	if err != nil {
		return nil, time.Time{}, err
	}
	aead, err := st.aead(token)
	if err != nil {
		return nil, time.Time{}, err
	}
	plain, err := openAEAD(aead, sealed, nil)
	if err != nil {
		return nil, time.Time{}, err
	}
	var session storedSession
	if err := json.Unmarshal(plain, &session); err != nil {
		return nil, time.Time{}, err
	}
	return &session, info.ModTime(), nil
}

// touch records that the session was used at now.
func (st *sessionStore) touch(token string, now time.Time) error {
	return os.Chtimes(st.path(token), now, now)
}

func (st *sessionStore) delete(token string) error {
	err := os.Remove(st.path(token))
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	return err
}

// sweep removes sessions last used before cutoff, except those live in
// memory (by file name), whose use may not be recorded yet.
func (st *sessionStore) sweep(cutoff time.Time, live map[string]bool) error {
	entries, err := os.ReadDir(st.dir)
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	for _, entry := range entries {
		if entry.IsDir() || live[entry.Name()] {
			continue
		}
		info, err := entry.Info()
		if err != nil {
			continue
		}
		if info.ModTime().Before(cutoff) {
			_ = os.Remove(filepath.Join(st.dir, entry.Name()))
		}
	}
	return nil
}
