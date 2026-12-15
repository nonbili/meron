//! The frontend command contracts in `desktop/testdata/commands/` (under the
//! Go module, so Go's test cache sees them change), run through the
//! sidecar. Each case names a frontend command, what the desktop bridge sends
//! the core for it today (`core_method`, `core_params`) and what the core
//! answers (`core_result`); the Go bridge tests check the rest of the path
//! (`desktop/command_contract_test.go`). The data is fictional.

use serde_json::Value;
use std::sync::Arc;

use meron_core::engine::{Engine, EngineHost};
use meron_core::imap::{Creds, Folder, MessageHeader};
use meron_core::protocol::Request;
use meron_core::store::{self, AccountMeta};
use meron_core::{imap, secrets};

use super::dispatch;

struct Host;

impl EngineHost for Host {
    fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
        store::open_at(":memory:")
    }
    fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut imap::Creds) {}
    fn store_secret(
        &self,
        _: &rusqlite::Connection,
        _: &str,
        _: &secrets::Secrets,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

fn fixture_path(command: &str) -> String {
    format!(
        "{}/../desktop/testdata/commands/{command}.json",
        env!("CARGO_MANIFEST_DIR")
    )
}

pub(crate) fn updating() -> bool {
    std::env::var("UPDATE_COMMAND_FIXTURES").as_deref() == Ok("1")
}

pub(crate) fn fixture(command: &str) -> Vec<Value> {
    let path = fixture_path(command);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"));
    let fixture: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(fixture["command"], command);
    fixture["cases"].as_array().unwrap().clone()
}

pub(crate) fn write_fixture(command: &str, cases: Vec<Value>) {
    let fixture = serde_json::json!({ "command": command, "cases": cases });
    let text = serde_json::to_string_pretty(&fixture).unwrap() + "\n";
    std::fs::write(fixture_path(command), text).unwrap();
}

fn creds(email: &str, password: &str) -> Creds {
    Creds {
        host: "imap.example.com".into(),
        port: 993,
        user: email.into(),
        password: password.into(),
        tls: true,
        starttls: false,
        smtp_host: "smtp.example.com".into(),
        smtp_port: 465,
        smtp_tls: true,
        smtp_starttls: false,
        auth_type: "password".into(),
        access_token: None,
        refresh_token: None,
        token_expires_at: 0,
        oauth_client_id: String::new(),
        oauth_client_secret: String::new(),
        oauth_token_url: String::new(),
        oauth_scope: String::new(),
        proxy: meron_core::proxy::ProxyChoice::Global,
        cert_pin: None,
        smtp_cert_pin: None,
        rejected_grant: None,
    }
}

/// An engine over a fresh store holding the fixtures' accounts and folders:
/// one mail account signed in, one whose password is missing, and a feed
/// account.
pub(crate) async fn seeded_engine() -> Arc<Engine> {
    let engine = Arc::new(Engine::new(Box::new(Host)).unwrap());
    {
        let db = engine.db.lock().unwrap();
        for (id, name) in [
            ("ada@example.com", "Ada Example"),
            ("grace@example.org", "Grace Sample"),
        ] {
            let meta = AccountMeta {
                engine: "mail".into(),
                provider: "custom".into(),
                email: id.into(),
                display_name: name.into(),
                avatar_url: String::new(),
                sender_name: String::new(),
            };
            store::upsert_account(&db, id, &meta, &creds(id, "")).unwrap();
        }
        store::set_account_color(&db, "grace@example.org", Some("#3366cc")).unwrap();
        db.execute(
            "INSERT INTO accounts(id, engine, provider, email, display_name, config, sort_order)
                 VALUES('rss-news', 'rss', 'rss', 'rss-news.local', 'News', '{}', 5)",
            [],
        )
        .unwrap();
        let folder = |name: &str, special_use: Option<&str>| Folder {
            name: name.into(),
            delimiter: Some("/".into()),
            special_use: special_use.map(str::to_string),
            ..Default::default()
        };
        store::upsert_folders(
            &db,
            "ada@example.com",
            &[
                folder("INBOX", None),
                folder("Archive", None),
                // "Entwürfe" in modified UTF-7.
                folder("Entw&APw-rfe", Some("drafts")),
                folder("Quarantine", Some("junk")),
                folder("Projects/Garden", None),
            ],
        )
        .unwrap();
        store::upsert_messages(
            &db,
            "ada@example.com",
            "INBOX",
            &[
                MessageHeader {
                    uid: 1,
                    subject: "Seed order".into(),
                    seen: false,
                    ..Default::default()
                },
                MessageHeader {
                    uid: 2,
                    subject: "Read already".into(),
                    seen: true,
                    ..Default::default()
                },
            ],
        )
        .unwrap();
        assert!(store::set_folder_notify(&db, "ada@example.com", "Projects/Garden", true).unwrap());
    }
    engine.accounts.lock().await.insert(
        "ada@example.com".into(),
        creds("ada@example.com", "fictional-password"),
    );
    engine
}

async fn call(engine: &Arc<Engine>, method: &str, params: Value) -> anyhow::Result<Value> {
    let out = Arc::new(tokio::sync::Mutex::new(tokio::io::stdout()));
    dispatch(
        engine,
        &Request {
            id: 1,
            method: method.into(),
            params,
        },
        &out,
    )
    .await
}

/// The core answers what the desktop bridge asks it today exactly as the
/// fixtures record. `UPDATE_COMMAND_FIXTURES=1` records them instead.
#[tokio::test]
async fn sidecar_answers_the_recorded_core_calls() {
    for command in ["account.list", "mail.folderList"] {
        let mut cases = fixture(command);
        for case in &mut cases {
            let engine = seeded_engine().await;
            let got = call(
                &engine,
                case["core_method"].as_str().unwrap(),
                case["core_params"].clone(),
            )
            .await
            .unwrap();
            if updating() {
                case["core_result"] = got;
                continue;
            }
            assert_eq!(
                got,
                case["core_result"],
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
