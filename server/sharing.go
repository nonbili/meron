package main

import (
	"context"
	"encoding/json"
	"errors"
	"log"
	"net/http"
	"slices"
	"strings"
	"sync"
	"time"
)

// The commands and pages of shared mailboxes (mailboxes.go), and what keeps
// everyone's copies of one alike: what someone in it does is told to the
// others' pages at once (tellOthers), rather than found at their next poll.

// sharedCommands are the commands of shared mailboxes, answered by the
// gateway itself.
var sharedCommands = map[string]bool{
	"shared.share":              true,
	"shared.stop":               true,
	"shared.members":            true,
	"shared.setPermanentDelete": true,
	"shared.invite":             true,
	"shared.revokeInvite":       true,
	"shared.removeMember":       true,
	"shared.leave":              true,
	"shared.invitation":         true,
	"shared.join":               true,
}

// startsSharing are those that let someone in, refused with sharing off.
var startsSharing = map[string]bool{
	"shared.share":      true,
	"shared.invite":     true,
	"shared.invitation": true,
	"shared.join":       true,
}

// sharedPerson is someone in a mailbox, as the others see them.
type sharedPerson struct {
	// ID names a member to remove; the owner has none.
	ID     string    `json:"id,omitempty"`
	Name   string    `json:"name"`
	Owner  bool      `json:"owner"`
	You    bool      `json:"you"`
	Joined time.Time `json:"joined"`
}

// sharedInfo is what the app shows of a shared mailbox.
type sharedInfo struct {
	ID              string         `json:"id"`
	Email           string         `json:"email"`
	Owner           bool           `json:"owner"`
	PermanentDelete bool           `json:"permanent_delete"`
	MaxPeople       int            `json:"max_people"`
	People          []sharedPerson `json:"people"`
	// Invitations not taken up yet: the owner's to see.
	Invitations []sharedInvite `json:"invitations"`
}

type sharedInvite struct {
	ID      string    `json:"id"`
	Created time.Time `json:"created"`
	Expires time.Time `json:"expires"`
	// Path is the invitation's page on this gateway, with its token: given
	// once, as it is made.
	Path string `json:"path,omitempty"`
}

func infoOf(box *SharedMailbox, user string, now time.Time) sharedInfo {
	info := sharedInfo{
		ID: box.ID, Email: box.Account.Email, Owner: box.Owner == user, PermanentDelete: box.PermanentDelete,
		MaxPeople:   maxSharedPeople,
		People:      []sharedPerson{{Name: box.OwnerName, Owner: true, You: box.Owner == user, Joined: box.Created}},
		Invitations: []sharedInvite{},
	}
	for _, member := range box.Members {
		info.People = append(info.People, sharedPerson{ID: member.ID, Name: member.Name, You: member.User == user, Joined: member.Joined})
	}
	if info.Owner {
		for _, invitation := range box.Invitations {
			if now.Before(invitation.Expires) {
				info.Invitations = append(info.Invitations, sharedInvite{ID: invitation.ID, Created: invitation.Created, Expires: invitation.Expires})
			}
		}
	}
	return info
}

// sharingRefusal is err as the user is told it, when it is theirs to know.
func sharingRefusal(err error) error {
	switch {
	case errors.Is(err, errNotShared):
		return &userError{"This mailbox isn't shared with you."}
	case errors.Is(err, errAlreadyShared):
		return &userError{"This mailbox is shared already."}
	case errors.Is(err, errOwnerOnly):
		return &userError{"Only the owner of this shared mailbox can do that."}
	case errors.Is(err, errOwnerLeaves):
		return &userError{"This mailbox is yours: stop sharing it instead."}
	case errors.Is(err, errMailboxFull):
		return &userError{"There is no room for anyone else in this mailbox."}
	case errors.Is(err, errInvitation):
		return &userError{"This invitation was used, withdrawn, or has expired. Ask for another."}
	case errors.Is(err, errOwnInvitation):
		return &userError{"You are in this mailbox already."}
	case errors.Is(err, errNoSecret):
		return &userError{"Reconnect this mailbox before you share it."}
	case errors.Is(err, errSignInAccount):
		return &userError{"The mailbox you sign in with can't be shared: its password is your sign-in."}
	case errors.Is(err, errDuplicateMailbox):
		return &userError{"You have this mailbox already. Remove it first, then open the invitation again."}
	}
	return refusal(err)
}

func (s *Server) sharedCommand(ctx context.Context, session *Session, creds *userCredentials, method string, params json.RawMessage) (any, error) {
	if startsSharing[method] && !s.cfg.Sharing {
		return nil, &userError{"Mailboxes can't be shared on this server."}
	}
	var request struct {
		ID         string `json:"id"`
		Enabled    bool   `json:"enabled"`
		Invitation string `json:"invitation"`
		Member     string `json:"member"`
		Token      string `json:"token"`
	}
	if err := json.Unmarshal(params, &request); err != nil {
		return nil, &userError{"bad request"}
	}
	user, id := session.User, request.ID
	var err error
	switch method {
	case "shared.members":
	case "shared.share":
		var key []byte
		if key, err = creds.vaultKey(); err == nil {
			err = s.users.share(user, session.Email, key, id)
		}
		if err == nil {
			s.accountsChanged(session)
			s.announceAccount(user, id)
		}
	case "shared.stop":
		var key []byte
		var people []string
		if key, err = creds.vaultKey(); err == nil {
			people, err = s.users.stopSharing(user, key, id)
		}
		s.sharedChanged(slices.DeleteFunc(people, func(other string) bool { return other == user }), id)
		if err != nil {
			return nil, sharingRefusal(err)
		}
		s.accountsChanged(session)
		s.announceAccount(user, id)
		return map[string]bool{"ok": true}, nil
	case "shared.setPermanentDelete":
		var people []string
		people, err = s.users.setPermanentDelete(user, id, request.Enabled)
		s.sharedChanged(people, id)
	case "shared.invite":
		token, invitation, err := s.users.invite(user, id)
		if err != nil {
			return nil, sharingRefusal(err)
		}
		return sharedInvite{ID: invitation.ID, Created: invitation.Created, Expires: invitation.Expires, Path: joinPath + token}, nil
	case "shared.revokeInvite":
		err = s.users.revokeInvitation(user, id, request.Invitation)
	case "shared.removeMember":
		var removed string
		if removed, err = s.users.removeMember(user, id, request.Member); err == nil && removed != "" {
			s.sharedChanged([]string{removed}, id)
		}
	case "shared.leave":
		return s.leaveShared(ctx, session, id)
	case "shared.invitation":
		box, err := s.users.invitation(user, request.Token)
		if err != nil {
			return nil, sharingRefusal(err)
		}
		return map[string]any{"email": box.Account.Email, "owner": box.OwnerName, "permanent_delete": box.PermanentDelete}, nil
	case "shared.join":
		box, err := s.users.join(user, session.Email, request.Token)
		if err != nil {
			return nil, sharingRefusal(err)
		}
		s.accountsChanged(session)
		s.announceAccount(user, box.ID)
		return map[string]any{"ok": true, "id": box.ID, "email": box.Account.Email}, nil
	}
	if err != nil {
		return nil, sharingRefusal(err)
	}
	box, err := s.users.mailbox(user, id)
	if err != nil {
		return nil, sharingRefusal(err)
	}
	return infoOf(box, user, time.Now()), nil
}

// leaveShared takes session's user off the mailbox id, shared with them.
func (s *Server) leaveShared(ctx context.Context, session *Session, id string) (any, error) {
	if err := s.users.leave(session.User, id); err != nil {
		return nil, sharingRefusal(err)
	}
	s.accountsChanged(session)
	defer s.announceAccount(session.User, id)
	s.dropStoredMail(ctx, session)
	return map[string]bool{"ok": true}, nil
}

// dropStoredMail starts session's user's next worker, which removes the mail
// of a mailbox they no longer have from their store: now, rather than at
// their next request.
func (s *Server) dropStoredMail(ctx context.Context, session *Session) {
	ctx, cancel := context.WithTimeout(ctx, time.Minute)
	defer cancel()
	if _, err := s.pool.Call(ctx, session, "ping", nil); err != nil {
		log.Printf("removed mailbox of %s: %v", shortUser(session.User), err)
	}
}

// sharedChanged has users, in the shared mailbox id or just removed from it,
// take up what changed about it. Their running workers were started with what
// it was: their next requests go to new ones, which delete the mail of a
// mailbox they are no longer in.
func (s *Server) sharedChanged(users []string, id string) {
	for _, user := range users {
		s.pool.Stop(user)
		if s.watchers != nil {
			s.watchers.reload(user)
		}
		s.announceAccount(user, id)
	}
}

// changesMail are the commands whose effect on a shared mailbox the others
// in it are told of.
var changesMail = map[string]bool{
	"mail.markRead":     true,
	"mail.markStarred":  true,
	"mail.markAllRead":  true,
	"mail.setTags":      true,
	"mail.delete":       true,
	"mail.move":         true,
	"mail.copy":         true,
	"mail.archive":      true,
	"mail.emptyFolder":  true,
	"mail.folderCreate": true,
	"mail.folderDelete": true,
	"mail.folderRename": true,
}

// tellOthers tells the others in a shared mailbox what session's user's
// request, answered with result, changed there.
func (s *Server) tellOthers(user, method string, params, result json.RawMessage) {
	if !changesMail[method] {
		return
	}
	var asked struct {
		AccountID     string `json:"account_id"`
		ThreadID      string `json:"thread_id"`
		Folder        string `json:"folder"`
		TargetAccount string `json:"target_account_id"`
		TargetFolder  string `json:"target_folder_id"`
	}
	_ = json.Unmarshal(params, &asked)
	var answer struct {
		Change struct {
			AccountID    string `json:"account_id"`
			SourceFolder string `json:"source_folder"`
			TargetFolder string `json:"target_folder"`
		} `json:"change"`
	}
	_ = json.Unmarshal(result, &answer)
	account, folder := answer.Change.AccountID, answer.Change.SourceFolder
	if account == "" {
		account = asked.AccountID
	}
	if account == "" {
		// account#folder#key: a folder may have a # of its own.
		first, last := strings.Index(asked.ThreadID, "#"), strings.LastIndex(asked.ThreadID, "#")
		if first > 0 && last > first {
			account, folder = asked.ThreadID[:first], asked.ThreadID[first+1:last]
		}
	}
	if folder == "" {
		folder = asked.Folder
	}
	target := answer.Change.TargetFolder
	if target == "" {
		target = asked.TargetFolder
	}
	if asked.TargetAccount != "" && asked.TargetAccount != account {
		s.sharedMailChanged(user, asked.TargetAccount, target)
		target = ""
	}
	s.sharedMailChanged(user, account, folder, target)
}

// sharedEvent sees each event a worker sends its user: a message of theirs
// filed in the Sent folder of a shared mailbox is news to the others.
func (s *Server) sharedEvent(user, event string, detail json.RawMessage) {
	if event != "mail.sentCopyCached" {
		return
	}
	var sent struct {
		Account string `json:"account"`
		Folder  string `json:"sent_folder"`
	}
	if json.Unmarshal(detail, &sent) == nil && sent.Folder != "" {
		s.sharedMailChanged(user, sent.Account, sent.Folder)
	}
}

// othersQuiet gathers what someone does in close succession into one event
// for the others.
const othersQuiet = 300 * time.Millisecond

// othersNews is what is about to be told: the folders changed, by who
// changed them and in which mailbox.
type othersNews struct {
	mu      sync.Mutex
	folders map[[2]string][]string
}

// sharedMailChanged tells the pages of everyone in the shared mailbox id but
// user, whose doing it was, to sync folders of it.
func (s *Server) sharedMailChanged(user, id string, folders ...string) {
	if len(s.users.sharedPeople(user, id)) < 2 {
		return
	}
	news, key := &s.news, [2]string{user, id}
	news.mu.Lock()
	defer news.mu.Unlock()
	if news.folders == nil {
		news.folders = map[[2]string][]string{}
	}
	pending, waiting := news.folders[key]
	for _, folder := range folders {
		if folder != "" && !slices.Contains(pending, folder) {
			pending = append(pending, folder)
		}
	}
	news.folders[key] = pending
	if waiting {
		return
	}
	time.AfterFunc(othersQuiet, func() {
		news.mu.Lock()
		folders := news.folders[key]
		delete(news.folders, key)
		news.mu.Unlock()
		line, _ := json.Marshal(map[string]any{
			"event":  mailChangedEvent,
			"detail": map[string]any{"account_id": id, "folders": folders},
		})
		// Whoever is in it by now.
		for _, other := range s.users.sharedPeople(user, id) {
			if other != user {
				s.events.publish(other, line)
			}
		}
	})
}

const (
	joinPath   = "/join/"
	joinCookie = "meron_join"
	// joinLife is how long an opened invitation waits for its reader to
	// sign in, or sign up, before they have to open it again.
	joinLife = time.Hour
)

// joinPage opens an invitation: kept through a sign-in, wherever that leads,
// and then handed to the app, which asks before joining.
func (s *Server) joinPage(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	// The address has the token.
	w.Header().Set("Referrer-Policy", "no-referrer")
	if token := r.PathValue("token"); validInvitation.MatchString(token) {
		s.setJoinCookie(w, token, int(joinLife.Seconds()))
	}
	http.Redirect(w, r, "/", http.StatusSeeOther)
}

func (s *Server) setJoinCookie(w http.ResponseWriter, token string, maxAge int) {
	http.SetCookie(w, &http.Cookie{
		Name:     joinCookie,
		Value:    token,
		Path:     "/",
		MaxAge:   maxAge,
		HttpOnly: true,
		Secure:   !s.cfg.InsecureCookies,
		SameSite: http.SameSiteLaxMode,
	})
}

// openedInvitation takes the invitation the browser of a signed-in user
// opened, if any, and sends it to the app, in the part of the address no
// server sees; it reports whether it answered the request.
func (s *Server) openedInvitation(w http.ResponseWriter, r *http.Request) bool {
	cookie, err := r.Cookie(joinCookie)
	if err != nil || r.Method != http.MethodGet || r.URL.Path != "/" {
		return false
	}
	s.setJoinCookie(w, "", -1)
	if !validInvitation.MatchString(cookie.Value) {
		return false
	}
	w.Header().Set("Cache-Control", "no-store")
	http.Redirect(w, r, "/#join="+cookie.Value, http.StatusSeeOther)
	return true
}
