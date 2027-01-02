package meron

import (
	"bytes"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"testing"
)

// The frontend command contracts in testdata/commands: each case is a
// command the React frontend sends (params) and what it receives (result).
// The core answers them itself (meron-core/src/commands, whose contract tests
// check each result and record them with UPDATE_COMMAND_FIXTURES=1); the
// bridge must pass both ways unchanged.

type commandContractCase struct {
	Name   string         `json:"name"`
	Params map[string]any `json:"params"`
	Result any            `json:"result"`
	// The core's error instead of a result.
	Error string `json:"error,omitempty"`
}

type commandContract struct {
	Command string                `json:"command"`
	Cases   []commandContractCase `json:"cases"`
}

func readCommandContract(t *testing.T, command string) commandContract {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("testdata", "commands", command+".json"))
	if err != nil {
		t.Fatal(err)
	}
	var contract commandContract
	if err := json.Unmarshal(data, &contract); err != nil {
		t.Fatal(err)
	}
	if contract.Command != command || len(contract.Cases) == 0 {
		t.Fatalf("fixture for %q = %#v", command, contract)
	}
	return contract
}

// asJSON is a value as the frontend would decode it.
func asJSON(t *testing.T, value any) any {
	t.Helper()
	data, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	var out any
	if err := json.Unmarshal(data, &out); err != nil {
		t.Fatal(err)
	}
	return out
}

// hostedCoreCommands are core commands the bridge does some host work for
// (the composer's files, kept by key: put in place for a send or a draft,
// claimed by a draft, let go once it is sent or discarded). Cases
// that name such files are left to their own tests; the rest pass through.
var hostedCoreCommands = []string{"mail.send", "mail.saveDraft", "mail.discardDraft", "scheduled.create", "chat.send"}

// TestCoreCommandsFollowManifest checks the bridge passes each command of the
// core's manifest (manifestCommands) through, and no command the core does not
// answer.
func TestCoreCommandsFollowManifest(t *testing.T) {
	bridged := slices.Clone(hostedCoreCommands)
	for command := range coreCommands {
		bridged = append(bridged, command)
	}
	slices.Sort(bridged)
	want := slices.Sorted(slices.Values(manifestCommands))
	for _, command := range want {
		if _, found := slices.BinarySearch(bridged, command); !found {
			t.Errorf("%s: in the core's manifest, not passed through", command)
		}
	}
	for _, command := range bridged {
		if _, found := slices.BinarySearch(want, command); !found {
			t.Errorf("%s: passed through, not in the core's manifest", command)
		}
	}
}

func TestCommandContracts(t *testing.T) {
	commands := slices.Clone(hostedCoreCommands)
	for command := range coreCommands {
		commands = append(commands, command)
	}
	for _, command := range commands {
		contract := readCommandContract(t, command)
		for _, tc := range contract.Cases {
			t.Run(command+"/"+tc.Name, func(t *testing.T) {
				if slices.Contains(hostedCoreCommands, command) && namesHostFiles(tc.Params) {
					t.Skip("the bridge resolves its files first")
				}
				plan := sidecarResponsePlan{Result: asJSON(t, tc.Result)}
				if tc.Error != "" {
					plan = sidecarResponsePlan{Error: map[string]any{"message": tc.Error}}
				}
				app, writer := newMailHandlerTestApp(t, plan)
				params := tc.Params
				if params == nil {
					params = map[string]any{}
				}
				got, err := app.InvokeContext(context.Background(), command, params)
				if tc.Error != "" {
					// The core's error, as the bridge reports any.
					if want := "sidecar " + command + " error: " + tc.Error; err == nil || err.Error() != want {
						t.Fatalf("error = %v, want %q", err, want)
					}
				} else if err != nil {
					t.Fatal(err)
				}
				if len(writer.calls) != 1 {
					t.Fatalf("core calls = %#v, want one", writer.calls)
				}
				assertCall(t, writer.calls[0], command, params)
				if want := asJSON(t, tc.Result); !reflect.DeepEqual(asJSON(t, got), want) {
					gotJSON, _ := json.MarshalIndent(got, "", "  ")
					t.Fatalf("result =\n%s", gotJSON)
				}
			})
		}
	}
}

// namesHostFiles says whether params name attachments by the bridge's keys.
func namesHostFiles(params map[string]any) bool {
	attachments, _ := params["attachments"].([]any)
	for _, attachment := range attachments {
		if item, _ := attachment.(map[string]any); item["key"] != nil {
			return true
		}
	}
	return false
}

// Before the core is up (or after it failed), the frontend still gets an
// answer of the right shape.
func TestCoreCommandsWithoutCore(t *testing.T) {
	want := map[string]any{
		"account.list":     map[string]any{"accounts": []any{}},
		"mail.folderList":  map[string]any{"folders": []any{}},
		"mail.threadList":  map[string]any{"threads": []any{}},
		"mail.search":      map[string]any{"threads": []any{}},
		"mail.threadRead":  map[string]any{"messages": []any{}},
		"mail.markRead":    map[string]any{"ok": true},
		"mail.markStarred": map[string]any{"ok": true},
		"mail.sync":        map[string]any{"ok": true, "synced_at": "now", "engine": "meron_mail", "online": false},
		// Naming no thread, they move nothing; one that does waits for the core.
		"mail.delete":          map[string]any{"ok": true},
		"mail.move":            map[string]any{"ok": true},
		"mail.copy":            map[string]any{"ok": true},
		"mail.archive":         map[string]any{"ok": true},
		"chat.accounts":        map[string]any{"services": []any{}, "accounts": []any{}},
		"mail.tagList":         map[string]any{"tags": []any{}},
		"mail.rules":           map[string]any{"rules": []any{}},
		"mail.ruleStatus":      map[string]any{"log": []any{}, "running": map[string]any{}},
		"avatar.resolve":       map[string]any{"src": "", "kind": ""},
		"app.prefsGet":         map[string]any{"prefs": map[string]any{}},
		"app.prefsSet":         map[string]any{"ok": true},
		"mail.suggestContacts": map[string]any{"contacts": []any{}},
		// Nothing is emptied, marked read or starred without the core.
		"mail.emptyFolder":  map[string]any{"ok": true},
		"mail.markAllRead":  map[string]any{"ok": true},
		"mail.starredItems": map[string]any{"items": []any{}},
	}
	// Tags change only in the core.
	refused := map[string]map[string]any{
		"mail.setTags":    {"thread_id": "grace@example.org#INBOX#12", "add": []any{"paid"}},
		"mail.replaceTag": {"tag": "invoice", "to": "bill"},
		// Rules change and run only in the core.
		"mail.parseRule":   {"source": "{}"},
		"mail.ruleSource":  {"rule": map[string]any{}},
		"mail.setRules":    {"rules": []any{}},
		"mail.ruleMatches": {"id": "r-invoices"},
		"mail.runRule":     {"id": "r-invoices"},
		"mail.stopRule":    {"id": "r-invoices"},
	}
	// The outbox is the core's alone.
	unavailable := []string{"scheduled.list", "scheduled.read", "scheduled.reschedule", "scheduled.sendNow", "scheduled.cancel", "scheduled.dismiss",
		// So are an account's settings, and the accounts' order.
		"account.setImages", "account.setConversationHtml", "account.setUnified", "account.setMuted", "account.setColor", "account.setName", "account.setSenderName", "account.setSignature", "account.setSaveSentCopy", "account.setInviteCalendar", "account.setComposeDefaults", "account.setChatWallpaper", "account.setRSSSyncInterval", "account.setRSSRetention", "account.setAliases", "account.reorder", "account.setPaused",
		// So are how accounts connect.
		"account.setProxy", "account.setCertPin", "account.probeCert", "account.setAliasSmtp", "account.autodiscover",
		// So are muted conversations.
		"mail.setMuted",
		// So are searches' conversions and new messages' ids.
		"search.parse", "search.build", "mail.allocateIdentity",
		// So are a feed account's feeds.
		"rss.addFeed", "rss.removeFeed", "rss.moveFeed", "rss.renameFeed", "rss.setFeedFolder", "rss.feedSettings",
		// So are contacts' threads and notes.
		"mail.contactThreads", "mail.people", "mail.markPeopleRead", "mail.movePerson", "mail.personMessages", "contacts.noteGet", "contacts.noteSet",
		// So are the calendar and invitations.
		"calendar.events", "calendar.get", "calendar.guestSender", "calendar.create", "calendar.update", "calendar.delete", "calendar.restore", "invite.addToCalendar", "invite.removeFromCalendar", "invite.respond",
		// Nor is a reaction mailed without it.
		"mail.react",
		// So are the folders.
		"mail.folderCreate", "mail.folderDelete", "mail.folderRename", "mail.folderSetNotify",
		// So is chat.
		"chat.signIn", "chat.signOut", "chat.list", "chat.messages", "chat.fetch", "chat.search", "chat.download", "chat.edit", "chat.delete", "chat.react", "chat.markRead", "chat.resend", "chat.discard", "chat.join", "chat.writeTo", "chat.answerInvitation", "chat.members", "chat.saveDraft", "chat.forward", "chat.typing", "chat.set", "chat.setAccount", "chat.leave", "chat.verify",
		// So are the boards.
		"tasks.lists", "tasks.items", "tasks.forThread", "tasks.listCreate", "tasks.listRename", "tasks.listDelete", "tasks.listReorder", "tasks.create", "tasks.update", "tasks.setDone", "tasks.delete", "tasks.reorder", "tasks.clearCompleted", "tasks.restore"}
	if len(want)+len(unavailable)+len(refused) != len(coreCommands) {
		t.Fatalf("core commands = %d, want an answer for each of %d", len(coreCommands), len(want))
	}
	for _, app := range []*App{{}, {sidecar: &Sidecar{}}} {
		for command, result := range want {
			// Marks name no thread here: one that does waits for the core.
			got, err := app.InvokeContext(context.Background(), command, map[string]any{"account_id": "ada@example.com"})
			if err != nil {
				t.Fatal(err)
			}
			if !reflect.DeepEqual(asJSON(t, got), result) {
				t.Fatalf("%s = %#v, want %#v", command, got, result)
			}
		}
		for command, payload := range map[string]map[string]any{
			"mail.delete":  {"thread_id": "grace@example.org#INBOX#12"},
			"mail.archive": {"thread_id": "grace@example.org#INBOX#12"},
			"mail.move":    {"thread_id": "grace@example.org#INBOX#12", "target_folder_id": "Archive"},
			"mail.copy":    {"thread_id": "grace@example.org#INBOX#12", "target_folder_id": "Archive", "target_account_id": "grace@example.org"},
		} {
			if _, err := app.InvokeContext(context.Background(), command, payload); err == nil || err.Error() != app.engineUnavailable().Error() {
				t.Fatalf("%s error = %v, want engine unavailable", command, err)
			}
		}
		for command, payload := range refused {
			if _, err := app.InvokeContext(context.Background(), command, payload); err == nil || err.Error() != app.engineUnavailable().Error() {
				t.Fatalf("%s error = %v, want engine unavailable", command, err)
			}
		}
		if _, err := app.InvokeContext(context.Background(), "mail.setTags", map[string]any{"thread_id": "nonsense"}); err == nil || err.Error() != "not a mail thread: nonsense" {
			t.Fatalf("mail.setTags error = %v, want not a mail thread", err)
		}
		for _, command := range unavailable {
			if _, err := app.InvokeContext(context.Background(), command, map[string]any{"id": "s-greenhouse"}); err == nil || err.Error() != app.engineUnavailable().Error() {
				t.Fatalf("%s error = %v, want engine unavailable", command, err)
			}
		}
	}
}

// The commands the bridge still translates into core methods. Their cases
// also record the core call (core_method, core_params; none when the bridge
// answers alone) and the core's answer (core_result, checked by the core's
// sidecar contract tests). UPDATE_COMMAND_FIXTURES=1 records them: run it
// here, then in meron-core (cargo test sidecar::dispatch::contract_tests),
// then here again.
var bridgedCommands = []string{}

type bridgedContractCase struct {
	Name       string         `json:"name"`
	Params     map[string]any `json:"params"`
	CoreMethod string         `json:"core_method,omitempty"`
	CoreParams map[string]any `json:"core_params,omitempty"`
	CoreResult any            `json:"core_result,omitempty"`
	CoreError  string         `json:"core_error,omitempty"`
	// The core's tests record it; the bridge does not see it.
	CoreState any    `json:"core_state,omitempty"`
	Result    any    `json:"result"`
	Error     string `json:"error,omitempty"`
}

func TestBridgedCommandContracts(t *testing.T) {
	update := os.Getenv("UPDATE_COMMAND_FIXTURES") == "1"
	for _, command := range bridgedCommands {
		path := filepath.Join("testdata", "commands", command+".json")
		data, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		var contract struct {
			Command string                `json:"command"`
			Cases   []bridgedContractCase `json:"cases"`
		}
		if err := json.Unmarshal(data, &contract); err != nil {
			t.Fatal(err)
		}
		if contract.Command != command || len(contract.Cases) == 0 {
			t.Fatalf("fixture for %q = %#v", command, contract)
		}
		for i, tc := range contract.Cases {
			t.Run(command+"/"+tc.Name, func(t *testing.T) {
				plan := sidecarResponsePlan{Result: asJSON(t, tc.CoreResult)}
				switch {
				case tc.CoreError != "":
					plan = sidecarResponsePlan{Error: map[string]any{"message": tc.CoreError}}
				case tc.CoreResult == nil:
					// Not recorded yet: the core's tests record it from the call.
					plan.Result = map[string]any{"ok": true}
				}
				app, writer := newMailHandlerTestApp(t, plan)
				got, err := app.InvokeContext(context.Background(), command, tc.Params)
				gotError := ""
				if err != nil {
					gotError = err.Error()
				}
				if len(writer.calls) > 1 {
					t.Fatalf("core calls = %#v, want at most one", writer.calls)
				}
				if update {
					contract.Cases[i].CoreMethod, contract.Cases[i].CoreParams = "", nil
					if len(writer.calls) == 1 {
						contract.Cases[i].CoreMethod = writer.calls[0].Method
						contract.Cases[i].CoreParams = writer.calls[0].Params
					} else {
						contract.Cases[i].CoreResult, contract.Cases[i].CoreError, contract.Cases[i].CoreState = nil, "", nil
					}
					contract.Cases[i].Result = asJSON(t, got)
					contract.Cases[i].Error = gotError
					return
				}
				if gotError != tc.Error {
					t.Fatalf("error = %q, want %q", gotError, tc.Error)
				}
				if tc.CoreMethod == "" {
					if len(writer.calls) != 0 {
						t.Fatalf("core calls = %#v, want none", writer.calls)
					}
				} else {
					if len(writer.calls) != 1 {
						t.Fatalf("core calls = %#v, want one", writer.calls)
					}
					want, _ := asJSON(t, tc.CoreParams).(map[string]any)
					if want == nil {
						want = map[string]any{}
					}
					assertCall(t, writer.calls[0], tc.CoreMethod, want)
				}
				if want := asJSON(t, tc.Result); !reflect.DeepEqual(asJSON(t, got), want) {
					gotJSON, _ := json.MarshalIndent(got, "", "  ")
					t.Fatalf("result =\n%s", gotJSON)
				}
			})
		}
		if update {
			var buf bytes.Buffer
			enc := json.NewEncoder(&buf)
			enc.SetEscapeHTML(false)
			enc.SetIndent("", "  ")
			if err := enc.Encode(asJSON(t, contract)); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(path, buf.Bytes(), 0o644); err != nil {
				t.Fatal(err)
			}
		}
	}
}

// A mark that names a thread is not dropped while the core is down: the
// frontend hears that it did not happen.
func TestMarkReadWithoutCoreFails(t *testing.T) {
	app := &App{}
	_, err := app.InvokeContext(context.Background(), "mail.markRead", map[string]any{"thread_id": "grace@example.org#INBOX#12"})
	if err == nil || err.Error() != app.engineUnavailable().Error() {
		t.Fatalf("error = %v, want engine unavailable", err)
	}
}

// A feed account's sync says so even while the core is down.
func TestFeedSyncWithoutCore(t *testing.T) {
	got, err := (&App{}).InvokeContext(context.Background(), "mail.sync", map[string]any{"account_id": "rss-news"})
	if err != nil {
		t.Fatal(err)
	}
	want := map[string]any{"ok": true, "synced_at": "now", "engine": "rss", "online": false}
	if !reflect.DeepEqual(asJSON(t, got), want) {
		t.Fatalf("mail.sync = %#v", got)
	}
}

// Without the core a message without a recipient is still refused as such;
// any other waits for the core.
func TestMailSendWithoutCore(t *testing.T) {
	app := &App{}
	_, err := app.InvokeContext(context.Background(), "mail.send", map[string]any{"account_id": "grace@example.org"})
	if err == nil || err.Error() != "invalid message" {
		t.Fatalf("error = %v, want invalid message", err)
	}
	_, err = app.InvokeContext(context.Background(), "mail.send", map[string]any{"account_id": "grace@example.org", "to": "ada@example.com"})
	if err == nil || err.Error() != app.engineUnavailable().Error() {
		t.Fatalf("error = %v, want engine unavailable", err)
	}
}

// Without the core, discarding a draft that names none is done; any other
// draft change waits for the core.
func TestDraftsWithoutCore(t *testing.T) {
	app := &App{}
	got, err := app.InvokeContext(context.Background(), "mail.discardDraft", map[string]any{"account_id": "grace@example.org"})
	if err != nil || !reflect.DeepEqual(asJSON(t, got), map[string]any{"ok": true, "deleted": float64(0)}) {
		t.Fatalf("discard = %#v, %v", got, err)
	}
	for command, payload := range map[string]map[string]any{
		"mail.discardDraft": {"account_id": "grace@example.org", "draft_id": "draft-7"},
		"mail.saveDraft":    {"account_id": "grace@example.org", "draft_id": "draft-7"},
	} {
		if _, err := app.InvokeContext(context.Background(), command, payload); err == nil || err.Error() != app.engineUnavailable().Error() {
			t.Fatalf("%s error = %v, want engine unavailable", command, err)
		}
	}
}
