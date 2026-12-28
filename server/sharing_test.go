package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"
)

func sharingOn(cfg *Config) { cfg.Sharing = true }

// person is a signed-in user of a gateway, and all it has answered them.
type person struct {
	t      *testing.T
	g      *gateway
	client *http.Client
	email  string
	user   string
	events chan []byte
	heard  []string
}

func (g *gateway) person(t *testing.T, email string) *person {
	t.Helper()
	p := &person{t: t, g: g, client: g.client(), email: email}
	g.signIn(p.client, email, "user1password")
	p.user = g.userID(email)
	p.events, _ = g.srv.events.subscribe(p.user)
	return p
}

func (p *person) call(method string, params map[string]any) (int, map[string]json.RawMessage) {
	p.t.Helper()
	if params == nil {
		params = map[string]any{}
	}
	status, out := p.g.callWith(p.client, method, params)
	p.heard = append(p.heard, string(out["result"])+string(out["error"]))
	return status, out
}

// does is a call that must work, its answer read into result.
func (p *person) does(method string, params map[string]any, result any) {
	p.t.Helper()
	status, out := p.call(method, params)
	if status != http.StatusOK {
		p.t.Fatalf("%s: %s: %d %s", p.email, method, status, out["error"])
	}
	if result != nil {
		if err := json.Unmarshal(out["result"], result); err != nil {
			p.t.Fatal(err)
		}
	}
}

// refused is a call that must not work, for a reason they are told.
func (p *person) refused(why, method string, params map[string]any) {
	p.t.Helper()
	if status, out := p.call(method, params); status != http.StatusUnprocessableEntity || !strings.Contains(string(out["error"]), why) {
		p.t.Errorf("%s: %s: %d %s, want a refusal (%s)", p.email, method, status, out["error"], why)
	}
}

// add gives them the mailbox address, and shares it if shared.
func (p *person) add(address string, shared bool) string {
	p.t.Helper()
	var answer accountAnswer
	p.does("account.addPassword", map[string]any{"email": address, "password": "user1password", "display_name": "Team"}, &answer)
	if shared {
		p.does("shared.share", map[string]any{"id": answer.Account.ID}, nil)
	}
	return answer.Account.ID
}

func (p *person) invite(id string) string {
	p.t.Helper()
	var invitation sharedInvite
	p.does("shared.invite", map[string]any{"id": id}, &invitation)
	return strings.TrimPrefix(invitation.Path, joinPath)
}

func (p *person) accounts() []string {
	p.t.Helper()
	accounts, err := p.g.users.accountsOf(p.user)
	if err != nil {
		p.t.Fatal(err)
	}
	var emails []string
	for _, account := range accounts {
		emails = append(emails, account.Email)
	}
	return emails
}

func (p *person) secret(id string) (string, error) {
	secret, err := p.g.users.credentials(p.user, "user1password").Secrets(context.Background(), id)
	return string(secret), err
}

// A mailbox is shared through an invitation, opened before signing in:
// whoever joins has it among theirs, is told of neither its password nor who
// is invited, and may leave its settings alone. Removed, they have nothing
// left of it; and once its owner stops sharing it is theirs as before.
func TestSharedMailbox(t *testing.T) {
	g := newGateway(t, "/nonexistent", sharingOn)
	ada, bob, eve := g.person(t, "ada@mail.localhost"), g.person(t, "bob@mail.localhost"), g.person(t, "eve@mail.localhost")
	id := ada.add("team@mail.localhost", false)
	private := ada.add("private@mail.localhost", false)

	bob.refused("isn't shared", "shared.members", map[string]any{"id": id})
	ada.refused("isn't shared", "shared.invite", map[string]any{"id": id})
	ada.does("shared.share", map[string]any{"id": id}, nil)
	ada.refused("shared already", "shared.share", map[string]any{"id": id})
	ada.refused("your sign-in", "shared.share", map[string]any{"id": mailAccount})
	bob.refused("No such account", "shared.share", map[string]any{"id": id})
	if got := ada.accounts(); !slices.Contains(got, "team@mail.localhost") || len(got) != 3 {
		t.Fatalf("the owner's mailboxes: %v", got)
	}
	// Out of the vault, and in the clear nowhere.
	key, _ := g.users.vaultKey(ada.user, "user1password")
	if _, err := g.users.vaultSecret(ada.user, key, id); !errors.Is(err, errNoSecret) {
		t.Fatalf("the owner's vault still has the secret: %v", err)
	}
	sealed, err := os.ReadFile(g.users.mailboxPath(id))
	if err != nil || strings.Contains(string(sealed), "user1password") || strings.Contains(string(sealed), "team@") {
		t.Fatalf("mailbox record: %v, or in the clear", err)
	}

	// Opened signed out, the invitation is there after signing in.
	token := ada.invite(id)
	visitor := g.client()
	page := func(path string) *http.Response {
		t.Helper()
		request, _ := http.NewRequest("GET", g.server.URL+path, nil)
		request.Header.Set("Accept", "text/html")
		response, err := visitor.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		_ = response.Body.Close()
		return response
	}
	if response := page(joinPath + token); response.Header.Get("Location") != "/" || response.Header.Get("Referrer-Policy") != "no-referrer" {
		t.Fatalf("the invitation's page: %d %v", response.StatusCode, response.Header)
	}
	if response := page("/"); response.Header.Get("Location") != "/sign-in" {
		t.Fatalf("signed out: %v", response.Header)
	}
	g.signIn(visitor, bob.email, "user1password")
	if response := page("/"); response.Header.Get("Location") != "/#join="+token {
		t.Fatalf("signed in: %v", response.Header)
	}
	if response := page("/"); response.StatusCode != http.StatusOK {
		t.Fatalf("the invitation is handed over twice: %d", response.StatusCode)
	}

	var offer struct{ Email, Owner string }
	bob.does("shared.invitation", map[string]any{"token": token}, &offer)
	if offer.Email != "team@mail.localhost" || offer.Owner != ada.email {
		t.Fatalf("offer: %+v", offer)
	}
	if got := bob.accounts(); len(got) != 1 {
		t.Fatalf("looking at an invitation joined: %v", got)
	}
	ada.refused("already", "shared.join", map[string]any{"token": token})
	bob.does("shared.join", map[string]any{"token": token}, nil)
	eve.refused("Ask for another", "shared.join", map[string]any{"token": token})
	if got := bob.accounts(); !slices.Equal(got, []string{"bob@mail.localhost", "team@mail.localhost"}) {
		t.Fatalf("the member's mailboxes: %v", got)
	}
	if got := accountChanges(t, bob.events); !slices.Contains(got, id) {
		t.Fatalf("the member's pages weren't told: %v", got)
	}
	account, err := g.users.account(bob.user, id)
	if err != nil || account.Shared == nil || !account.Shared.Member || account.Shared.PermanentDelete {
		t.Fatalf("the member's mailbox: %+v %v", account, err)
	}
	if secret, err := bob.secret(id); err != nil || !strings.Contains(secret, "user1password") {
		t.Fatalf("the member's worker gets %s %v", secret, err)
	}

	// The mailbox itself is its owner's, and other mailboxes are nobody's.
	const owner = "Only the owner"
	for method, params := range map[string]map[string]any{
		"shared.stop":               {},
		"shared.invite":             {},
		"shared.revokeInvite":       {"invitation": "x"},
		"shared.removeMember":       {"member": "x"},
		"shared.setPermanentDelete": {"enabled": true},
		"account.addPassword":       {"email": "team@mail.localhost", "password": "user1password"},
	} {
		params["id"] = id
		bob.refused(owner, method, params)
		delete(params, "id")
		params["id"] = private
		if status, _ := bob.call(method, params); status == http.StatusOK {
			t.Errorf("%s of a mailbox that isn't theirs", method)
		}
	}
	bob.refused("No such account", "account.remove", map[string]any{"id": private})
	bob.refused("isn't shared", "shared.leave", map[string]any{"id": private})
	if _, err := bob.secret(private); !errors.Is(err, errNoSecret) {
		t.Fatalf("the secret of a mailbox that isn't theirs: %v", err)
	}
	if _, err := eve.secret(id); !errors.Is(err, errNoSecret) {
		t.Fatalf("the secret for someone who isn't in the mailbox: %v", err)
	}
	ada.refused("stop sharing it instead", "shared.leave", map[string]any{"id": id})
	ada.refused("stop sharing it first", "account.remove", map[string]any{"id": id})

	second := ada.invite(id)
	var info sharedInfo
	bob.does("shared.members", map[string]any{"id": id}, &info)
	if info.Owner || len(info.People) != 2 || !info.People[0].Owner || !info.People[1].You || len(info.Invitations) != 0 {
		t.Fatalf("what a member sees: %+v", info)
	}
	ada.does("shared.setPermanentDelete", map[string]any{"id": id, "enabled": true}, &info)
	if !info.Owner || !info.PermanentDelete || len(info.Invitations) != 1 {
		t.Fatalf("what the owner sees: %+v", info)
	}
	if account, _ := g.users.account(bob.user, id); !account.Shared.PermanentDelete {
		t.Fatal("the member may still not delete for good")
	}
	ada.does("shared.revokeInvite", map[string]any{"id": id, "invitation": info.Invitations[0].ID}, nil)
	eve.refused("Ask for another", "shared.join", map[string]any{"token": second})

	accountChanges(t, bob.events)
	ada.does("shared.removeMember", map[string]any{"id": id, "member": info.People[1].ID}, &info)
	if got := bob.accounts(); len(got) != 1 {
		t.Fatalf("removed, they still have %v", got)
	}
	if _, err := bob.secret(id); !errors.Is(err, errNoSecret) {
		t.Fatalf("removed, their worker still gets the secret: %v", err)
	}
	if got := accountChanges(t, bob.events); !slices.Contains(got, id) {
		t.Fatalf("the removed member's pages weren't told: %v", got)
	}
	bob.refused("isn't shared", "shared.members", map[string]any{"id": id})

	// Back in, and out by themselves.
	bob.does("shared.join", map[string]any{"token": ada.invite(id)}, nil)
	bob.does("shared.leave", map[string]any{"id": id}, nil)
	// And once more, by removing it like any mailbox.
	bob.does("shared.join", map[string]any{"token": ada.invite(id)}, nil)
	bob.does("account.remove", map[string]any{"id": id}, nil)
	if got := bob.accounts(); len(got) != 1 {
		t.Fatalf("having left, they have %v", got)
	}

	bob.does("shared.join", map[string]any{"token": ada.invite(id)}, nil)
	unused := ada.invite(id)
	ada.does("shared.stop", map[string]any{"id": id}, nil)
	eve.refused("Ask for another", "shared.join", map[string]any{"token": unused})
	if got := bob.accounts(); len(got) != 1 {
		t.Fatalf("no longer shared, the member has %v", got)
	}
	account, err = g.users.account(ada.user, id)
	if err != nil || account.Shared != nil || account.Email != "team@mail.localhost" {
		t.Fatalf("the owner's again: %+v %v", account, err)
	}
	if secret, err := g.users.vaultSecret(ada.user, key, id); err != nil || !strings.Contains(string(secret), "user1password") {
		t.Fatalf("the owner's vault: %s %v", secret, err)
	}
	if _, err := os.Stat(g.users.mailboxDir(id)); !os.IsNotExist(err) {
		t.Fatalf("the mailbox's record is left: %v", err)
	}

	for _, member := range []*person{bob, eve} {
		if heard := strings.Join(member.heard, "\n"); strings.Contains(heard, "user1password") {
			t.Fatalf("%s was told the password", member.email)
		}
	}
}

// Nobody joins a mailbox they have, a full one, or with an invitation that
// has run out; and none is shared where the administrator doesn't let them.
func TestSharedMailboxRefusals(t *testing.T) {
	g := newGateway(t, "/nonexistent", sharingOn)
	ada, bob := g.person(t, "ada@mail.localhost"), g.person(t, "bob@mail.localhost")
	id := ada.add("team@mail.localhost", true)
	bobs := bob.add("Team@mail.localhost", false)
	token := ada.invite(id)
	// Its local part may tell mailboxes apart; the domain doesn't.
	bob.does("shared.invitation", map[string]any{"token": token}, nil)
	bob.does("account.remove", map[string]any{"id": bobs}, nil)
	bobs = bob.add("team@MAIL.localhost", false)
	bob.refused("You have this mailbox already", "shared.join", map[string]any{"token": token})
	bob.does("account.remove", map[string]any{"id": bobs}, nil)

	for _, bad := range []string{"", "x", token + "x", "../" + token, strings.ToUpper(token), "000000000000" + token[12:], token[:len(token)-1] + "~"} {
		bob.refused("Ask for another", "shared.join", map[string]any{"token": bad})
	}
	// The owner, and one invited already.
	for range maxSharedPeople - 2 {
		ada.invite(id)
	}
	ada.refused("no room", "shared.invite", map[string]any{"id": id})
	g.users.now = func() time.Time { return time.Now().Add(invitationLife) }
	bob.refused("Ask for another", "shared.join", map[string]any{"token": token})
	// Those that ran out make room.
	bob.does("shared.join", map[string]any{"token": ada.invite(id)}, nil)
	bob.refused("added already", "account.addPassword", map[string]any{"email": "team@mail.localhost", "password": "user1password"})

	off := newGateway(t, "/nonexistent")
	carol := off.person(t, "carol@mail.localhost")
	own := carol.add("team@mail.localhost", false)
	carol.refused("can't be shared on this server", "shared.share", map[string]any{"id": own})
	carol.refused("can't be shared on this server", "shared.join", map[string]any{"token": token})
	if slices.Contains(off.srv.serverInfo().Commands, "shared.share") || !slices.Contains(g.srv.serverInfo().Commands, "shared.share") {
		t.Fatal("the commands offered don't follow the setting")
	}
}

// The owner's new password reaches everyone's workers; the mailbox's servers
// follow the administrator's, whoever is around.
func TestSharedMailboxReconnects(t *testing.T) {
	g := newGateway(t, "/nonexistent", sharingOn)
	ada, bob := g.person(t, "ada@mail.localhost"), g.person(t, "bob@mail.localhost")
	id := ada.add("team@mail.localhost", true)
	bob.does("shared.join", map[string]any{"token": ada.invite(id)}, nil)
	g.srv.checkAccount = func(context.Context, MailAccount, string) error { return nil }
	accountChanges(t, bob.events)
	ada.does("account.addPassword", map[string]any{"id": id, "email": "team@mail.localhost", "password": "a new one"}, nil)
	if secret, err := bob.secret(id); err != nil || !strings.Contains(secret, "a new one") {
		t.Fatalf("the member's worker gets %s %v", secret, err)
	}
	if got := accountChanges(t, bob.events); !slices.Contains(got, id) {
		t.Fatalf("the member's pages weren't told: %v", got)
	}
	moved := g.cfg
	moved.IMAP.Port, moved.MailboxHosts = 10, mailboxHostsConfigured
	if err := g.users.reconcileShared(moved); err != nil {
		t.Fatal(err)
	}
	if account, _ := g.users.account(bob.user, id); account.IMAP.Port != 10 {
		t.Fatalf("the mailbox is still on %+v", account.IMAP)
	}
}

// One refresh token serves everyone's workers: whichever renews it, the
// mailbox keeps it, and a renewal of one replaced since is dropped.
func TestSharedMailboxKeepsRenewedTokens(t *testing.T) {
	g := newGateway(t, "/nonexistent", sharingOn)
	ada, bob, eve := g.person(t, "ada@mail.localhost"), g.person(t, "bob@mail.localhost"), g.person(t, "eve@mail.localhost")
	key, _ := g.users.vaultKey(ada.user, "user1password")
	account, err := g.users.addAccount(ada.user, key, MailAccount{Email: "team@gmail.com", Auth: authGmail},
		json.RawMessage(`{"access_token":"a1","refresh_token":"r1","grant_id":"g1","renewed_at":1}`))
	if err != nil {
		t.Fatal(err)
	}
	id := account.ID
	ada.does("shared.share", map[string]any{"id": id}, nil)
	bob.does("shared.join", map[string]any{"token": ada.invite(id)}, nil)
	renewed := func(p *person, access, refresh, grant string) string {
		t.Helper()
		detail, _ := json.Marshal(map[string]any{"account": id, "token_expires_at": 9, "secrets": map[string]string{"access_token": access, "refresh_token": refresh}})
		session := &Session{User: p.user, Credentials: g.users.credentials(p.user, "user1password")}
		g.srv.keepRenewed(session, detail, grant)
		secret, err := ada.secret(id)
		if err != nil {
			t.Fatal(err)
		}
		return secret
	}
	if got := renewed(bob, "a2", "r1", "r1"); !strings.Contains(got, `"a2"`) || !strings.Contains(got, `"g1"`) {
		t.Fatalf("a member's renewal: %s", got)
	}
	if got := renewed(ada, "a3", "r2", "r1"); !strings.Contains(got, `"r2"`) {
		t.Fatalf("the owner's renewal: %s", got)
	}
	if got := renewed(bob, "late", "r1", "r1"); !strings.Contains(got, `"a3"`) {
		t.Fatalf("a renewal of the token before was kept: %s", got)
	}
	if got := renewed(eve, "eves", "r2", "r2"); !strings.Contains(got, `"a3"`) {
		t.Fatalf("a renewal of someone who isn't in it was kept: %s", got)
	}
}

// What the gateway keeps to push new mail has no copy of a shared mailbox's
// secret, which it takes from the mailbox: gone with the membership.
func TestSharedMailboxInTheBackground(t *testing.T) {
	g := newGateway(t, "/nonexistent", sharingOn)
	ada, bob := g.person(t, "ada@mail.localhost"), g.person(t, "bob@mail.localhost")
	id := ada.add("team@mail.localhost", true)
	bob.does("shared.join", map[string]any{"token": ada.invite(id)}, nil)
	b := newBackground(g.cfg.Data, g.keys)
	b.shared = g.users.sharedSecret
	kept := func() (json.RawMessage, error) { return b.credentials(bob.user).Secrets(context.Background(), id) }
	if _, err := kept(); !errors.Is(err, errNoBackground) {
		t.Fatalf("with no background work: %v", err)
	}
	accounts, _ := g.users.accountsOf(bob.user)
	if _, err := b.refresh(context.Background(), bob.user, accounts, g.users.credentials(bob.user, "user1password")); err != nil {
		t.Fatal(err)
	}
	if _, err := b.secret(bob.user, id); !errors.Is(err, errNoSecret) {
		t.Fatalf("a copy was kept: %v", err)
	}
	if secret, err := kept(); err != nil || !strings.Contains(string(secret), "user1password") {
		t.Fatalf("in the background: %s %v", secret, err)
	}
	bob.does("shared.leave", map[string]any{"id": id}, nil)
	if _, err := kept(); !errors.Is(err, errNoSecret) {
		t.Fatalf("having left: %v", err)
	}
}

// What someone does in a shared mailbox, the others' pages are told, with
// the folders to sync; their own aren't, nor is anyone of other mailboxes.
func TestOthersAreToldWhatChanged(t *testing.T) {
	g := newGateway(t, "/nonexistent", sharingOn)
	ada, bob := g.person(t, "ada@mail.localhost"), g.person(t, "bob@mail.localhost")
	id := ada.add("team@mail.localhost", true)
	private := ada.add("private@mail.localhost", false)
	bob.does("shared.join", map[string]any{"token": ada.invite(id)}, nil)
	told := func(p *person) []string {
		t.Helper()
		time.Sleep(othersQuiet + 200*time.Millisecond)
		var folders []string
		for {
			select {
			case line := <-p.events:
				var event struct {
					Event  string
					Detail struct {
						AccountID string `json:"account_id"`
						Folders   []string
					}
				}
				if err := json.Unmarshal(line, &event); err != nil {
					t.Fatal(err)
				}
				if event.Event == mailChangedEvent {
					folders = append(folders, event.Detail.AccountID+":"+strings.Join(event.Detail.Folders, ","))
				}
			default:
				return folders
			}
		}
	}
	told(ada)
	told(bob)
	tell := func(user, method, params, result string) {
		g.srv.tellOthers(user, method, json.RawMessage(params), json.RawMessage(result))
	}
	change := `{"change":{"account_id":"` + id + `","source_folder":"INBOX","target_folder":"Archive"}}`
	tell(bob.user, "mail.archive", `{}`, change)
	tell(bob.user, "mail.archive", `{}`, change)
	tell(bob.user, "mail.setTags", `{"thread_id":"`+id+`#A#B#t.key"}`, `{"tags":[]}`)
	if got := told(ada); !slices.Equal(got, []string{id + ":INBOX,Archive,A#B"}) {
		t.Fatalf("the owner was told %v", got)
	}
	if got := told(bob); len(got) != 0 {
		t.Fatalf("told of their own doing: %v", got)
	}
	tell(ada.user, "mail.threadRead", `{"thread_id":"`+id+`#INBOX#t.key"}`, `{}`)
	tell(ada.user, "mail.markRead", `{}`, `{"change":{"account_id":"`+private+`","source_folder":"INBOX"}}`)
	// Moved out of a mailbox of their own into the shared one.
	tell(ada.user, "mail.move", `{"target_account_id":"`+id+`","target_folder_id":"Projects"}`, `{"change":{"account_id":"`+private+`","source_folder":"INBOX","target_folder":"Projects"}}`)
	g.srv.sharedEvent(ada.user, "mail.sentCopyCached", json.RawMessage(`{"account":"`+id+`","sent_folder":"Sent"}`))
	if got := told(bob); !slices.Equal(got, []string{id + ":Projects,Sent"}) {
		t.Fatalf("the member was told %v", got)
	}
}

// Everyone in a shared mailbox has a page open: one connection watches it,
// and goes on through another's account once whose it was has none.
func TestSharedMailboxHasOneWatch(t *testing.T) {
	f := newIdleServer(t)
	var got published
	ws := newWatchers(10, got.add)
	ws.grace = 0
	defer ws.stop()
	var mu sync.Mutex
	in := map[string]bool{"u1": true, "u2": true}
	ws.accounts = func(user string) ([]MailAccount, error) {
		mu.Lock()
		defer mu.Unlock()
		if !in[user] {
			return nil, nil
		}
		return []MailAccount{{ID: "mail-team", Email: "team@mail.localhost", IMAP: f.endpoint(), Shared: &SharedAccount{Member: user == "u2"}}}, nil
	}
	session := func(user string) *Session {
		s := watchSession(f, "secret")
		s.User, s.Credentials = user, perAccount{"mail-team": "secret"}
		return s
	}
	holder := func() string {
		ws.mu.Lock()
		defer ws.mu.Unlock()
		if w := ws.sharedBy["mail-team"]; w != nil && w.live["mail-team"] && ws.running == 1 {
			return w.user
		}
		return ""
	}
	closeFirst := ws.attach(session("u1"))
	waitFor(t, "IDLE", func() bool { idles, _, _ := f.count(); return idles == 1 })
	closeSecond := ws.attach(session("u2"))
	defer closeSecond()
	time.Sleep(100 * time.Millisecond)
	if _, _, conns := f.count(); conns != 1 || holder() != "u1" {
		t.Fatalf("%d connections, held by %q", conns, holder())
	}
	closeFirst()
	waitFor(t, "the other to take over", func() bool { idles, _, _ := f.count(); return idles == 2 && holder() == "u2" })

	// Taken off the mailbox, they give it back.
	defer ws.attach(session("u1"))()
	mu.Lock()
	in["u2"] = false
	mu.Unlock()
	ws.reload("u2")
	waitFor(t, "the first to take over again", func() bool { idles, _, _ := f.count(); return idles == 3 && holder() == "u1" })
}

// A user the administrator removes leaves the mailboxes shared with them;
// their own go, for everyone in them.
func TestRemovedUserLeavesSharedMailboxes(t *testing.T) {
	g := newGateway(t, "/nonexistent", sharingOn)
	ada, bob := g.person(t, "ada@mail.localhost"), g.person(t, "bob@mail.localhost")
	adas, bobs := ada.add("team@mail.localhost", true), bob.add("shop@mail.localhost", true)
	bob.does("shared.join", map[string]any{"token": ada.invite(adas)}, nil)
	ada.does("shared.join", map[string]any{"token": bob.invite(bobs)}, nil)
	if got := ada.accounts(); len(got) != 3 {
		t.Fatalf("before: %v", got)
	}
	if _, _, err := g.users.removeUser(bob.user); err != nil {
		t.Fatal(err)
	}
	if got := ada.accounts(); !slices.Equal(got, []string{"ada@mail.localhost", "team@mail.localhost"}) {
		t.Fatalf("after: %v", got)
	}
	var info sharedInfo
	ada.does("shared.members", map[string]any{"id": adas}, &info)
	if len(info.People) != 1 {
		t.Fatalf("still in it: %+v", info.People)
	}
	if entries, _ := os.ReadDir(filepath.Join(g.cfg.Data, "mailboxes")); len(entries) != 1 {
		t.Fatalf("mailboxes left: %v", entries)
	}
}

// A mailbox that can't be read must not look like one that is gone: the
// worker would delete its mail.
func TestUnreadableSharedMailboxStartsNoWorker(t *testing.T) {
	g := newGateway(t, "/nonexistent", sharingOn)
	ada := g.person(t, "ada@mail.localhost")
	id := ada.add("team@mail.localhost", true)
	if err := os.WriteFile(g.users.mailboxPath(id), []byte("damaged beyond opening, this file"), 0o600); err != nil {
		t.Fatal(err)
	}
	if accounts, err := g.users.accountsOf(ada.user); err == nil {
		t.Fatalf("their mailboxes: %+v", accounts)
	}
}

// Stopped halfway, sharing has not begun, or has ended: the mailbox is its
// owner's alone, and what is left of its record goes as the gateway starts.
func TestInterruptedSharingIsTidiedUp(t *testing.T) {
	g := newGateway(t, "/nonexistent", sharingOn)
	ada := g.person(t, "ada@mail.localhost")
	id, kept := ada.add("team@mail.localhost", true), ada.add("shop@mail.localhost", true)
	record, err := os.ReadFile(g.users.mailboxPath(id))
	if err != nil {
		t.Fatal(err)
	}
	ada.does("shared.stop", map[string]any{"id": id}, nil)
	if err := writeFileAtomic(g.users.mailboxPath(id), record); err != nil {
		t.Fatal(err)
	}
	for _, hosts := range []string{mailboxHostsAny, mailboxHostsConfigured} {
		cfg := g.cfg
		cfg.MailboxHosts = hosts
		if err := g.users.reconcileShared(cfg); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := os.Stat(g.users.mailboxDir(id)); !os.IsNotExist(err) {
		t.Fatalf("the record is left: %v", err)
	}
	if account, err := g.users.account(ada.user, id); err != nil || account.Shared != nil {
		t.Fatalf("the mailbox: %+v %v", account, err)
	}
	if account, err := g.users.account(ada.user, kept); err != nil || account.Shared == nil {
		t.Fatalf("the shared one: %+v %v", account, err)
	}
}

// Only a gateway with sharing on makes the folder one earlier releases
// refuse, and no setting takes it back to an older format.
func TestSharingFormat(t *testing.T) {
	data := t.TempDir()
	for _, step := range []struct {
		signIn  string
		sharing bool
		format  string
	}{{signInOIDC, false, "2\n"}, {signInLocal, true, "3\n"}, {signInOIDC, false, "3\n"}, {signInLocal, false, "3\n"}} {
		if err := openFormatFor(Config{Data: data, SignIn: step.signIn, Sharing: step.sharing}); err != nil {
			t.Fatal(err)
		}
		if raw, err := os.ReadFile(formatPath(data)); err != nil || string(raw) != step.format {
			t.Fatalf("%+v: format %q %v", step, raw, err)
		}
	}
}

// With the core: a member's worker has the mailbox, leaves what is the
// owner's alone, and once they are removed has it no longer, nor its mail.
func TestSharedMailboxInTheWorkers(t *testing.T) {
	g := newGateway(t, coreBinary(t), sharingOn)
	ada, bob := g.person(t, "ada@mail.localhost"), g.person(t, "bob@mail.localhost")
	id := ada.add("team@mail.localhost", true)
	bob.does("shared.join", map[string]any{"token": ada.invite(id)}, nil)
	type listed struct {
		ID     string
		Shared *SharedAccount
	}
	list := func(p *person) (found *listed) {
		t.Helper()
		var result struct{ Accounts []listed }
		p.does("account.list", nil, &result)
		for _, account := range result.Accounts {
			if account.ID == id {
				found = &account
			}
		}
		return found
	}
	if account := list(ada); account == nil || account.Shared == nil || account.Shared.Member {
		t.Fatalf("the owner's: %+v", account)
	}
	if account := list(bob); account == nil || account.Shared == nil || !account.Shared.Member {
		t.Fatalf("the member's: %+v", account)
	}
	bob.refused("Only the owner", "mail.folderCreate", map[string]any{"account_id": id, "name": "Projects"})
	bob.refused("Only the owner", "mail.emptyFolder", map[string]any{"account_id": id, "folder_id": "Trash"})
	bob.does("account.setColor", map[string]any{"id": id, "color": "#112233"}, nil)
	var info sharedInfo
	ada.does("shared.setPermanentDelete", map[string]any{"id": id, "enabled": true}, &info)
	if account := list(bob); account == nil || !account.Shared.PermanentDelete {
		t.Fatalf("the member's worker wasn't told of the setting: %+v", account)
	}
	ada.does("shared.removeMember", map[string]any{"id": id, "member": info.People[1].ID}, nil)
	if account := list(bob); account != nil {
		t.Fatalf("removed, they have %+v", account)
	}
	if status, _ := bob.call("mail.folderList", map[string]any{"account_id": id}); status == http.StatusOK {
		var folders struct{ Folders []json.RawMessage }
		bob.does("mail.folderList", map[string]any{"account_id": id}, &folders)
		if len(folders.Folders) > 0 {
			t.Fatalf("removed, they still list folders: %s", folders.Folders)
		}
	}
}
