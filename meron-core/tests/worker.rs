//! Worker mode (`MERON_WORKER=1`, src/sidecar/worker.rs), driven as the
//! server drives it: the `meron-core` binary, a bootstrap line, then requests.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use meron_core::imap::Creds;
use meron_core::store;
use serde_json::{Value, json};

const ACCOUNT: &str = "acct";

/// A fresh profile holding one mail account whose servers nothing listens on.
fn profile(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("meron-worker-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let conn = store::open_at(dir.join("meron.db")).unwrap();
    let meta = store::AccountMeta {
        engine: "mail".into(),
        provider: "imap".into(),
        email: "ada@example.com".into(),
        display_name: "Ada".into(),
        avatar_url: String::new(),
        sender_name: "Ada".into(),
    };
    let creds = Creds {
        host: "127.0.0.1".into(),
        port: 9,
        user: "ada@example.com".into(),
        password: String::new(),
        tls: false,
        starttls: false,
        smtp_host: "127.0.0.1".into(),
        smtp_port: 9,
        smtp_tls: false,
        smtp_starttls: false,
        auth_type: "password".into(),
        access_token: None,
        refresh_token: None,
        token_expires_at: 0,
        oauth_client_id: String::new(),
        oauth_client_secret: String::new(),
        oauth_token_url: String::new(),
        oauth_scope: String::new(),
        proxy: Default::default(),
        cert_pin: None,
        smtp_cert_pin: None,
        rejected_grant: None,
    };
    store::upsert_account(&conn, ACCOUNT, &meta, &creds).unwrap();
    dir
}

fn worker(dir: &Path, keyring_off: bool) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_meron-core"));
    command
        .env_clear()
        .env("HOME", dir)
        .env("MERON_CORE_DB", dir.join("meron.db"))
        .env("MERON_ARCHIVE_DB", dir.join("archive.db"))
        .env("MERON_MEDIA_DIR", dir.join("media"))
        .env("MERON_SECURE_MEDIA_DIR", dir.join("secure-media"))
        .env("MERON_WORKER", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if keyring_off {
        command.env("MERON_KEYRING", "off");
    }
    command.spawn().unwrap()
}

/// Everything the worker wrote, once it has exited.
fn output(child: Child) -> Vec<Value> {
    let output = child.wait_with_output().unwrap();
    output
        .stdout
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .collect()
}

fn event<'a>(lines: &'a [Value], name: &str) -> Option<&'a Value> {
    lines.iter().find(|line| line["event"] == name)
}

#[test]
fn bootstrap_secrets_load_the_account() {
    let dir = profile("secrets");
    let mut child = worker(&dir, true);
    let mut stdin = child.stdin.take().unwrap();
    writeln!(
        stdin,
        "{}",
        json!({ "bootstrap": { "secrets": { ACCOUNT: { "password": "pw" } } } })
    )
    .unwrap();
    writeln!(
        stdin,
        "{}",
        json!({ "id": 1, "method": "account.list", "params": {} })
    )
    .unwrap();
    drop(stdin);
    let lines = output(child);
    assert!(event(&lines, "ready").is_some(), "{lines:?}");
    let list = lines
        .iter()
        .find(|line| line["id"] == 1)
        .expect("account.list answered");
    let account = &list["result"]["accounts"][0];
    assert_eq!(account["id"], ACCOUNT);
    assert_eq!(account["needs_reconnect"], false, "{account}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn without_secrets_the_account_needs_reconnect() {
    let dir = profile("no-secrets");
    let mut child = worker(&dir, true);
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({ "bootstrap": {} })).unwrap();
    writeln!(
        stdin,
        "{}",
        json!({ "id": 1, "method": "account.list", "params": {} })
    )
    .unwrap();
    drop(stdin);
    let lines = output(child);
    let list = lines
        .iter()
        .find(|line| line["id"] == 1)
        .expect("account.list answered");
    assert_eq!(list["result"]["accounts"][0]["needs_reconnect"], true);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn closing_stdin_still_answers_every_request() {
    let dir = profile("drain");
    let mut child = worker(&dir, true);
    let mut stdin = child.stdin.take().unwrap();
    writeln!(
        stdin,
        "{}",
        json!({ "bootstrap": { "secrets": { ACCOUNT: { "password": "pw" } } } })
    )
    .unwrap();
    for id in 1..=50 {
        writeln!(
            stdin,
            "{}",
            json!({ "id": id, "method": "account.list", "params": {} })
        )
        .unwrap();
    }
    drop(stdin);
    let lines = output(child);
    let answered = lines
        .iter()
        .filter(|line| line.get("result").is_some())
        .count();
    assert_eq!(answered, 50, "{lines:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_worker_needs_the_keyring_off() {
    let dir = profile("keyring");
    let child = worker(&dir, false);
    let lines = output(child);
    let fatal = event(&lines, "core.fatal").expect("core.fatal");
    assert!(
        fatal["detail"]["message"]
            .as_str()
            .unwrap()
            .contains("MERON_KEYRING=off")
    );
    assert!(event(&lines, "ready").is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_bad_bootstrap_is_fatal() {
    let dir = profile("bad");
    let mut child = worker(&dir, true);
    let mut stdin = child.stdin.take().unwrap();
    writeln!(
        stdin,
        "{}",
        json!({ "id": 1, "method": "account.list", "params": {} })
    )
    .unwrap();
    drop(stdin);
    let lines = output(child);
    let fatal = event(&lines, "core.fatal").expect("core.fatal");
    assert!(
        fatal["detail"]["message"]
            .as_str()
            .unwrap()
            .contains("bootstrap")
    );
    assert!(event(&lines, "ready").is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_worker_refuses_what_the_server_manages() {
    let dir = profile("refuse");
    let mut child = worker(&dir, true);
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({ "bootstrap": {} })).unwrap();
    for (id, method) in [
        "account.connect",
        "account.addRss",
        "account.remove",
        "watch.start",
        "backup.import",
        "sync.enable",
    ]
    .iter()
    .enumerate()
    {
        writeln!(
            stdin,
            "{}",
            json!({ "id": id, "method": method, "params": {} })
        )
        .unwrap();
    }
    drop(stdin);
    let lines = output(child);
    let refused = lines
        .iter()
        .filter(|line| line["error"]["message"] == "not available in a worker")
        .count();
    assert_eq!(refused, 6, "{lines:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_bad_bootstrap_never_echoes_a_secret() {
    let dir = profile("redact");
    let mut child = worker(&dir, true);
    let mut stdin = child.stdin.take().unwrap();
    // A password where a secrets object belongs.
    writeln!(
        stdin,
        "{}",
        json!({ "bootstrap": { "secrets": { ACCOUNT: "hunter2-secret" } } })
    )
    .unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let everything = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(everything.contains("bad bootstrap"), "{everything}");
    assert!(!everything.contains("hunter2-secret"), "{everything}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn closing_stdin_waits_for_the_work_a_request_started() {
    let dir = profile("detached");
    let mut child = worker(&dir, true);
    let mut stdin = child.stdin.take().unwrap();
    writeln!(
        stdin,
        "{}",
        json!({ "bootstrap": { "secrets": { ACCOUNT: { "password": "pw" } } } })
    )
    .unwrap();
    // Answered with "queued" at once; the sync itself runs on and fails
    // against the closed port after the worker was told to close.
    writeln!(
        stdin,
        "{}",
        json!({ "id": 1, "method": "messages.sync", "params": { "account": ACCOUNT, "folder": "INBOX" } })
    )
    .unwrap();
    drop(stdin);
    let lines = output(child);
    assert_eq!(
        lines.iter().find(|line| line["id"] == 1).unwrap()["result"]["queued"],
        true
    );
    assert!(event(&lines, "mail.syncError").is_some(), "{lines:?}");
    let _ = std::fs::remove_dir_all(dir);
}
