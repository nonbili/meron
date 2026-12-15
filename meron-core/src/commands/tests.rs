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

/// The accounts a command asked to refresh.
#[derive(Default)]
struct Refreshes(Mutex<Vec<String>>);

impl CommandHost for Refreshes {
    fn refresh_folders(&self, account: &str) {
        self.0.lock().unwrap().push(account.to_string());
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
    for &command in super::COMMANDS {
        let mut cases = fixture(command);
        for case in &mut cases {
            let engine = seeded_engine().await;
            let got = dispatch(&engine, &Refreshes::default(), command, &case["params"])
                .await
                .unwrap();
            if updating() {
                case["result"] = got;
                continue;
            }
            assert_eq!(
                got,
                case["result"],
                "{command} / {}:\n{}",
                case["name"],
                serde_json::to_string_pretty(&got).unwrap()
            );
        }
        if updating() {
            write_fixture(command, cases);
        }
    }
}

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
    assert_eq!(*host.0.lock().unwrap(), ["ada@example.com"]);
}

#[tokio::test]
async fn unknown_commands_are_refused() {
    let engine = seeded_engine().await;
    let err = dispatch(&engine, &Refreshes::default(), "mail.nope", &json!({}))
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "unknown command: mail.nope");
}
