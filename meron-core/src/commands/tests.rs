//! The frontend command contracts in `desktop/testdata/commands/` (kept under
//! the Go module, so Go's test cache sees them change), answered here. The
//! desktop bridge tests check it passes them through unchanged
//! (`desktop/command_contract_test.go`). The data is fictional.
//! `UPDATE_COMMAND_FIXTURES=1` records the results instead of checking them.

use serde_json::{Value, json};
use std::sync::Mutex;

use super::{CommandHost, dispatch};

// The fixtures' store, shared with the sidecar's contract tests.
include!("seed.rs");

/// The refreshes a command asked for, and whether the core is a server's,
/// which several frontends share.
#[derive(Default)]
struct Refreshes(Mutex<Vec<String>>, bool);

impl CommandHost for Refreshes {
    fn refresh_folders(&self, account: &str) {
        self.0.lock().unwrap().push(format!("folders {account}"));
    }
    fn refresh_messages(&self, account: &str, folder: &str, limit: u32) {
        self.0
            .lock()
            .unwrap()
            .push(format!("messages {account} {folder} {limit}"));
    }
    fn refresh_feeds(&self, account: &str) {
        self.0.lock().unwrap().push(format!("feeds {account}"));
    }
    fn fill_thread_gaps(&self, account: &str, thread_key: &str) {
        self.0
            .lock()
            .unwrap()
            .push(format!("gaps {account} {thread_key}"));
    }
    fn thread_bodies_fetched(&self, _account: &str) -> crate::thread_read::BodiesFetchedHook {
        Box::new(|| {})
    }
    fn sent(&self, account: String, _raw: Vec<u8>) {
        self.0.lock().unwrap().push(format!("sent {account}"));
    }
    fn reads_local_files(&self) -> bool {
        true
    }
    fn outbox_changed(&self) {
        self.0.lock().unwrap().push("outbox changed".into());
    }
    fn tasks_changed(&self, command: &str) {
        self.0
            .lock()
            .unwrap()
            .push(format!("tasks changed {command}"));
    }
    fn sync_calendars(&self, calendars: Option<Vec<String>>) {
        self.0
            .lock()
            .unwrap()
            .push(format!("sync calendars {calendars:?}"));
    }
    fn sync_google_tasks(&self) {
        self.0.lock().unwrap().push("sync google tasks".into());
    }
    fn calendar_changed(&self, command: &str) {
        self.0
            .lock()
            .unwrap()
            .push(format!("calendar changed {command}"));
    }
    fn serves_many_frontends(&self) -> bool {
        self.1
    }
    fn folder_notify_changed(&self, account: &str, folder: &str, enabled: bool) {
        self.0
            .lock()
            .unwrap()
            .push(format!("notify {account} {folder} {enabled}"));
    }
    fn account_resumed(&self, account: &str) {
        self.0.lock().unwrap().push(format!("resumed {account}"));
    }
    fn folders_gone(&self, account: &str, folders: &[String]) {
        self.0
            .lock()
            .unwrap()
            .push(format!("gone {account} {folders:?}"));
    }
}

fn fixture_path(command: &str) -> String {
    format!(
        "{}/../desktop/testdata/commands/{command}.json",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn updating() -> bool {
    std::env::var("UPDATE_COMMAND_FIXTURES").as_deref() == Ok("1")
}

fn fixture(command: &str) -> Vec<Value> {
    let path = fixture_path(command);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"));
    let fixture: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(fixture["command"], command);
    fixture["cases"].as_array().unwrap().clone()
}

fn write_fixture(command: &str, cases: Vec<Value>) {
    let fixture = json!({ "command": command, "cases": cases });
    let text = serde_json::to_string_pretty(&fixture).unwrap() + "\n";
    std::fs::write(fixture_path(command), text).unwrap();
}

#[tokio::test]
async fn commands_answer_as_the_contracts_record() {
    for command in super::COMMANDS.iter().map(|command| command.name) {
        let mutation = MUTATIONS.contains(&command);
        let mut cases = fixture(command);
        for case in &mut cases {
            let engine = seeded_engine().await;
            let placing = PLACEMENTS.contains(&command);
            let tagging = TAGS.contains(&command);
            let ruling = RULES.contains(&command);
            if mutation
                || ONLINE.contains(&command)
                || OUTBOX.contains(&command)
                || placing
                || tagging
                || ruling
            {
                prepare_mutations(&engine);
            }
            if command == "mail.react" {
                seed_recipients(&engine);
            }
            if placing || tagging {
                seed_local_mail(&engine);
            }
            if tagging {
                seed_tags(&engine);
            }
            if ruling {
                seed_rules(&engine);
            }
            if OUTBOX.contains(&command) {
                seed_outbox(&engine);
            }
            if TASKS.contains(&command) {
                seed_tasks(&engine);
            }
            if PREFS.contains(&command) {
                seed_prefs(&engine);
            }
            if NOTES.contains(&command) {
                seed_contact_notes(&engine);
            }
            if PEOPLE.contains(&command) {
                seed_people(&engine);
            }
            if FEEDS.contains(&command) {
                seed_feeds(&engine);
            }
            if ACCOUNTS.contains(&command) {
                seed_account_settings(&engine);
            }
            if PAUSES.contains(&command) {
                seed_paused(&engine);
            }
            if CONNECTIONS.contains(&command) {
                seed_connections(&engine);
                if command == "account.setProxy" {
                    seed_socks_proxy(&engine);
                }
            }
            if FOLDERS.contains(&command) {
                prepare_mutations(&engine);
                seed_local_mail(&engine);
                seed_folders(&engine);
            }
            if EVENTS.contains(&command) {
                prepare_mutations(&engine);
                seed_events(&engine);
                seed_agenda_tasks(&engine);
            }
            let host = Refreshes::default();
            // An error is recorded as the host sends it on.
            let mut params = case["params"].clone();
            if CONNECTIONS.contains(&command) {
                swap_fake_ports(&mut params, true);
            }
            let (got, error) = match dispatch(&engine, &host, command, &params).await {
                Ok(mut got) => {
                    stable(&mut got);
                    (got, Value::Null)
                }
                Err(err) => (Value::Null, Value::String(fixture_error(&err))),
            };
            let state = if mutation {
                flag_state(&engine)
            } else if OUTBOX.contains(&command) {
                outbox_state(&engine)
            } else if placing {
                placement_state(&engine)
            } else if tagging {
                tag_state(&engine)
            } else if MUTES.contains(&command) {
                mute_state(&engine)
            } else if ruling {
                rule_state(&engine)
            } else if TASKS.contains(&command) {
                task_state(&engine)
            } else if PREFS.contains(&command) {
                pref_state(&engine)
            } else if NOTES.contains(&command) {
                contact_note_state(&engine)
            } else if EVENTS.contains(&command) {
                event_state(&engine)
            } else if FEEDS.contains(&command) {
                feed_state(&engine)
            } else if ACCOUNTS.contains(&command) || PAUSES.contains(&command) {
                account_state(&engine)
            } else if CONNECTIONS.contains(&command) {
                connection_state(&engine)
            } else if FOLDERS.contains(&command) {
                folder_state(&engine)
            } else {
                Value::Null
            };
            let refreshes = if REFRESHES.contains(&command) {
                serde_json::json!(*host.0.lock().unwrap())
            } else {
                Value::Null
            };
            if updating() {
                let case = case.as_object_mut().unwrap();
                for (key, value) in [
                    ("result", got),
                    ("error", error),
                    ("state", state),
                    ("refreshes", refreshes),
                ] {
                    if value.is_null() && key != "result" {
                        case.remove(key);
                    } else {
                        case.insert(key.into(), value);
                    }
                }
                continue;
            }
            let name = &case["name"];
            assert_eq!(got, case["result"], "{command} / {name}:\n{got:#}");
            assert_eq!(error, case["error"], "{command} / {name}");
            assert_eq!(state, case["state"], "{command} / {name}:\n{state:#}");
            assert_eq!(refreshes, case["refreshes"], "{command} / {name}");
        }
        if updating() {
            write_fixture(command, cases);
        }
    }
}

/// The commands whose effect on the store is recorded too (`state`).
const MUTATIONS: &[&str] = &[
    "mail.markRead",
    "mail.markStarred",
    "mail.markPeopleRead",
    "mail.movePerson",
];

/// The commands that go online, whose servers the seed takes offline.
const ONLINE: &[&str] = &[
    "mail.sync",
    "mail.send",
    "mail.react",
    "mail.saveDraft",
    "mail.discardDraft",
];

/// The outbox commands, run against a seeded outbox whose state after each
/// is recorded too (`state`).
const OUTBOX: &[&str] = &[
    "scheduled.create",
    "scheduled.list",
    "scheduled.read",
    "scheduled.reschedule",
    "scheduled.sendNow",
    "scheduled.cancel",
    "scheduled.dismiss",
];

/// The rule commands, run with rules in the store, whose rules and runs
/// after each are recorded (`state`).
const RULES: &[&str] = &[
    "mail.rules",
    "mail.parseRule",
    "mail.ruleSource",
    "mail.setRules",
    "mail.ruleMatches",
    "mail.runRule",
    "mail.ruleStatus",
    "mail.stopRule",
];

/// The tag commands, run with tags on mail in the store and the local
/// folders, whose tags after each are recorded (`state`).
const TAGS: &[&str] = &["mail.setTags", "mail.tagList", "mail.replaceTag"];

/// Muting a conversation, with the ones muted after it recorded (`state`).
const MUTES: &[&str] = &["mail.setMuted"];

/// The commands that place mail, run with mail in the local folders too, and
/// where all of it is after each recorded (`state`).
const PLACEMENTS: &[&str] = &["mail.move", "mail.copy", "mail.archive", "mail.delete"];

/// The task commands, run with task lists in the store, whose lists and
/// tasks after each are recorded (`state`).
const TASKS: &[&str] = &[
    "tasks.lists",
    "tasks.items",
    "tasks.forThread",
    "tasks.listCreate",
    "tasks.listRename",
    "tasks.listDelete",
    "tasks.listReorder",
    "tasks.create",
    "tasks.update",
    "tasks.setDone",
    "tasks.delete",
    "tasks.reorder",
    "tasks.clearCompleted",
    "tasks.restore",
];

/// The settings commands, run with settings in the store, whose settings
/// after each are recorded (`state`).
const PREFS: &[&str] = &["app.prefsGet", "app.prefsSet"];

/// The contact note commands, run with a note in the store, whose notes
/// after each are recorded (`state`).
const NOTES: &[&str] = &["contacts.noteGet", "contacts.noteSet"];

/// The commands of a smart folder grouped by person, run with one and a letter
/// sent.
const PEOPLE: &[&str] = &[
    "mail.people",
    "mail.markPeopleRead",
    "mail.movePerson",
    "mail.personMessages",
];

/// The feed commands, run with a second feed account and the garden feed in a
/// folder, whose feeds after each are recorded (`state`).
const FEEDS: &[&str] = &[
    "rss.addFeed",
    "rss.removeFeed",
    "rss.moveFeed",
    "rss.renameFeed",
    "rss.setFeedFolder",
    "rss.feedSettings",
];

/// The account settings, run with settings on Grace to change or clear,
/// whose accounts after each are recorded (`state`).
const ACCOUNTS: &[&str] = &[
    "account.setImages",
    "account.setConversationHtml",
    "account.setUnified",
    "account.setMuted",
    "account.setColor",
    "account.setName",
    "account.setSenderName",
    "account.setSignature",
    "account.setSaveSentCopy",
    "account.setInviteCalendar",
    "account.setComposeDefaults",
    "account.setChatWallpaper",
    "account.setRSSSyncInterval",
    "account.setRSSRetention",
    "account.setAliases",
    "account.reorder",
];

/// Pausing and resuming, with Grace paused, whose accounts after each are
/// recorded (`state`).
const PAUSES: &[&str] = &["account.setPaused"];

/// The connection settings, run with Grace signed in with her pins and
/// aliases, reaching only the fake servers on this machine (which fixtures
/// name by fixed ports), whose connections after each are recorded
/// (`state`).
const CONNECTIONS: &[&str] = &[
    "account.setProxy",
    "account.setCertPin",
    "account.probeCert",
    "account.setAliasSmtp",
    "account.autodiscover",
];

/// The calendar commands, run with events (and, for the agenda, tasks) in
/// the store, whose events after each are recorded (`state`).
const EVENTS: &[&str] = &[
    "calendar.events",
    "calendar.get",
    "calendar.guestSender",
    "calendar.create",
    "calendar.update",
    "calendar.delete",
    "calendar.restore",
    "invite.addToCalendar",
    "invite.removeFromCalendar",
    "invite.respond",
];

/// The folder commands, and those over a whole folder, run with more
/// folders (Trash, Junk, a feed folder, local folders), every account's
/// folders after each recorded (`state`).
const FOLDERS: &[&str] = &[
    "mail.folderCreate",
    "mail.folderSetNotify",
    "mail.folderDelete",
    "mail.folderRename",
    "mail.emptyFolder",
    "mail.markAllRead",
    "mail.starredItems",
];

/// The commands whose background work is recorded too (`refreshes`, the
/// host's calls in order).
const REFRESHES: &[&str] = &[
    "mail.folderSetNotify",
    "mail.folderDelete",
    "mail.folderRename",
    "mail.sync",
    "mail.send",
    "mail.react",
    "scheduled.create",
    "scheduled.reschedule",
    "scheduled.sendNow",
    "scheduled.cancel",
    "scheduled.dismiss",
    "tasks.listCreate",
    "tasks.listRename",
    "tasks.listDelete",
    "tasks.listReorder",
    "tasks.create",
    "tasks.update",
    "tasks.setDone",
    "tasks.delete",
    "tasks.reorder",
    "tasks.clearCompleted",
    "tasks.restore",
    "app.prefsSet",
    "calendar.create",
    "calendar.update",
    "calendar.delete",
    "calendar.restore",
    "invite.addToCalendar",
    "invite.removeFromCalendar",
    "invite.respond",
    "account.setPaused",
];

/// Only a mail account's folders sync, and only when asked.
#[tokio::test]
async fn folder_list_refreshes_mail_accounts_when_asked() {
    let engine = seeded_engine().await;
    let host = Refreshes::default();
    for params in [
        json!({ "account_id": "ada@example.com", "refresh": true }),
        json!({ "account_id": "grace@example.org" }),
        json!({ "account_id": "grace@example.org", "refresh": false }),
        json!({ "account_id": "rss-news", "refresh": true }),
        json!({ "account_id": "local", "refresh": true }),
        json!({ "refresh": true }),
    ] {
        dispatch(&engine, &host, "mail.folderList", &params)
            .await
            .unwrap();
    }
    assert_eq!(*host.0.lock().unwrap(), ["folders ada@example.com"]);
}

/// A thread list refreshes the folder (or feeds) it shows only when asked;
/// local folders never sync, and the unified view refreshes each account.
#[tokio::test]
async fn thread_list_refreshes_what_it_shows_when_asked() {
    let engine = seeded_engine().await;
    let host = Refreshes::default();
    for params in [
        json!({ "account_id": "grace@example.org", "folder_id": "INBOX", "refresh": true }),
        json!({ "account_id": "grace@example.org", "folder_id": "Sent", "limit": 10 }),
        json!({ "account_id": "rss-news", "folder_id": "inbox", "refresh": true }),
        json!({ "account_id": "local", "folder_id": "Receipts", "refresh": true }),
        json!({ "account_id": "unified", "folder_id": "inbox", "refresh": true, "limit": 20 }),
    ] {
        dispatch(&engine, &host, "mail.threadList", &params)
            .await
            .unwrap();
    }
    assert_eq!(
        *host.0.lock().unwrap(),
        [
            "messages grace@example.org INBOX 50",
            "feeds rss-news",
            "messages ada@example.com INBOX 20",
            "messages grace@example.org INBOX 20",
            "feeds rss-news",
        ]
    );
}

#[tokio::test]
async fn unknown_commands_are_refused() {
    let engine = seeded_engine().await;
    let err = dispatch(&engine, &Refreshes::default(), "mail.nope", &json!({}))
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "unknown command: mail.nope");
}

/// Only a page for the reader brings in a thread's missing messages; a full
/// scan, a single message, a feed and local folders never do.
#[tokio::test]
async fn thread_read_fills_gaps_only_for_a_page() {
    let engine = seeded_engine().await;
    let host = Refreshes::default();
    let thread = "grace@example.org#INBOX#t.PG0xMEBleGFtcGxlLmNvbT4";
    for params in [
        json!({ "thread_id": thread, "limit": 20 }),
        json!({ "thread_id": thread }),
        json!({ "thread_id": "grace@example.org#INBOX#12", "limit": 20 }),
        json!({ "thread_id": "rss-news#rss#feed-garden", "limit": 20 }),
    ] {
        dispatch(&engine, &host, "mail.threadRead", &params)
            .await
            .unwrap();
    }
    assert_eq!(
        *host.0.lock().unwrap(),
        ["gaps grace@example.org <m10@example.com>"]
    );
}

/// Gmail's Starred mailbox answers a starred read of any folder for the whole
/// account; a custom view lists only the stars of its own folders.
#[tokio::test]
async fn a_view_lists_the_stars_of_its_folders_only() {
    let engine = seeded_engine().await;
    let ada = "ada@example.com";
    let mut creds = seed_creds(ada, "");
    creds.auth_type = "gmail_oauth".into();
    engine.accounts.lock().await.insert(ada.into(), creds);
    {
        let db = engine.db.lock().unwrap();
        let starred = |uid, subject: &str| crate::imap::MessageHeader {
            starred: true,
            ..seed_message(uid, subject, ("Grace", "grace@example.org"), 100)
        };
        crate::store::ensure_folder(&db, ada, "[Gmail]/Starred").unwrap();
        for (folder, rows) in [
            ("Projects/Garden", vec![starred(31, "Garden star")]),
            (
                "[Gmail]/Starred",
                vec![starred(41, "Garden star"), starred(42, "Other star")],
            ),
        ] {
            crate::store::upsert_messages(&db, ada, folder, &rows).unwrap();
        }
        let views = json!([{ "id": "v", "name": "Garden", "folders": [
            { "accountId": ada, "folderId": "Projects/Garden" },
        ]}]);
        crate::store::setting_set(&db, crate::store::CUSTOM_VIEWS_KEY, &views).unwrap();
    }
    let mut lists = Vec::new();
    for (account, folder) in [(ada, "Projects/Garden"), ("view:v", "inbox")] {
        let params = json!({ "account_id": account, "folder_id": folder, "filter": "starred" });
        let page = dispatch(&engine, &Refreshes::default(), "mail.threadList", &params)
            .await
            .unwrap();
        let threads = page["threads"].as_array().unwrap();
        let mut subjects: Vec<_> = threads
            .iter()
            .map(|thread| thread["subject"].as_str().unwrap().to_string())
            .collect();
        subjects.sort();
        lists.push(subjects);
    }
    assert_eq!(lists[0], ["Garden star", "Other star"]);
    assert_eq!(lists[1], ["Garden star"]);
}

/// A saved search lists the matches of its own folders only, whatever scope the
/// search inside it asks for, and is not marked read as a whole.
#[tokio::test]
async fn a_saved_search_view_lists_its_folders_matches_only() {
    let engine = seeded_engine().await;
    let ada = "ada@example.com";
    {
        let db = engine.db.lock().unwrap();
        for (folder, uid) in [("Projects/Garden", 51), ("INBOX", 61)] {
            crate::store::ensure_folder(&db, ada, folder).unwrap();
            let rows = [
                seed_message(
                    uid,
                    &format!("{folder} boss"),
                    ("Boss", "boss@example.org"),
                    100,
                ),
                seed_message(
                    uid + 1,
                    &format!("{folder} friend"),
                    ("Friend", "friend@example.org"),
                    101,
                ),
            ];
            crate::store::upsert_messages(&db, ada, folder, &rows).unwrap();
            // The friend's mail is tagged in both folders.
            let keys: Vec<String> =
                crate::store::message_tag_keys_in_folder(&db, ada, folder, &[uid + 1])
                    .unwrap()
                    .into_iter()
                    .flatten()
                    .collect();
            crate::store::change_tags(&db, ada, &keys, &["paid".to_string()], &[], false).unwrap();
        }
        let views = json!([
            { "id": "v", "name": "Boss", "query": "from:boss@example.org", "folders": [
                { "accountId": ada, "folderId": "Projects/Garden" },
            ]},
            { "id": "t", "name": "Paid", "query": "tag:paid", "folders": [
                { "accountId": ada, "folderId": "Projects/Garden" },
            ]},
        ]);
        crate::store::setting_set(&db, crate::store::CUSTOM_VIEWS_KEY, &views).unwrap();
    }
    let list = |account: &str, query: &str| {
        let params = json!({ "account_id": account, "folder_id": if account.starts_with("view:") { "inbox" } else { "Projects/Garden" }, "filter": "all", "query": query, "scope": "all", "refresh": false });
        let engine = engine.clone();
        async move {
            let page = dispatch(&engine, &Refreshes::default(), "mail.threadList", &params)
                .await
                .unwrap();
            let mut subjects: Vec<String> = page["threads"]
                .as_array()
                .unwrap()
                .iter()
                .map(|thread| thread["subject"].as_str().unwrap().to_string())
                .collect();
            subjects.sort();
            subjects
        }
    };
    assert_eq!(list("view:v", "").await, ["Projects/Garden boss"]);
    // A tag search spans the account elsewhere, but not in a saved search.
    assert_eq!(
        list(ada, "tag:paid").await,
        ["INBOX friend", "Projects/Garden friend"]
    );
    assert_eq!(list("view:t", "").await, ["Projects/Garden friend"]);

    let marked = dispatch(
        &engine,
        &Refreshes::default(),
        "mail.markAllRead",
        &json!({ "account_id": "view:v" }),
    )
    .await;
    assert!(format!("{:#}", marked.unwrap_err()).contains("saved search"));
}

/// On a server's core, which both apps read, a setting the two share is
/// written in both spellings, converted, and named in the answer for the
/// gateway; one set before they were paired reads in the other spelling.
#[tokio::test]
async fn a_server_keeps_a_settings_desktop_and_mobile_rows_in_step() {
    let engine = seeded_engine().await;
    let host = Refreshes(Mutex::default(), true);
    let set = |key: &str, value: Value| json!({ "key": key, "value": value });
    let answer = dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("show_real_avatars", json!(true)),
    )
    .await
    .unwrap();
    assert_eq!(answer["paired"], "mobile.app.show_sender_images_v1");
    let get = |keys: &[&str]| json!({ "keys": keys });
    let read = dispatch(
        &engine,
        &host,
        "app.prefsGet",
        &get(&["mobile.app.show_sender_images_v1"]),
    )
    .await
    .unwrap();
    assert_eq!(read["prefs"]["mobile.app.show_sender_images_v1"], true);

    // Converted: mobile keeps the toolbar as one string, desktop a list.
    dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("mobile.app.conversation_toolbar_v1", json!("archive,star")),
    )
    .await
    .unwrap();
    let read = dispatch(
        &engine,
        &host,
        "app.prefsGet",
        &get(&["conversation_toolbar"]),
    )
    .await
    .unwrap();
    assert_eq!(
        read["prefs"]["conversation_toolbar"],
        json!(["archive", "star"])
    );

    // Set before the two were paired: read in the other spelling.
    crate::store::setting_set(
        &engine.db.lock().unwrap(),
        "thread_preview_line",
        &json!(false),
    )
    .unwrap();
    let read = dispatch(
        &engine,
        &host,
        "app.prefsGet",
        &get(&["mobile.app.thread_preview_line_v1"]),
    )
    .await
    .unwrap();
    assert_eq!(read["prefs"]["mobile.app.thread_preview_line_v1"], false);

    // A value the other app's spelling can't hold is refused, and neither
    // row changes.
    let boards = &["kanban_boards", "mobile.kanban.kanban_boards_v1"];
    let before = dispatch(&engine, &host, "app.prefsGet", &get(boards))
        .await
        .unwrap();
    let refused = dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("mobile.kanban.kanban_boards_v1", json!("{not json")),
    )
    .await;
    assert!(refused.is_err());
    let after = dispatch(&engine, &host, "app.prefsGet", &get(boards))
        .await
        .unwrap();
    assert_eq!(after, before);

    // Valid JSON, but no list of boards, or a list with no board in it:
    // refused too.
    let twice = json!([{ "id": "b2", "name": "A" }, { "id": "b2", "name": "B" }]).to_string();
    let unnamed = json!([{ "id": "", "name": "A" }]).to_string();
    for value in ["{}", "[null]", twice.as_str(), unnamed.as_str()] {
        let refused = dispatch(
            &engine,
            &host,
            "app.prefsSet",
            &set("mobile.kanban.kanban_boards_v1", json!(value)),
        )
        .await;
        assert!(refused.is_err(), "{value}");
    }
    // A theme the other app can't take would be dropped there: refused.
    let refused = dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set(
            "custom_themes",
            json!([{ "id": "t1", "name": "Sea", "source": {} }]),
        ),
    )
    .await;
    assert!(refused.is_err());

    // A toolbar pinned on mobile keeps desktop's own actions, which mobile
    // doesn't offer and so can't have unpinned.
    dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("conversation_toolbar", json!(["archive", "saveEml"])),
    )
    .await
    .unwrap();
    dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("mobile.app.conversation_toolbar_v1", json!("star,tags")),
    )
    .await
    .unwrap();
    let read = dispatch(
        &engine,
        &host,
        "app.prefsGet",
        &get(&["conversation_toolbar"]),
    )
    .await
    .unwrap();
    assert_eq!(
        read["prefs"]["conversation_toolbar"],
        json!(["star", "tags", "saveEml"])
    );

    // One desktop offers is unpinned for both when it is unpinned there.
    for (pinned, kept) in [
        (json!(["archive", "unread"]), true),
        (json!(["archive"]), false),
    ] {
        dispatch(
            &engine,
            &host,
            "app.prefsSet",
            &set("conversation_toolbar", pinned),
        )
        .await
        .unwrap();
        let key = "mobile.app.conversation_toolbar_v1";
        let read = dispatch(&engine, &host, "app.prefsGet", &get(&[key]))
            .await
            .unwrap();
        let mobile = read["prefs"][key].as_str().unwrap().to_string();
        assert_eq!(mobile.split(',').any(|id| id == "unread"), kept, "{mobile}");
    }

    // A board rewritten on mobile keeps the fields only desktop has.
    let board = json!({ "id": "b1", "name": "Work", "columns": [], "showUnreadBadge": true });
    dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("kanban_boards", json!([board])),
    )
    .await
    .unwrap();
    let renamed = json!([{ "id": "b1", "name": "Office", "columns": [] }]).to_string();
    dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("mobile.kanban.kanban_boards_v1", json!(renamed)),
    )
    .await
    .unwrap();
    let read = dispatch(&engine, &host, "app.prefsGet", &get(&["kanban_boards"]))
        .await
        .unwrap();
    assert_eq!(read["prefs"]["kanban_boards"][0]["name"], "Office");
    assert_eq!(read["prefs"]["kanban_boards"][0]["showUnreadBadge"], true);

    // A picture cleared on one app is cleared on the other: a field both
    // hold, left out, is gone.
    let pictured =
        json!([{ "id": "b1", "name": "Office", "columns": [], "avatarUrl": "/media/b1.png" }]);
    dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("kanban_boards", pictured),
    )
    .await
    .unwrap();
    let cleared = json!([{ "id": "b1", "name": "Office", "columns": [] }]).to_string();
    dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("mobile.kanban.kanban_boards_v1", json!(cleared)),
    )
    .await
    .unwrap();
    let read = dispatch(&engine, &host, "app.prefsGet", &get(&["kanban_boards"]))
        .await
        .unwrap();
    assert_eq!(read["prefs"]["kanban_boards"][0].get("avatarUrl"), None);

    // Tasks back on from mobile catches up, as from desktop.
    host.0.lock().unwrap().clear();
    dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("mobile.app.tasks_enabled_v1", json!(true)),
    )
    .await
    .unwrap();
    assert!(
        host.0
            .lock()
            .unwrap()
            .contains(&"sync google tasks".to_string()),
        "{:?}",
        host.0.lock().unwrap()
    );

    // A setting of one app's alone is written once.
    let answer = dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &set("send_shortcut", json!("enter")),
    )
    .await
    .unwrap();
    assert_eq!(answer.get("paired"), None);
}

/// On a device's own core, each app's rows stay its own.
#[tokio::test]
async fn a_devices_core_writes_a_shared_setting_once() {
    let engine = seeded_engine().await;
    let host = Refreshes::default();
    let answer = dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &json!({ "key": "show_real_avatars", "value": true }),
    )
    .await
    .unwrap();
    assert_eq!(answer.get("paired"), None);
    let read = dispatch(
        &engine,
        &host,
        "app.prefsGet",
        &json!({ "keys": ["mobile.app.show_sender_images_v1"] }),
    )
    .await
    .unwrap();
    assert_eq!(read["prefs"], json!({}));
}

/// Mobile, with no toolbar stored, shows its default: a toolbar pinned on
/// desktop keeps mobile's own actions of that default, which desktop can't
/// have unpinned.
#[tokio::test]
async fn a_toolbar_paired_onto_none_keeps_the_defaults_own_actions() {
    let engine = seeded_engine().await;
    let host = Refreshes(Mutex::default(), true);
    dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &json!({ "key": "conversation_toolbar", "value": ["archive"] }),
    )
    .await
    .unwrap();
    let read = dispatch(
        &engine,
        &host,
        "app.prefsGet",
        &json!({ "keys": ["mobile.app.conversation_toolbar_v1"] }),
    )
    .await
    .unwrap();
    assert_eq!(
        read["prefs"]["mobile.app.conversation_toolbar_v1"],
        "archive,tags"
    );
}

/// A desktop theme in any CSS color desktop's editor reads reaches mobile
/// in hex, the only colors it reads.
#[tokio::test]
async fn a_desktop_theme_pairs_to_mobile_in_hex() {
    let engine = seeded_engine().await;
    let host = Refreshes(Mutex::default(), true);
    let source = json!({
        "appearance": "dark",
        "bgApp": "rgb(10, 20, 30)",
        "surface": "#ABC",
        "sideNav": "hsl(120, 100%, 25%)",
        "accent": "#0e7a58",
        "text": "rgba(255, 255, 255, 0.5)",
    });
    dispatch(
        &engine,
        &host,
        "app.prefsSet",
        &json!({ "key": "custom_themes", "value": [{ "id": "t1", "name": "Sea", "source": source }] }),
    )
    .await
    .unwrap();
    let read = dispatch(
        &engine,
        &host,
        "app.prefsGet",
        &json!({ "keys": ["mobile.app.custom_themes_v1"] }),
    )
    .await
    .unwrap();
    let themes: Value = serde_json::from_str(
        read["prefs"]["mobile.app.custom_themes_v1"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        themes[0]["source"],
        "dark,#0a141e,#aabbcc,#008000,#0e7a58,#ffffff80"
    );
}
