package main

import (
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"time"
)

// A user may share a mailbox they added with other users
// (MERON_SERVER_SHARING). Its entry and its secret then leave their record
// and their vault for a record of its own, mailboxes/<id>/mailbox.json, under
// the account ID it had, so their stored mail stays. The record says who is in
// it, and only it does: a user's own record (User.Shared) lists the IDs to
// look at, and one the mailbox doesn't confirm is ignored.
//
// Everyone in it has a copy of the mail in their own store, synced by their
// own worker, to which the gateway gives the secret: a member never gets it.
// For their workers to run without the owner around, the secret is sealed
// under a random key that is sealed under the master key, not under the
// owner's password as in a vault.

// maxSharedPeople is how many may be in a shared mailbox, the owner and
// the invited among them: each may hold a few connections to it, and mail
// servers allow few to one mailbox.
const maxSharedPeople = 5

// invitationLife is how long an invitation can be taken up.
const invitationLife = 7 * 24 * time.Hour

// sharedFoldersAll is a mailbox shared whole, the only way there is yet. A
// gateway that finds another must not take it for this one.
const sharedFoldersAll = "all"

// SharedMailbox is a mailbox its owner shares.
type SharedMailbox struct {
	ID      string    `json:"id"`
	Created time.Time `json:"created"`
	// Owner is who added the mailbox, OwnerName the name they signed in with
	// as they shared it.
	Owner     string `json:"owner"`
	OwnerName string `json:"owner_name"`
	// Account is the mailbox itself, as it was in the owner's record.
	Account MailAccount `json:"account"`
	// Key is the mailbox's own, sealed under the master key; Secret is
	// sealed under it.
	Key    []byte `json:"key"`
	Secret []byte `json:"secret"`
	// Folders is what members see: sharedFoldersAll.
	Folders string `json:"folders"`
	// PermanentDelete lets members delete mail for good.
	PermanentDelete bool               `json:"permanent_delete"`
	Members         []SharedMember     `json:"members"`
	Invitations     []SharedInvitation `json:"invitations"`
}

// SharedMember is someone a mailbox is shared with. ID names them to the
// others in it, who have no business with their user ID.
type SharedMember struct {
	ID     string    `json:"id"`
	User   string    `json:"user"`
	Name   string    `json:"name"`
	Joined time.Time `json:"joined"`
}

// SharedInvitation is an invitation nobody has taken up yet, of whose token
// only the hash is kept.
type SharedInvitation struct {
	ID      string    `json:"id"`
	Hash    []byte    `json:"hash"`
	Created time.Time `json:"created"`
	Expires time.Time `json:"expires"`
}

// SharedAccount says, in the list of accounts a worker is given, how one is
// shared (meron-core/src/store/shared.rs). Never kept in a record.
type SharedAccount struct {
	Member          bool `json:"member"`
	PermanentDelete bool `json:"permanent_delete"`
}

var (
	errNotShared        = errors.New("the mailbox isn't shared")
	errAlreadyShared    = errors.New("the mailbox is shared already")
	errOwnerOnly        = errors.New("only the owner may")
	errOwnerLeaves      = errors.New("the owner can't leave")
	errStopSharingFirst = errors.New("the mailbox is shared")
	errMailboxFull      = errors.New("too many people in the mailbox")
	errInvitation       = errors.New("no such invitation")
	errOwnInvitation    = errors.New("already in the mailbox")
)

// validMailboxID is an added mailbox's account ID (addAccount): the only
// ones that can be shared, and safe as a folder's name.
var validMailboxID = regexp.MustCompile(`^mail-[0-9a-f]{12}$`)

func (u *Users) mailboxDir(id string) string { return filepath.Join(u.data, "mailboxes", id) }

func (u *Users) mailboxPath(id string) string { return filepath.Join(u.mailboxDir(id), "mailbox.json") }

// loadMailbox is the shared mailbox id; errNotShared if there is none.
// Called with u.mu held.
func (u *Users) loadMailbox(id string) (*SharedMailbox, error) {
	if !validMailboxID.MatchString(id) {
		return nil, errNotShared
	}
	sealed, err := os.ReadFile(u.mailboxPath(id))
	if errors.Is(err, fs.ErrNotExist) {
		return nil, errNotShared
	}
	if err != nil {
		return nil, fmt.Errorf("mailbox record: %w", err)
	}
	aead, err := u.keys.derivedAEAD("meron-mailbox-record")
	if err != nil {
		return nil, err
	}
	plain, err := openAEAD(aead, sealed, []byte(id))
	if err != nil {
		return nil, fmt.Errorf("mailbox record: %w", err)
	}
	var box SharedMailbox
	if err := json.Unmarshal(plain, &box); err != nil {
		return nil, fmt.Errorf("mailbox record: %w", err)
	}
	if box.ID != id || box.Account.ID != id {
		return nil, errors.New("mailbox record: id doesn't match its folder")
	}
	if box.Folders != sharedFoldersAll {
		return nil, fmt.Errorf("mailbox record: folders %q aren't known here", box.Folders)
	}
	return &box, nil
}

// saveMailbox writes box, less the invitations that have run out. Called with
// u.mu held.
func (u *Users) saveMailbox(box *SharedMailbox) error {
	now := u.now()
	box.Invitations = slices.DeleteFunc(box.Invitations, func(invitation SharedInvitation) bool { return !now.Before(invitation.Expires) })
	plain, err := json.Marshal(box)
	if err != nil {
		return err
	}
	aead, err := u.keys.derivedAEAD("meron-mailbox-record")
	if err != nil {
		return err
	}
	sealed, err := sealAEAD(aead, plain, []byte(box.ID))
	if err != nil {
		return err
	}
	return writeFileAtomic(u.mailboxPath(box.ID), sealed)
}

func (u *Users) removeMailbox(id string) error {
	if err := os.RemoveAll(u.mailboxDir(id)); err != nil {
		return err
	}
	return syncDir(filepath.Dir(u.mailboxDir(id)))
}

// has reports whether user is in the mailbox, as owner or member.
func (box *SharedMailbox) has(user string) bool {
	return box.Owner == user || box.member(user) >= 0
}

// member is user's place among the members, or -1.
func (box *SharedMailbox) member(user string) int {
	return slices.IndexFunc(box.Members, func(member SharedMember) bool { return member.User == user })
}

// people are the users in the mailbox, the owner first.
func (box *SharedMailbox) people() []string {
	users := []string{box.Owner}
	for _, member := range box.Members {
		users = append(users, member.User)
	}
	return users
}

// accountFor is the mailbox as an account of user's, who is in it.
func (box *SharedMailbox) accountFor(user string) MailAccount {
	account := box.Account
	account.Shared = &SharedAccount{Member: box.Owner != user, PermanentDelete: box.PermanentDelete}
	return account
}

// sealSecret keeps secret as the mailbox's, under a fresh key.
func (box *SharedMailbox) sealSecret(keys *Keys, secret json.RawMessage) error {
	key := make([]byte, 32)
	if _, err := rand.Read(key); err != nil {
		return err
	}
	wrap, err := keys.derivedAEAD("meron-mailbox-wrap")
	if err != nil {
		return err
	}
	wrapped, err := sealAEAD(wrap, key, []byte(box.ID))
	if err != nil {
		return err
	}
	aead, err := vaultAEAD(key)
	if err != nil {
		return err
	}
	sealed, err := sealAEAD(aead, secret, []byte(box.ID))
	if err != nil {
		return err
	}
	box.Key, box.Secret = wrapped, sealed
	return nil
}

func (box *SharedMailbox) openSecret(keys *Keys) (json.RawMessage, error) {
	wrap, err := keys.derivedAEAD("meron-mailbox-wrap")
	if err != nil {
		return nil, err
	}
	key, err := openAEAD(wrap, box.Key, []byte(box.ID))
	if err != nil {
		return nil, fmt.Errorf("mailbox key: %w", err)
	}
	aead, err := vaultAEAD(key)
	if err != nil {
		return nil, err
	}
	secret, err := openAEAD(aead, box.Secret, []byte(box.ID))
	if err != nil {
		return nil, fmt.Errorf("mailbox secret: %w", err)
	}
	return secret, nil
}

// sharedAccounts are the shared mailboxes record's user is in, their own and
// others'. One that is gone, or no longer has them, is left out; one that
// can't be read is an error, or their worker would delete its mail. Called
// with u.mu held.
func (u *Users) sharedAccounts(record *User) ([]MailAccount, error) {
	var accounts []MailAccount
	for _, id := range record.Shared {
		box, err := u.loadMailbox(id)
		if errors.Is(err, errNotShared) {
			continue
		}
		if err != nil {
			return nil, err
		}
		if box.has(record.ID) {
			accounts = append(accounts, box.accountFor(record.ID))
		}
	}
	return accounts, nil
}

// allAccounts are the accounts record's user has: their own and the shared
// ones. Called with u.mu held.
func (u *Users) allAccounts(record *User) ([]MailAccount, error) {
	shared, err := u.sharedAccounts(record)
	if err != nil {
		return nil, err
	}
	return append(slices.Clone(record.Accounts), shared...), nil
}

// roomFor refuses record's user another mailbox at address: one they have
// already, or one too many. Called with u.mu held.
func (u *Users) roomFor(record *User, address string) error {
	accounts, err := u.allAccounts(record)
	if err != nil {
		return err
	}
	for _, have := range accounts {
		if mailboxIdentity(have.Email) == mailboxIdentity(address) {
			return errDuplicateMailbox
		}
	}
	// Those over a limit lowered since stay; only another is refused.
	if len(accounts) >= u.maxMailboxes {
		return errTooManyMailboxes
	}
	return nil
}

// sharedSecret is the secret of the shared mailbox id, for user, who is in
// it. errNotShared says to look elsewhere: it isn't shared.
func (u *Users) sharedSecret(user, id string) (json.RawMessage, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, err := u.loadMailbox(id)
	if err != nil {
		return nil, err
	}
	if !box.has(user) {
		return nil, errNotShared
	}
	return box.openSecret(u.keys)
}

// renewShared is renewSecret for a shared mailbox: any of its people's
// workers may have renewed its tokens. It reports whether the refresh token
// is another one now, which the others' running workers don't have.
func (u *Users) renewShared(user, id string, secret json.RawMessage, grant string) (replaced bool, err error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, err := u.loadMailbox(id)
	if err != nil {
		return false, err
	}
	if !box.has(user) {
		return false, errNotShared
	}
	held, err := box.openSecret(u.keys)
	if err != nil {
		return false, err
	}
	if !hasGrant(held, grant) {
		return false, nil
	}
	if err := box.sealSecret(u.keys, sameGrant(held, secret)); err != nil {
		return false, err
	}
	return !hasGrant(secret, grant), u.saveMailbox(box)
}

// sharedPeople are the users in the shared mailbox id, if user is one;
// none if it isn't shared.
func (u *Users) sharedPeople(user, id string) []string {
	// Asked after most of what users do: the usual answer needs no lock.
	if !validMailboxID.MatchString(id) {
		return nil
	}
	if _, err := os.Stat(u.mailboxPath(id)); err != nil {
		return nil
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	box, err := u.loadMailbox(id)
	if err != nil || !box.has(user) {
		return nil
	}
	return box.people()
}

// ownMailbox is the shared mailbox id, which user must own. To someone who
// isn't in it, it doesn't exist. Called with u.mu held.
func (u *Users) ownMailbox(user, id string) (*SharedMailbox, error) {
	box, err := u.loadMailbox(id)
	if err != nil {
		return nil, err
	}
	switch {
	case box.Owner == user:
		return box, nil
	case box.has(user):
		return nil, errOwnerOnly
	}
	return nil, errNotShared
}

// mailbox is the shared mailbox id, for user, who must be in it.
func (u *Users) mailbox(user, id string) (*SharedMailbox, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, err := u.loadMailbox(id)
	if err != nil {
		return nil, err
	}
	if !box.has(user) {
		return nil, errNotShared
	}
	return box, nil
}

// share gives user's mailbox id a record of its own. Interrupted, the
// mailbox is still the user's alone, and shared anew the next time.
func (u *Users) share(user, name string, key []byte, id string) error {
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
		if box, err := u.loadMailbox(id); err == nil && box.has(user) {
			return errAlreadyShared
		}
		return errUnknownAccount
	}
	if box, err := u.loadMailbox(id); err == nil && box.Owner != user {
		return fmt.Errorf("mailbox %s has another owner", id)
	} else if err != nil && !errors.Is(err, errNotShared) {
		return err
	}
	v, err := u.readVault(user, key)
	if errors.Is(err, errVaultSealed) || (err == nil && v.Secrets[id] == nil) {
		return errNoSecret
	}
	if err != nil {
		return err
	}
	box := &SharedMailbox{
		ID: id, Created: u.now().UTC(), Owner: user, OwnerName: name,
		Account: record.Accounts[i], Folders: sharedFoldersAll,
	}
	if err := box.sealSecret(u.keys, v.Secrets[id]); err != nil {
		return err
	}
	if err := u.saveMailbox(box); err != nil {
		return err
	}
	record.Accounts = slices.Delete(slices.Clone(record.Accounts), i, i+1)
	record.Shared = append(slices.DeleteFunc(record.Shared, func(have string) bool { return have == id }), id)
	if err := u.save(record); err != nil {
		return err
	}
	u.dropSecret(user, key, id)
	return nil
}

// stopSharing makes the mailbox id its owner's alone again, and returns who
// was in it. First nobody else has it; what follows can be cut short and
// done again.
func (u *Users) stopSharing(user string, key []byte, id string) ([]string, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, err := u.ownMailbox(user, id)
	if err != nil {
		return nil, err
	}
	people := box.people()
	secret, err := box.openSecret(u.keys)
	if err != nil {
		return nil, err
	}
	box.Members, box.Invitations = nil, nil
	if err := u.saveMailbox(box); err != nil {
		return nil, err
	}
	for _, member := range people[1:] {
		u.forgetShared(member, id)
	}
	if err := u.setSecret(user, key, id, secret); err != nil {
		return people, err
	}
	record, err := u.load(user)
	if err != nil {
		return people, err
	}
	record.Shared = slices.DeleteFunc(record.Shared, func(have string) bool { return have == id })
	record.Accounts = append(record.Accounts, box.Account)
	if err := u.save(record); err != nil {
		return people, err
	}
	return people, u.removeMailbox(id)
}

// forgetShared takes the mailbox id off user's list. Only tidying up: the
// mailbox says already that they aren't in it. Called with u.mu held.
func (u *Users) forgetShared(user, id string) {
	record, err := u.load(user)
	if err != nil {
		return
	}
	kept := slices.DeleteFunc(slices.Clone(record.Shared), func(have string) bool { return have == id })
	if len(kept) == len(record.Shared) {
		return
	}
	record.Shared = kept
	_ = u.save(record)
}

// setPermanentDelete says whether the members of user's mailbox id may
// delete its mail for good.
func (u *Users) setPermanentDelete(user, id string, allowed bool) ([]string, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, err := u.ownMailbox(user, id)
	if err != nil {
		return nil, err
	}
	box.PermanentDelete = allowed
	return box.people(), u.saveMailbox(box)
}

// removeMember takes the member with member ID member off user's mailbox id,
// and returns their user ID: from here on they have no access.
func (u *Users) removeMember(user, id, member string) (string, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, err := u.ownMailbox(user, id)
	if err != nil {
		return "", err
	}
	i := slices.IndexFunc(box.Members, func(have SharedMember) bool { return have.ID == member })
	if i < 0 {
		// Gone already: nothing left to do.
		return "", nil
	}
	removed := box.Members[i].User
	return removed, u.takeOff(box, i)
}

// leave takes user off the mailbox id, shared with them.
func (u *Users) leave(user, id string) error {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, err := u.loadMailbox(id)
	if err != nil {
		return err
	}
	if box.Owner == user {
		return errOwnerLeaves
	}
	i := box.member(user)
	if i < 0 {
		return errNotShared
	}
	return u.takeOff(box, i)
}

// takeOff removes box's member i. Called with u.mu held.
func (u *Users) takeOff(box *SharedMailbox, i int) error {
	user := box.Members[i].User
	box.Members = slices.Delete(box.Members, i, i+1)
	if err := u.saveMailbox(box); err != nil {
		return err
	}
	u.forgetShared(user, box.ID)
	return nil
}

// An invitation's token names its mailbox, so that it is found, and has a
// random part nobody can guess.
var validInvitation = regexp.MustCompile(`^([0-9a-f]{12})\.[A-Za-z0-9_-]{43}$`)

func invitationHash(token string) []byte {
	sum := sha256.Sum256([]byte("meron-invitation:" + token))
	return sum[:]
}

// invite makes an invitation to user's mailbox id, for whoever takes it up
// first, and returns its token: it can't be had again.
func (u *Users) invite(user, id string) (token string, invitation SharedInvitation, err error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, err := u.ownMailbox(user, id)
	if err != nil {
		return "", invitation, err
	}
	now := u.now().UTC()
	open := 0
	for _, have := range box.Invitations {
		if now.Before(have.Expires) {
			open++
		}
	}
	if len(box.people())+open >= maxSharedPeople {
		return "", invitation, errMailboxFull
	}
	token = strings.TrimPrefix(id, "mail-") + "." + randomURLToken()
	invitation = SharedInvitation{ID: randomID(), Hash: invitationHash(token), Created: now, Expires: now.Add(invitationLife)}
	box.Invitations = append(box.Invitations, invitation)
	return token, invitation, u.saveMailbox(box)
}

func randomID() string {
	random := make([]byte, 8)
	_, _ = rand.Read(random)
	return hex.EncodeToString(random)
}

func (u *Users) revokeInvitation(user, id, invitation string) error {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, err := u.ownMailbox(user, id)
	if err != nil {
		return err
	}
	box.Invitations = slices.DeleteFunc(box.Invitations, func(have SharedInvitation) bool { return have.ID == invitation })
	return u.saveMailbox(box)
}

// invited is the mailbox token invites to, and which of its invitations it
// is. Called with u.mu held.
func (u *Users) invited(token string) (*SharedMailbox, int, error) {
	match := validInvitation.FindStringSubmatch(token)
	if match == nil {
		return nil, 0, errInvitation
	}
	box, err := u.loadMailbox("mail-" + match[1])
	if errors.Is(err, errNotShared) {
		return nil, 0, errInvitation
	}
	if err != nil {
		return nil, 0, err
	}
	hash := invitationHash(token)
	i := slices.IndexFunc(box.Invitations, func(have SharedInvitation) bool {
		return subtle.ConstantTimeCompare(have.Hash, hash) == 1 && u.now().Before(have.Expires)
	})
	if i < 0 {
		return nil, 0, errInvitation
	}
	return box, i, nil
}

// invitation is the mailbox token invites user to, if they can join it.
func (u *Users) invitation(user, token string) (*SharedMailbox, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, _, _, err := u.joinable(user, token)
	return box, err
}

func (u *Users) joinable(user, token string) (*SharedMailbox, int, *User, error) {
	box, i, err := u.invited(token)
	if err != nil {
		return nil, 0, nil, err
	}
	if box.has(user) {
		return nil, 0, nil, errOwnInvitation
	}
	record, err := u.load(user)
	if err != nil {
		return nil, 0, nil, err
	}
	if slices.ContainsFunc(record.Accounts, func(account MailAccount) bool { return account.ID == box.ID }) {
		return nil, 0, nil, errDuplicateMailbox
	}
	if err := u.roomFor(record, box.Account.Email); err != nil {
		return nil, 0, nil, err
	}
	return box, i, record, nil
}

// join takes up the invitation token for user, who signs in as name, and
// uses it up.
func (u *Users) join(user, name, token string) (*SharedMailbox, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	box, i, record, err := u.joinable(user, token)
	if err != nil {
		return nil, err
	}
	// Their own list first: until the mailbox has them, it gives nothing.
	if !slices.Contains(record.Shared, box.ID) {
		record.Shared = append(record.Shared, box.ID)
		if err := u.save(record); err != nil {
			return nil, err
		}
	}
	box.Invitations = slices.Delete(box.Invitations, i, i+1)
	box.Members = append(box.Members, SharedMember{ID: randomID(), User: user, Name: name, Joined: u.now().UTC()})
	if err := u.saveMailbox(box); err != nil {
		return nil, err
	}
	return box, nil
}

// leaveAll takes a user about to be removed out of every shared mailbox: one
// of their own goes, for everyone. Called with u.mu held.
func (u *Users) leaveAll(record *User) error {
	for _, id := range record.Shared {
		box, err := u.loadMailbox(id)
		if errors.Is(err, errNotShared) {
			continue
		}
		if err != nil {
			return err
		}
		if box.Owner == record.ID {
			if err := u.removeMailbox(id); err != nil {
				return err
			}
			for _, member := range box.Members {
				u.forgetShared(member.User, id)
			}
			continue
		}
		if i := box.member(record.ID); i >= 0 {
			if err := u.takeOff(box, i); err != nil {
				return err
			}
		}
	}
	return nil
}

// reconcileShared goes over the shared mailboxes as the gateway starts: one
// its owner's record doesn't list goes, what share or stopSharing left when
// cut short (the owner has it as a mailbox of their own); and where mailboxes
// are on the configured servers only, the rest are put there, as they are
// used whether or not their owner signs in again (onConfiguredServers).
func (u *Users) reconcileShared(cfg Config) error {
	entries, err := os.ReadDir(filepath.Join(u.data, "mailboxes"))
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	for _, entry := range entries {
		box, err := u.loadMailbox(entry.Name())
		if errors.Is(err, errNotShared) {
			continue
		}
		if err != nil {
			return err
		}
		owner, err := u.load(box.Owner)
		if err != nil {
			// Theirs to tell: not to be lost for a record that can't be read.
			log.Printf("shared mailbox %s: its owner's %v", box.ID, err)
		} else if !slices.Contains(owner.Shared, box.ID) {
			if err := u.removeMailbox(box.ID); err != nil {
				return err
			}
			continue
		}
		account := &box.Account
		if cfg.MailboxHosts == mailboxHostsAny || (account.IMAP == cfg.IMAP && account.SMTP == cfg.SMTP && account.Username == "") {
			continue
		}
		account.IMAP, account.SMTP, account.Username = cfg.IMAP, cfg.SMTP, ""
		if err := u.saveMailbox(box); err != nil {
			return err
		}
	}
	return nil
}
