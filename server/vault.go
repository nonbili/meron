package main

import (
	"context"
	"crypto/aes"
	"crypto/cipher"
	"crypto/hmac"
	"crypto/pbkdf2"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"slices"
	"sync"
)

// A user's mailboxes other than the one they sign in with have passwords of
// their own, which the gateway must keep between sessions. They are kept in
// the user's vault (users/<id>/vault.json), sealed under a key derived from
// the master key and the password the user signs in with: like a stored
// session, the disk gives none of them away, master key and all, without a
// password only the user knows. Every session of theirs holds that password,
// so each can open the vault. A user of the gateway's own keeps theirs until
// they change it; one who signs in with a mailbox loses the vault once that
// mailbox's password changes on the mail server, and the others ask to be
// reconnected. One who signs in at a provider has no password the gateway
// sees: their vault's key is random, kept sealed under the master key alone
// (oidc.go).

// vaultIterations is how hard the vault key is to guess from the master key
// and a guess at the sign-in password. A session derives it once.
const vaultIterations = 600_000

// errNoSecret is an account whose secret the gateway doesn't have: never
// stored, or in a vault the session's password no longer opens.
var errNoSecret = errors.New("no secret for the account")

// vault is the sealed content of a user's vault: each account's secret, in
// the core's shape ({"password":..}).
type vault struct {
	Secrets map[string]json.RawMessage `json:"secrets"`
}

func (u *Users) vaultPath(user string) string {
	return filepath.Join(profileDir(u.data, user), "vault.json")
}

// vaultKey derives the key of user's vault from the password they sign in
// with. Slow on purpose: call it once per session.
func (u *Users) vaultKey(user, password string) ([]byte, error) {
	mac := hmac.New(sha256.New, u.keys.master)
	mac.Write([]byte("meron-vault-salt:" + user))
	iterations := u.iterations
	if iterations == 0 {
		iterations = vaultIterations
	}
	return pbkdf2.Key(sha256.New, password, mac.Sum(nil), iterations, 32)
}

func vaultAEAD(key []byte) (cipher.AEAD, error) {
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, err
	}
	return cipher.NewGCM(block)
}

// errVaultSealed is a vault the key doesn't open: sealed under the user's
// sign-in password as it was before it changed.
var errVaultSealed = errors.New("the vault doesn't open with this password")

// readVault opens user's vault with key; a user without one has an empty
// vault. Called with u.mu held.
func (u *Users) readVault(user string, key []byte) (*vault, error) {
	sealed, err := os.ReadFile(u.vaultPath(user))
	if errors.Is(err, fs.ErrNotExist) {
		return &vault{Secrets: map[string]json.RawMessage{}}, nil
	}
	if err != nil {
		return nil, err
	}
	aead, err := vaultAEAD(key)
	if err != nil {
		return nil, err
	}
	plain, err := openAEAD(aead, sealed, []byte(user))
	if err != nil {
		return nil, errVaultSealed
	}
	var v vault
	if err := json.Unmarshal(plain, &v); err != nil {
		return nil, fmt.Errorf("vault: %w", err)
	}
	if v.Secrets == nil {
		v.Secrets = map[string]json.RawMessage{}
	}
	return &v, nil
}

// writeVault seals v under key as user's vault. Called with u.mu held.
func (u *Users) writeVault(user string, key []byte, v *vault) error {
	plain, err := json.Marshal(v)
	if err != nil {
		return err
	}
	aead, err := vaultAEAD(key)
	if err != nil {
		return err
	}
	sealed, err := sealAEAD(aead, plain, []byte(user))
	if err != nil {
		return err
	}
	return writeFileAtomic(u.vaultPath(user), sealed)
}

// vaultSecret is account's secret in user's vault.
func (u *Users) vaultSecret(user string, key []byte, account string) (json.RawMessage, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	v, err := u.readVault(user, key)
	if errors.Is(err, errVaultSealed) {
		return nil, errNoSecret
	}
	if err != nil {
		return nil, err
	}
	secret, ok := v.Secrets[account]
	if !ok {
		return nil, errNoSecret
	}
	return secret, nil
}

// errUnknownAccount is an account the user doesn't have.
var errUnknownAccount = errors.New("no such account")

// errDuplicateMailbox is a mailbox the user has already.
var errDuplicateMailbox = errors.New("this mailbox is added already")

// errTooManyMailboxes is a user with as many mailboxes as they may have.
var errTooManyMailboxes = errors.New("too many mailboxes")

// errSignInAccount is the mailbox the user signs in with, which is theirs as
// long as the user is: it can't be removed, and its password is the one they
// sign in with.
var errSignInAccount = errors.New("this is the mailbox you sign in with")

// accountsOf is user's mail accounts, as their record has them now.
func (u *Users) accountsOf(user string) ([]MailAccount, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	record, err := u.load(user)
	if err != nil {
		return nil, err
	}
	return u.allAccounts(record)
}

// addAccount gives user another mailbox, its secret kept in their vault,
// and returns the account. The secret has been checked on its server, or
// given by its provider.
func (u *Users) addAccount(user string, key []byte, account MailAccount, secret json.RawMessage) (MailAccount, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	record, err := u.load(user)
	if err != nil {
		return MailAccount{}, err
	}
	if err := u.roomFor(record, account.Email); err != nil {
		return MailAccount{}, err
	}
	random := make([]byte, 6)
	if _, err := rand.Read(random); err != nil {
		return MailAccount{}, err
	}
	account.ID = "mail-" + hex.EncodeToString(random)
	// The secret first: an account in the record without one would only
	// fail to sign in.
	if err := u.setSecret(user, key, account.ID, secret); err != nil {
		return MailAccount{}, err
	}
	record.Accounts = append(record.Accounts, account)
	if err := u.save(record); err != nil {
		u.dropSecret(user, key, account.ID)
		return MailAccount{}, err
	}
	return account, nil
}

// reconnectAccount keeps a secret for one of user's added mailboxes, and
// the servers it is on and how it signs in, if they changed: checked
// together on them.
func (u *Users) reconnectAccount(user string, key []byte, id string, secret json.RawMessage, servers *MailAccount) error {
	if id == mailAccount {
		return errSignInAccount
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	record, err := u.load(user)
	if err != nil {
		return err
	}
	i := slices.IndexFunc(record.Accounts, func(account MailAccount) bool { return account.ID == id })
	if i < 0 {
		// Shared, it is in a record of its own.
		box, err := u.ownMailbox(user, id)
		if errors.Is(err, errNotShared) {
			return errUnknownAccount
		}
		if err != nil {
			return err
		}
		if err := box.sealSecret(u.keys, secret); err != nil {
			return err
		}
		box.Account.moveTo(servers)
		return u.saveMailbox(box)
	}
	if err := u.setSecret(user, key, id, secret); err != nil {
		return err
	}
	if !record.Accounts[i].moveTo(servers) {
		return nil
	}
	return u.save(record)
}

// moveTo gives the account the servers of another, and its way to sign in
// there, unless that is nil; it reports whether that changed any.
func (a *MailAccount) moveTo(servers *MailAccount) bool {
	if servers == nil || (a.IMAP == servers.IMAP && a.SMTP == servers.SMTP && a.Username == servers.Username && a.Auth == servers.Auth) {
		return false
	}
	a.IMAP, a.SMTP, a.Username, a.Auth = servers.IMAP, servers.SMTP, servers.Username, servers.Auth
	return true
}

// removeAccount takes one of user's added mailboxes away, with its secret.
// Their next worker removes it from their store, with its mail.
func (u *Users) removeAccount(user string, key []byte, id string) error {
	if id == mailAccount {
		return errSignInAccount
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	record, err := u.load(user)
	if err != nil {
		return err
	}
	kept := slices.DeleteFunc(slices.Clone(record.Accounts), func(account MailAccount) bool { return account.ID == id })
	if len(kept) == len(record.Accounts) {
		if box, err := u.loadMailbox(id); err == nil && box.Owner == user {
			// It would go for everyone in it, unasked.
			return errStopSharingFirst
		}
		return errUnknownAccount
	}
	record.Accounts = kept
	if err := u.save(record); err != nil {
		return err
	}
	u.dropSecret(user, key, id)
	return nil
}

// account is user's account id, as their record has it.
func (u *Users) account(user, id string) (MailAccount, error) {
	accounts, err := u.accountsOf(user)
	if err != nil {
		return MailAccount{}, err
	}
	for _, account := range accounts {
		if account.ID == id {
			return account, nil
		}
	}
	return MailAccount{}, errUnknownAccount
}

// setSecret keeps account's secret in user's vault. A vault sealed under
// the user's old sign-in password is started afresh: what it holds can't be
// read any more, and its mailboxes ask to be reconnected anyway. Called with
// u.mu held.
func (u *Users) setSecret(user string, key []byte, account string, secret json.RawMessage) error {
	v, err := u.readVault(user, key)
	if errors.Is(err, errVaultSealed) {
		log.Printf("vault of %s: sealed under an old password; starting it afresh", shortUser(user))
		v, err = &vault{Secrets: map[string]json.RawMessage{}}, nil
	}
	if err != nil {
		return err
	}
	v.Secrets[account] = secret
	return u.writeVault(user, key, v)
}

// renewSecret replaces the secret kept for account in user's vault by the
// one a worker renewed (a refreshed OAuth token) for grant, the refresh token
// it had, if the vault still holds that grant: one the vault gave up, a
// mailbox removed or reconnected meanwhile, stays as it is.
func (u *Users) renewSecret(user string, key []byte, account string, secret json.RawMessage, grant string) error {
	u.mu.Lock()
	defer u.mu.Unlock()
	v, err := u.readVault(user, key)
	if errors.Is(err, errVaultSealed) {
		return nil
	}
	if err != nil {
		return err
	}
	if !hasGrant(v.Secrets[account], grant) {
		return nil
	}
	v.Secrets[account] = sameGrant(v.Secrets[account], secret)
	return u.writeVault(user, key, v)
}

// hasGrant reports whether secret is an OAuth mailbox's with the refresh
// token grant.
func hasGrant(secret json.RawMessage, grant string) bool {
	var held struct {
		RefreshToken string `json:"refresh_token"`
	}
	return grant != "" && json.Unmarshal(secret, &held) == nil && held.RefreshToken == grant
}

// An OAuth mailbox's secret names its sign-in (grant_id, given when it was
// added or reconnected) and when its tokens were last renewed (renewed_at,
// in nanoseconds): of two copies of the secret, the vault's and the one
// kept for background work, the one renewed last is the one to sign in
// with, if both are of the same sign-in.
type grantStamp struct {
	GrantID   string `json:"grant_id"`
	RenewedAt int64  `json:"renewed_at"`
}

func stampOf(secret json.RawMessage) grantStamp {
	var stamp grantStamp
	_ = json.Unmarshal(secret, &stamp)
	return stamp
}

// renewedLater reports whether secret a is b's sign-in, renewed since b was.
func renewedLater(a, b json.RawMessage) bool {
	sa, sb := stampOf(a), stampOf(b)
	return sa.GrantID != "" && sa.GrantID == sb.GrantID && sa.RenewedAt > sb.RenewedAt
}

// sameGrant is renewed, the tokens a worker renewed, as held's sign-in.
func sameGrant(held, renewed json.RawMessage) json.RawMessage {
	var fields map[string]json.RawMessage
	if json.Unmarshal(renewed, &fields) != nil {
		return renewed
	}
	fields["grant_id"], _ = json.Marshal(stampOf(held).GrantID)
	out, err := json.Marshal(fields)
	if err != nil {
		return renewed
	}
	return out
}

// dropSecret takes account's secret out of user's vault, if the vault opens.
// Called with u.mu held.
func (u *Users) dropSecret(user string, key []byte, account string) {
	v, err := u.readVault(user, key)
	if err != nil {
		return
	}
	if _, ok := v.Secrets[account]; !ok {
		return
	}
	delete(v.Secrets, account)
	if err := u.writeVault(user, key, v); err != nil {
		log.Printf("vault of %s: %v", shortUser(user), err)
	}
}

// userCredentials are a session's: the password the user signed in with,
// for the mailbox they sign in with, and their vault, which that password
// opens, for the others.
type userCredentials struct {
	users    *Users
	user     string
	password string

	once   sync.Once
	key    []byte
	keyErr error
}

func (u *Users) credentials(user, password string) *userCredentials {
	return &userCredentials{users: u, user: user, password: password}
}

// vaultKey derives the session's vault key the first time it is needed.
func (c *userCredentials) vaultKey() ([]byte, error) {
	c.once.Do(func() {
		if c.password == "" {
			// Signed in at a provider: the key is kept in their record.
			c.key, c.keyErr = c.users.keptVaultKey(c.user)
			if c.keyErr == nil && c.key == nil {
				c.keyErr = errors.New("vault: no password to open it with")
			}
			return
		}
		c.key, c.keyErr = c.users.vaultKey(c.user, c.password)
	})
	return c.key, c.keyErr
}

func (c *userCredentials) Secrets(_ context.Context, account string) (json.RawMessage, error) {
	if account == mailAccount {
		return sessionPassword(c.password).Secrets(context.Background(), account)
	}
	// A shared mailbox's is with the mailbox, not in anyone's vault.
	if secret, err := c.users.sharedSecret(c.user, account); !errors.Is(err, errNotShared) {
		return secret, err
	}
	key, err := c.vaultKey()
	if err != nil {
		return nil, err
	}
	return c.users.vaultSecret(c.user, key, account)
}

// passwordOf is the password kept for account.
func (c *userCredentials) passwordOf(ctx context.Context, account string) (string, error) {
	raw, err := c.Secrets(ctx, account)
	if err != nil {
		return "", err
	}
	var secret struct {
		Password string `json:"password"`
	}
	if err := json.Unmarshal(raw, &secret); err != nil || secret.Password == "" {
		return "", errNoSecret
	}
	return secret.Password, nil
}
