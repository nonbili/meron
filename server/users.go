package main

import (
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
)

// userID names a user's profile folder: derived from the address they sign in
// with, so the folder name gives the address away to no one browsing the disk.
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
	return &Keys{master: key}, nil
}

// storeKey is the user's raw SQLCipher key, as the worker bootstrap takes it.
func (k *Keys) storeKey(user string) string {
	mac := hmac.New(sha256.New, k.master)
	mac.Write([]byte("meron-store:" + user))
	return hex.EncodeToString(mac.Sum(nil))
}

// profileDir is where a user's store, media and caches live.
func profileDir(data, user string) string { return filepath.Join(data, "users", user) }
