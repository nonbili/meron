//! The frontend command contracts in `desktop/testdata/commands/` (kept under
//! the Go module, so Go's test cache sees them change), answered here. The
//! desktop bridge tests check it passes them through unchanged
//! (`desktop/command_contract_test.go`). The data is fictional.
//! `UPDATE_COMMAND_FIXTURES=1` records the results instead of checking them.

use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

use super::{CommandHost, dispatch};
use crate::engine::{Engine, EngineHost};
use crate::imap::{self, Creds, Folder, MessageHeader};
use crate::secrets;
use crate::store::{self, AccountMeta};

/// A store in memory, and local folders in another.
#[derive(Default)]
struct Host {
    archive: Mutex<Option<Arc<Engine>>>,
}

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
    fn local_archive(&self, _main: &Engine) -> anyhow::Result<Arc<Engine>> {
        let mut slot = self.archive.lock().unwrap();
        if let Some(archive) = slot.as_ref() {
            return Ok(archive.clone());
        }
        let archive = Arc::new(Engine::for_archive(Box::new(Host::default()))?);
        {
            let db = archive.db.lock().unwrap();
            store::create_local_folder(&db, "Receipts")?;
            store::create_local_folder(&db, "Trips/Kyoto")?;
        }
        *slot = Some(archive.clone());
        Ok(archive)
    }
}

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
        proxy: crate::proxy::ProxyChoice::Global,
        cert_pin: None,
        smtp_cert_pin: None,
        rejected_grant: None,
    }
}

/// An engine over a fresh store holding the fixtures' accounts and folders:
/// one mail account signed in, one whose password is missing, and a feed
/// account.
async fn seeded_engine() -> Arc<Engine> {
    let engine = Arc::new(Engine::new(Box::new(Host::default())).unwrap());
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
