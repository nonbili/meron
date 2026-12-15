//! The frontend command contracts in `desktop/testdata/commands/` that the
//! desktop bridge still translates into core methods: each case records what
//! the bridge asks the core (`core_method`, `core_params`) and what the core
//! answers (`core_result`, or `core_error`), with the flags it left in the
//! store for a mutation (`core_state`), checked here; `desktop/command_contract_test.go`
//! checks the rest. `UPDATE_COMMAND_FIXTURES=1` records them instead.

use serde_json::Value;

use super::dispatch;
use meron_core::protocol::Request;

include!("../../commands/seed.rs");

/// The commands the bridge translates.
const BRIDGED: &[&str] = &[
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
    "account.setChatWallpaper",
    "account.setRSSSyncInterval",
    "account.setRSSRetention",
    "account.setAliases",
    "account.reorder",
];

/// The commands whose effect on the store is recorded too (`core_state`).
const MUTATIONS: &[&str] = &[];

/// The commands that go online, whose servers the seed takes offline.
const ONLINE: &[&str] = &[];

/// The outbox commands, run against a seeded outbox whose state after each
/// is recorded too (`core_state`).
const OUTBOX: &[&str] = &[];

/// The rule commands, run with rules in the store, whose rules and runs
/// after each are recorded (`core_state`).
const RULES: &[&str] = &[];

/// The tag commands, run with tags on mail in the store and the local
/// folders, whose tags after each are recorded (`core_state`).
const TAGS: &[&str] = &[];

/// The commands that place mail, run with mail in the local folders too, and
/// where all of it is after each recorded (`core_state`).
const PLACEMENTS: &[&str] = &[];

/// The folder commands, and those over a whole folder, run with more
/// folders (Trash, Junk, a feed folder, local folders), every account's
/// folders after each recorded (`core_state`).
const FOLDERS: &[&str] = &[];

/// The account settings, whose accounts after each are recorded
/// (`core_state`).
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
    "account.setChatWallpaper",
    "account.setRSSSyncInterval",
    "account.setRSSRetention",
    "account.setAliases",
    "account.reorder",
];

fn fixture_path(command: &str) -> String {
    format!(
        "{}/../desktop/testdata/commands/{command}.json",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn updating() -> bool {
    std::env::var("UPDATE_COMMAND_FIXTURES").as_deref() == Ok("1")
}

#[tokio::test]
async fn sidecar_answers_the_recorded_core_calls() {
    for &command in BRIDGED {
        let path = fixture_path(command);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"));
        let mut fixture: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(fixture["command"], command);
        for case in fixture["cases"].as_array_mut().unwrap() {
            // One the bridge answers without asking the core.
            if case["core_method"].is_null() {
                continue;
            }
            let engine = seeded_engine().await;
            if MUTATIONS.contains(&command)
                || ONLINE.contains(&command)
                || FOLDERS.contains(&command)
            {
                prepare_mutations(&engine);
            }
            if FOLDERS.contains(&command) {
                seed_local_mail(&engine);
                seed_folders(&engine);
            }
            if OUTBOX.contains(&command) {
                seed_outbox(&engine);
            }
            if PLACEMENTS.contains(&command) || TAGS.contains(&command) {
                seed_local_mail(&engine);
            }
            if TAGS.contains(&command) {
                seed_tags(&engine);
            }
            if RULES.contains(&command) {
                seed_rules(&engine);
            }
            if ACCOUNTS.contains(&command) {
                seed_account_settings(&engine);
            }
            let out = std::sync::Arc::new(tokio::sync::Mutex::new(tokio::io::stdout()));
            let request = Request {
                id: 1,
                method: case["core_method"].as_str().unwrap().into(),
                params: case["core_params"].clone(),
            };
            // An error is answered as the sidecar sends it.
            let (got, error) = match dispatch(&engine, &request, &out).await {
                Ok(mut got) => {
                    stable(&mut got);
                    (got, Value::Null)
                }
                Err(err) => (Value::Null, Value::String(fixture_error(&err))),
            };
            let state = if MUTATIONS.contains(&command) {
                flag_state(&engine)
            } else if OUTBOX.contains(&command) {
                outbox_state(&engine)
            } else if PLACEMENTS.contains(&command) {
                placement_state(&engine)
            } else if TAGS.contains(&command) {
                tag_state(&engine)
            } else if RULES.contains(&command) {
                rule_state(&engine)
            } else if FOLDERS.contains(&command) {
                folder_state(&engine)
            } else if ACCOUNTS.contains(&command) {
                account_state(&engine)
            } else {
                Value::Null
            };
            if updating() {
                let case = case.as_object_mut().unwrap();
                for (key, value) in [
                    ("core_result", got),
                    ("core_error", error),
                    ("core_state", state),
                ] {
                    if value.is_null() {
                        case.remove(key);
                    } else {
                        case.insert(key.into(), value);
                    }
                }
                continue;
            }
            let name = &case["name"];
            assert_eq!(got, case["core_result"], "{command} / {name}:\n{got:#}");
            assert_eq!(error, case["core_error"], "{command} / {name}");
            assert_eq!(state, case["core_state"], "{command} / {name}:\n{state:#}");
        }
        if updating() {
            let text = serde_json::to_string_pretty(&fixture).unwrap() + "\n";
            std::fs::write(&path, text).unwrap();
        }
    }
}
