package main

import (
	"maps"
	"net/http"
	"slices"
)

// apiVersion is the version of the API native clients (the Android, desktop
// and GNOME apps) speak to the gateway in: raised on a change they can't
// read as before.
const apiVersion = 1

// serverInfo is what GET /api/info tells a client before it signs in: that
// this is a Meron gateway, the API it speaks, how users sign in and where
// their mailboxes may be (so a client asks for what it needs: an email or a
// user name; a mailbox's servers, or only its address), and the commands
// it takes, for a client to offer what it can do here, whatever release it
// was built against.
type serverInfo struct {
	Server string `json:"server"`
	API    int    `json:"api"`
	// Name is the administrator's name for the gateway, for apps to label it
	// with; empty where none is set.
	Name string `json:"name,omitempty"`
	// SignIn is signInIMAP or signInLocal.
	SignIn string `json:"sign_in"`
	// MailboxHosts is mailboxHostsConfigured or mailboxHostsAny.
	MailboxHosts string `json:"mailbox_hosts"`
	// Commands are the methods /api/call takes from a signed-in user.
	Commands []string `json:"commands"`
}

func (s *Server) info(w http.ResponseWriter, _ *http.Request) {
	writeJSON(w, http.StatusOK, s.serverInfo())
}

func (s *Server) serverInfo() serverInfo {
	commands := map[string]bool{"ping": true}
	for _, set := range []map[string]bool{workerCommands, accountCommands} {
		maps.Copy(commands, set)
	}
	if s.cfg.MailboxHosts == mailboxHostsAny {
		maps.Copy(commands, anyHostCommands)
	}
	for method := range composerAnswers {
		commands[method] = true
	}
	for method := range gatewayAnswers {
		commands[method] = true
	}
	return serverInfo{
		Server:       "meron",
		API:          apiVersion,
		Name:         s.cfg.Name,
		SignIn:       s.cfg.SignIn,
		MailboxHosts: s.cfg.MailboxHosts,
		Commands:     slices.Sorted(maps.Keys(commands)),
	}
}
