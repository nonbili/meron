package main

import (
	"bufio"
	"crypto/rand"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"syscall"
	"time"
)

// An administrator's commands, run with the data folder and master key
// settings only:
//
//	meron-server adduser <name>   make a user of the gateway's own
//	                              (MERON_SERVER_SIGNIN=local), the password
//	                              read from the first line on stdin
//	meron-server passwd <name>    give that user a new password, read so;
//	                              signs out every device and browser of theirs
//	meron-server deluser <name>   remove a user, by name or id, and all the
//	                              gateway keeps for them, sign-ins and mail
//	                              store alike
//	meron-server users            list the users, one per line
//	meron-server version          say which release this is
//	meron-server health           ask the running gateway whether it serves
//
// passwd and deluser change what a running gateway holds in memory, so they
// refuse to run while one runs on the same data folder.

// minAdminPassword is the shortest password the administrator may give a
// user: a gateway on the internet is guessed at from anywhere, and the rate
// limits slow guessing down without stopping it.
const minAdminPassword = 12

const commandUsage = `usage:
  meron-server adduser <name> < password
  meron-server passwd <name> < password
  meron-server deluser <name, id or id:<id>>
  meron-server users
  meron-server version
  meron-server health`

func command(args []string, getenv func(string) string, stdin io.Reader, stdout io.Writer) error {
	usage := errors.New(commandUsage)
	if len(args) == 0 {
		return usage
	}
	want := map[string]int{"adduser": 2, "passwd": 2, "deluser": 2, "users": 1, "version": 1, "health": 1}
	if n, ok := want[args[0]]; !ok || len(args) != n {
		return usage
	}
	// These two need no data folder.
	switch args[0] {
	case "version":
		_, err := fmt.Fprintln(stdout, buildVersion())
		return err
	case "health":
		return checkHealth(getenv)
	}
	data := getenv("MERON_SERVER_DATA")
	if data == "" {
		return errors.New("MERON_SERVER_DATA is required")
	}
	// Before the master key, which a new folder is given on first use. Only
	// adduser writes to a folder no gateway has run on yet.
	checked := func(data string) error { _, err := checkFormat(data); return err }
	if args[0] == "adduser" {
		checked = openFormat
	}
	if err := checked(data); err != nil {
		return err
	}
	keys, err := openKeys(data, or(getenv("MERON_SERVER_MASTER_KEY"), filepath.Join(data, "master.key")))
	if err != nil {
		return fmt.Errorf("master key: %w", err)
	}
	users := newUsers(data, keys)
	switch args[0] {
	case "adduser":
		password, err := readAdminPassword(stdin)
		if err != nil {
			return err
		}
		user, err := users.createLocal(args[1], password)
		if err != nil {
			return err
		}
		_, err = fmt.Fprintf(stdout, "created %s (%s)\n", normalizeUserName(args[1]), user.ID)
		return err
	case "users":
		return listUsers(users, stdout)
	}
	unlock, err := lockData(data, false)
	if err != nil {
		return err
	}
	defer unlock()
	switch args[0] {
	case "passwd":
		password, err := readAdminPassword(stdin)
		if err != nil {
			return err
		}
		user, err := users.setLocalPassword(args[1], password)
		if err != nil {
			return err
		}
		_, err = fmt.Fprintf(stdout, "changed the password of %s (%s): every device and browser of theirs is signed out, and mailboxes they added ask to be reconnected\n", normalizeUserName(args[1]), user.ID)
		return err
	default: // deluser
		user, name, err := users.removeUser(args[1])
		if err != nil {
			return err
		}
		_, err = fmt.Fprintf(stdout, "removed %s (%s)\n", name, user.ID)
		return err
	}
}

// readAdminPassword reads a password from the first line of stdin.
func readAdminPassword(stdin io.Reader) (string, error) {
	line, err := bufio.NewReader(io.LimitReader(stdin, 4096)).ReadString('\n')
	if err != nil && !errors.Is(err, io.EOF) {
		return "", err
	}
	password := strings.TrimRight(line, "\r\n")
	if password == "" {
		return "", errors.New("give the password on stdin")
	}
	if len([]rune(password)) < minAdminPassword {
		return "", fmt.Errorf("a password is at least %d characters", minAdminPassword)
	}
	return password, nil
}

// lockData takes the data folder's lock: the gateway holds it while it runs
// (wait), and the commands that change what it holds in memory take it, not
// waiting, to refuse to run beside it. It returns the release.
func lockData(data string, wait bool) (func(), error) {
	if err := os.MkdirAll(data, 0o700); err != nil {
		return nil, err
	}
	file, err := os.OpenFile(filepath.Join(data, ".lock"), os.O_RDWR|os.O_CREATE, 0o600)
	if err != nil {
		return nil, err
	}
	how := syscall.LOCK_EX
	if !wait {
		how |= syscall.LOCK_NB
	}
	if err := syscall.Flock(int(file.Fd()), how); err != nil {
		_ = file.Close()
		if errors.Is(err, syscall.EWOULDBLOCK) {
			return nil, errors.New("meron-server is running on this data folder: stop it first")
		}
		return nil, fmt.Errorf("lock %s: %w", data, err)
	}
	return func() {
		_ = syscall.Flock(int(file.Fd()), syscall.LOCK_UN)
		_ = file.Close()
	}, nil
}

// setLocalPassword gives the user of the gateway's own signing in as name a
// new password. Their sessions and devices, which hold the old one, stop
// working (restore refuses those from before), as does the vault sealed
// under it: its mailboxes ask to be reconnected. With the devices go their
// push registrations and the copy of the mailboxes' secrets kept for them.
func (u *Users) setLocalPassword(name, password string) (*User, error) {
	name = normalizeUserName(name)
	if password == "" || len(password) > 1024 {
		return nil, errors.New("a password is 1 to 1024 bytes")
	}
	user, err := u.localUser(name, "")
	if errors.Is(err, errNoUser) {
		return nil, fmt.Errorf("no user %s", name)
	}
	if err != nil {
		return nil, err
	}
	if user.Login == nil || user.Login.Name != name {
		return nil, fmt.Errorf("user record: not a local user")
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
	// What the old password sealed, or kept for the devices signed in with
	// it, goes first: cut short here, the old password still works and the
	// command is run again; past it, nothing of the old one is left to use.
	profile := profileDir(u.data, user.ID)
	for _, file := range []string{"vault.json", "background.json", "push.json"} {
		if err := os.Remove(filepath.Join(profile, file)); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return nil, err
		}
	}
	if err := syncDir(profile); err != nil {
		return nil, err
	}
	// A new generation: sessions and devices of the old one aren't brought
	// back (restore), whatever the clock says.
	user.Login = &LocalLogin{
		Name: name, Salt: salt, Iterations: iterations, Hash: hash,
		Generation: user.Login.Generation + 1,
	}
	if err := u.save(user); err != nil {
		return nil, err
	}
	return user, nil
}

// removeUser removes the user who signs in as name, or whose id it is:
// every sign-in that leads to them first, so that none of their sessions or
// devices is brought back, then their folder. Interrupted, it is run again
// with the id, which `users` still lists while the folder is there.
func (u *Users) removeUser(name string) (*User, string, error) {
	user, shown, err := u.userByName(name)
	if err != nil {
		return nil, "", err
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	signins := filepath.Join(u.data, "signins")
	entries, err := os.ReadDir(signins)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return nil, "", err
	}
	for _, entry := range entries {
		index := filepath.Join(signins, entry.Name())
		raw, err := os.ReadFile(index)
		if errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if err != nil {
			// It may lead to this user: left behind, it would lead to no one
			// and keep the name from being signed in with again.
			return nil, "", err
		}
		if strings.TrimSpace(string(raw)) != user.ID {
			continue
		}
		if err := os.Remove(index); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return nil, "", err
		}
	}
	if len(entries) > 0 {
		if err := syncDir(signins); err != nil {
			return nil, "", err
		}
	}
	// Out of the mailboxes shared with them; those they share go.
	if err := u.leaveAll(user); err != nil {
		return nil, "", err
	}
	if err := os.RemoveAll(profileDir(u.data, user.ID)); err != nil {
		return nil, "", err
	}
	return user, shown, nil
}

// userByName finds the user name names: by their id, or by the name they
// sign in with, a user name of the gateway's own (folded to lower case) or
// a mailbox's address (its domain folded: its local part may tell mailboxes
// apart). It also returns the name as found. A name that leads to two users
// (a user name and a mailbox's address alike, or a user name that is also
// another's id) is refused: the id says which.
func (u *Users) userByName(name string) (*User, string, error) {
	name = strings.TrimSpace(name)
	type found struct {
		user  *User
		shown string
	}
	var matches []found
	add := func(user *User, shown string) {
		for _, match := range matches {
			if match.user.ID == user.ID {
				return
			}
		}
		matches = append(matches, found{user, shown})
	}
	// "id:" names an id alone: user names have no colon.
	id, byID := strings.CutPrefix(name, "id:")
	if byID && !validUserID.MatchString(id) {
		return nil, "", fmt.Errorf("no user %s", name)
	}
	if validUserID.MatchString(id) {
		name = id
		u.mu.Lock()
		user, err := u.load(name)
		u.mu.Unlock()
		switch {
		case err == nil:
			add(user, name)
		case errors.Is(err, fs.ErrNotExist):
			// What a deletion cut short left: the folder, its record gone.
			if _, statErr := os.Stat(profileDir(u.data, name)); statErr == nil {
				add(&User{ID: name}, name)
			}
		default:
			return nil, "", err
		}
	}
	if byID {
		if len(matches) == 0 {
			return nil, "", fmt.Errorf("no user %s", name)
		}
		return matches[0].user, matches[0].shown, nil
	}
	local := normalizeUserName(name)
	if user, err := u.localUser(local, ""); err == nil {
		add(user, local)
	} else if !errors.Is(err, errNoUser) {
		return nil, "", err
	}
	address := mailboxIdentity(name)
	user, err := u.indexedUser(filepath.Join(u.data, "signins", u.keys.signInKey("imap:"+address)))
	if err != nil {
		return nil, "", err
	}
	if user != nil {
		add(user, address)
	}
	switch len(matches) {
	case 0:
		return nil, "", fmt.Errorf("no user %s", name)
	case 1:
		return matches[0].user, matches[0].shown, nil
	}
	ids := make([]string, len(matches))
	for i, match := range matches {
		ids[i] = match.user.ID
	}
	return nil, "", fmt.Errorf("%s leads to more than one user (%s): give id:<id> of the one meant", name, strings.Join(ids, ", "))
}

// indexedUser returns the user the sign-in index leads to, or nil for none.
func (u *Users) indexedUser(index string) (*User, error) {
	raw, err := os.ReadFile(index)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	id := strings.TrimSpace(string(raw))
	if !validUserID.MatchString(id) {
		return nil, fmt.Errorf("sign-in index: bad user id")
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	return u.load(id)
}

// listUsers writes each user's sign-in name (a user name, or the address
// of the mailbox they sign in with), id, mailbox count and creation date.
func listUsers(u *Users, stdout io.Writer) error {
	entries, err := os.ReadDir(filepath.Join(u.data, "users"))
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	var lines []string
	for _, entry := range entries {
		if !entry.IsDir() || !validUserID.MatchString(entry.Name()) {
			continue
		}
		u.mu.Lock()
		user, err := u.load(entry.Name())
		u.mu.Unlock()
		if err != nil {
			lines = append(lines, fmt.Sprintf("?\t%s\t(unreadable: %v)", entry.Name(), err))
			continue
		}
		name := "?"
		if user.Login != nil {
			name = user.Login.Name
		} else if user.OIDC != nil {
			name = user.OIDC.Name
		} else {
			for _, account := range user.Accounts {
				if account.ID == mailAccount {
					name = account.Email
				}
			}
		}
		lines = append(lines, fmt.Sprintf("%s\t%s\t%d mailboxes\tsince %s", name, user.ID, len(user.Accounts)+len(user.Shared), user.Created.Format(time.DateOnly)))
	}
	sort.Strings(lines)
	for _, line := range lines {
		if _, err := fmt.Fprintln(stdout, line); err != nil {
			return err
		}
	}
	return nil
}
