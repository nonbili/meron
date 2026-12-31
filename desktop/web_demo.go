package meron

import (
	"errors"
	"os"
	"strings"
)

// A public demo of the web version is started with its password in
// MERON_WEB_DEMO_PASSWORD. The sign-in page then shows that password, and the
// demo's accounts stay as its host set them up: nobody can add, remove or
// reconnect one, as everyone shares them.
const webDemoPasswordEnv = "MERON_WEB_DEMO_PASSWORD"

// webDemoPassword is read once at start, and the variable unset, so the core
// and anything else Meron starts never see it.
var webDemoPassword string

var errAccountsLocked = errors.New("this isn't available in the demo")

func readWebDemoPassword() {
	if !serverMode {
		return
	}
	webDemoPassword = strings.TrimSpace(os.Getenv(webDemoPasswordEnv))
	_ = os.Unsetenv(webDemoPasswordEnv)
}

// accountsLocked tells whether accounts are kept as they are: in a demo.
func accountsLocked() bool { return webDemoPassword != "" }

// accountChangingCommands add, remove or reconnect mail, calendar, contacts
// and task accounts, change how one reaches its server, or reach for a
// server to set one up.
var accountChangingCommands = map[string]bool{
	"account.addPassword":     true,
	"account.addGmailOAuth":   true,
	"account.addOutlookOAuth": true,
	"account.addRSS":          true,
	"account.addLocal":        true,
	"account.localRestore":    true,
	"account.remove":          true,
	"account.autodiscover":    true,
	"account.probeCert":       true,
	"account.setCertPin":      true,
	"account.setProxy":        true,
	"account.setAliasSmtp":    true,
	"oauth.gmailBegin":        true,
	"oauth.gmailComplete":     true,
	"oauth.outlookBegin":      true,
	"oauth.outlookComplete":   true,
	"oauth.completeRedirect":  true,
	"caldav.discoverServer":   true,
	"caldav.add":              true,
	"caldav.subscribe":        true,
	"caldav.addGoogle":        true,
	"caldav.connectGoogle":    true,
	"caldav.setPassword":      true,
	"caldav.updateConnection": true,
	"caldav.remove":           true,
	"carddav.discoverServer":  true,
	"carddav.add":             true,
	"carddav.addGoogle":       true,
	"carddav.connectGoogle":   true,
	"carddav.setPassword":     true,
	"carddav.remove":          true,
	"googleTasks.connect":     true,
	"googleTasks.remove":      true,
	"backup.import":           true,
}

// demoSyncCommands are the device sync commands a demo answers: they only
// tell that sync is off. Joining or setting up sync would bring in accounts.
var demoSyncCommands = map[string]bool{
	"sync.status":             true,
	"sync.devices":            true,
	"sync.get_choices":        true,
	"sync.accounts_directory": true,
}

func refusedInDemo(command string, payload map[string]any) bool {
	if !accountsLocked() {
		return false
	}
	if strings.HasPrefix(command, "sync.") {
		return !demoSyncCommands[command]
	}
	// A backup with secrets holds the accounts' passwords.
	if secrets, _ := payload["include_secrets"].(bool); command == "backup.export" && secrets {
		return true
	}
	// Sending an alias through another account is a route the demo keeps as set up.
	if command == "account.setAliases" && routesAlias(payload) {
		return true
	}
	return accountChangingCommands[command]
}

func routesAlias(payload map[string]any) bool {
	aliases, _ := payload["aliases"].([]any)
	for _, alias := range aliases {
		fields, _ := alias.(map[string]any)
		if via, _ := fields["send_via"].(string); via != "" {
			return true
		}
	}
	return false
}
