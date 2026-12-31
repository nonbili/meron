package meron

import (
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"testing"
)

// meronServerCommands are the commands meron-server can run, as its
// serverInfo lists them, read from its source.
func meronServerCommands(t *testing.T) map[string]bool {
	t.Helper()
	sets := map[string]bool{
		"workerCommands": true, "accountCommands": true, "anyHostCommands": true, "oauthCommands": true,
		"composerAnswers": true, "gatewayAnswers": true, "pushCommands": true, "userCommands": true,
		"mcpCommands": true, "chatCommands": true, "feedCommands": true,
	}
	files, err := filepath.Glob(filepath.Join("..", "server", "*.go"))
	if err != nil || len(files) == 0 {
		t.Fatalf("no server source: %v", err)
	}
	commands := map[string]bool{"ping": true, "push.unregister": true}
	found := map[string]bool{}
	fset := token.NewFileSet()
	for _, file := range files {
		if strings.HasSuffix(file, "_test.go") {
			continue
		}
		f, err := parser.ParseFile(fset, file, nil, 0)
		if err != nil {
			t.Fatal(err)
		}
		ast.Inspect(f, func(n ast.Node) bool {
			spec, ok := n.(*ast.ValueSpec)
			if !ok {
				return true
			}
			for i, name := range spec.Names {
				if !sets[name.Name] || i >= len(spec.Values) {
					continue
				}
				lit, ok := spec.Values[i].(*ast.CompositeLit)
				if !ok {
					continue
				}
				found[name.Name] = true
				for _, elt := range lit.Elts {
					kv, ok := elt.(*ast.KeyValueExpr)
					if !ok {
						continue
					}
					if key, ok := kv.Key.(*ast.BasicLit); ok && key.Kind == token.STRING {
						method, _ := strconv.Unquote(key.Value)
						commands[method] = true
					}
				}
			}
			return true
		})
	}
	if len(found) != len(sets) {
		t.Fatalf("found only %v of the server's command sets", found)
	}
	return commands
}

var invokedCommand = regexp.MustCompile(`\binvoke(?:RetryingTimeout)?(?:<[^(]*?>)?\(\s*['"]([a-zA-Z]+\.[a-zA-Z.]+)['"]`)

// frontendCommands are the commands the page invokes by name.
func frontendCommands(t *testing.T) map[string]bool {
	t.Helper()
	commands := map[string]bool{}
	err := filepath.WalkDir(filepath.Join("frontend", "src"), func(path string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() || strings.Contains(path, ".test.") ||
			(!strings.HasSuffix(path, ".ts") && !strings.HasSuffix(path, ".tsx")) {
			return nil
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		for _, m := range invokedCommand.FindAllStringSubmatch(string(data), -1) {
			commands[m[1]] = true
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(commands) < 100 {
		t.Fatalf("found only %d commands", len(commands))
	}
	return commands
}

// refusedOnServer are the page's commands a server doesn't run, which the
// page doesn't offer on one, as on the web page a server serves.
var refusedOnServerPrefixes = []string{
	// Calendars, address books and Google Tasks are this computer's.
	"caldav.", "carddav.", "googleTasks.",
	// So are the accounts its desktop keeps; a server adds its own.
	"onlineAccounts.",
	// OpenPGP, device sync, backups: not on a server.
	"pgp.", "sync.", "backup.",
	// The message source window reads this computer's store.
	"source.",
}

var refusedOnServer = map[string]bool{
	// A server's MCP access is always on, at the server's own address.
	"mcp.enable": true, "mcp.setPort": true,
	// Accounts on a server are mail accounts, set up by the server's rules,
	// and feeds.
	"account.addLocal": true, "account.localBackup": true,
	"account.localRestore": true, "account.localStats": true, "account.reorder": true,
	"account.setAliasSmtp": true, "account.setCertPin": true, "account.setProxy": true,
	// Pictures are the server's (Gmail's) or none, for now.
	"account.setAvatar": true, "account.writeAvatarFile": true,
	"account.setChatWallpaper": true, "account.writeChatWallpaperFile": true,
	// Files written on this computer by the core, of its own store.
	"calendar.exportIcs": true, "calendar.importIcs": true, "calendar.previewImport": true,
	"contacts.exportVcf": true, "contacts.importVcf": true,
	"mail.exportEml": true, "mail.exportEmlCancel": true, "mail.saveEml": true,
	// Folder notifications are this computer's.
	"mail.folderSetNotify": true,
	// A browser's push subscription: this app notifies by itself.
	"notification.webSubscribe": true, "notification.webUnsubscribe": true,
}

// offOnOlderServers are answered as off by servers from before they took
// them, or that don't offer them, and forwarded to the others.
var offOnOlderServers = map[string]bool{
	"scheduled.list": true, "mcp.pending": true, "chat.accounts": true, "chat.list": true,
}

func isRefusedOnServer(command string) bool {
	// Of the refused families, what the page asks to show as off.
	if offOnServer[command] != nil {
		return false
	}
	if refusedOnServer[command] {
		return true
	}
	for _, prefix := range refusedOnServerPrefixes {
		if strings.HasPrefix(command, prefix) {
			return true
		}
	}
	return false
}

// Every command the page invokes is answered here, forwarded to the
// server, has its files moved, is answered as off, or is one a server
// refuses: a new one must be placed.
func TestEveryPageCommandHasAPlaceOnAServer(t *testing.T) {
	server := meronServerCommands(t)
	var unplaced, twice []string
	for command := range frontendCommands(t) {
		places := 0
		for _, here := range []bool{
			isLocalOnServer(command), stagingCommands[command], keyedLocalCommands[command],
			command == "system.check", offOnServer[command] != nil, isRefusedOnServer(command),
			serverSignInCommands[command] != "",
		} {
			if here {
				places++
			}
		}
		// What runs here or is refused mustn't be the server's too, but
		// the server's own copies of the composer's file commands are.
		if server[command] && (isRefusedOnServer(command) || (offOnServer[command] != nil && !offOnOlderServers[command])) {
			twice = append(twice, command)
		}
		if places == 0 && !server[command] {
			unplaced = append(unplaced, command)
		}
		if places > 1 {
			twice = append(twice, command)
		}
	}
	sort.Strings(unplaced)
	sort.Strings(twice)
	if len(unplaced) > 0 {
		t.Errorf("place these commands for server profiles (server_session.go):\n%s", strings.Join(unplaced, "\n"))
	}
	if len(twice) > 0 {
		t.Errorf("these commands have two places on a server:\n%s", strings.Join(twice, "\n"))
	}
}
