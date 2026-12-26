package main

import (
	"encoding/json"
	"net/http"
	"slices"
	"testing"
)

// A client learns, before signing in, how users sign in, where mailboxes may
// be, and what it may call; each command listed is one /api/call takes.
func TestInfoTellsHowToSignInAndWhatToCall(t *testing.T) {
	for _, c := range []struct {
		signIn, hosts, name string
		probe               bool
	}{
		{signInIMAP, mailboxHostsConfigured, "", false},
		{signInLocal, mailboxHostsAny, "Studio mail", true},
	} {
		g := newGateway(t, "/nonexistent", func(cfg *Config) { cfg.SignIn, cfg.MailboxHosts, cfg.Name = c.signIn, c.hosts, c.name })
		response, err := http.Get(g.server.URL + "/api/info")
		if err != nil {
			t.Fatal(err)
		}
		var info serverInfo
		err = json.NewDecoder(response.Body).Decode(&info)
		_ = response.Body.Close()
		if err != nil || response.StatusCode != http.StatusOK {
			t.Fatalf("%d %v", response.StatusCode, err)
		}
		if info.Server != "meron" || info.API != apiVersion || info.SignIn != c.signIn || info.MailboxHosts != c.hosts || info.Name != c.name {
			t.Errorf("info: %+v", info)
		}
		if !slices.IsSorted(info.Commands) {
			t.Error("commands not sorted")
		}
		for _, method := range []string{"ping", "system.check", "account.list", "mail.send", "account.addPassword", "account.remove", "account.addRSS", "rss.addFeed", "rss.importOpml", "composer.stageAttachment"} {
			if !slices.Contains(info.Commands, method) {
				t.Errorf("%s: %s not listed", c.hosts, method)
			}
		}
		for _, method := range []string{"account.setProxy", "account.setCertPin", "rss.thread"} {
			if slices.Contains(info.Commands, method) {
				t.Errorf("%s: refused %s listed", c.hosts, method)
			}
		}
		if slices.Contains(info.Commands, "account.probeCert") != c.probe {
			t.Errorf("%s: account.probeCert listed: %v", c.hosts, !c.probe)
		}
		// None is refused as not available here. (Without a core, the ones
		// a worker runs fail otherwise.)
		client := g.client()
		name := "user1@mail.localhost"
		if c.signIn == signInLocal {
			if _, err := g.users.createLocal("ada", "user1password"); err != nil {
				t.Fatal(err)
			}
			name = "ada"
		}
		g.signIn(client, name, "user1password")
		for _, method := range info.Commands {
			if status, out := g.callWith(client, method, map[string]any{}); status == http.StatusForbidden || status == http.StatusUnauthorized {
				t.Errorf("%s listed but refused: %d %s", method, status, out["error"])
			}
		}
	}
}
