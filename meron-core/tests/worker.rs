//! Worker mode (`MERON_WORKER=1`, src/sidecar/worker.rs), driven as the
//! server drives it: the `meron-core` binary, a bootstrap line, then requests.

use std::io::{BufRead, Write};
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
        "account.setProxy",
        "account.setAliasSmtp",
        "account.setCertPin",
        "account.probeCert",
        "account.autodiscover",
        "watch.start",
        "backup.import",
        "sync.enable",
        // No scheduler runs in a worker: send-later mail would never go.
        "scheduled.create",
        "scheduled.list",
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
    assert_eq!(refused, 13, "{lines:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_worker_autodiscovers_where_mailboxes_may_be_the_users() {
    let dir = profile("autodiscover");
    // A provider the core knows, answered without the network.
    let request = json!({ "id": 1, "method": "account.autodiscover", "params": { "email": "ada@fastmail.com" } });
    let lines = run_worker(
        &dir,
        json!({ "any_host": true, "guard": { "trusted": [] } }),
        &[request],
    );
    let answer = lines.iter().find(|line| line["id"] == 1).expect("answered");
    assert_eq!(
        answer["result"]["imap_host"], "imap.fastmail.com",
        "{lines:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_worker_leaves_calendar_contact_and_task_servers_alone() {
    let dir = profile("refuse-dav");
    let requests: Vec<Value> = [
        "caldav.accounts",
        "caldav.add",
        "caldav.sync",
        "carddav.accounts",
        "carddav.contacts",
        "googleTasks.sync",
    ]
    .iter()
    .enumerate()
    .map(|(id, method)| json!({ "id": id, "method": method, "params": {} }))
    .collect();
    let lines = run_worker(&dir, json!({}), &requests);
    let refused = lines
        .iter()
        .filter(|line| line["error"]["message"] == "not available in a worker")
        .count();
    assert_eq!(refused, requests.len(), "{lines:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_worker_takes_settings_but_not_a_proxy() {
    let dir = profile("settings");
    let lines = run_worker(
        &dir,
        json!({}),
        &[
            json!({ "id": 1, "method": "app.prefsSet", "params": { "key": "theme_id", "value": "dusk" } }),
            json!({ "id": 2, "method": "app.prefsSet", "params": { "key": "proxy", "value": { "url": "socks5://10.0.0.9:1080" } } }),
        ],
    );
    let answer = |lines: &[Value], id: u64| lines.iter().find(|line| line["id"] == id).cloned();
    assert_eq!(
        answer(&lines, 1).unwrap()["result"],
        json!({ "ok": true, "paired": "mobile.app.appearance_mode_v1" }),
        "{lines:?}"
    );
    assert_eq!(
        answer(&lines, 2).unwrap()["error"]["message"],
        "not available in a worker"
    );
    // Read by the next worker, once the first has stored what it took.
    let lines = run_worker(
        &dir,
        json!({}),
        &[
            json!({ "id": 3, "method": "app.prefsGet", "params": { "keys": ["theme_id", "proxy"] } }),
        ],
    );
    assert_eq!(
        answer(&lines, 3).unwrap()["result"],
        json!({ "prefs": { "theme_id": "dusk" } }),
        "{lines:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A tab's boot read names its settings session; its stamped writes then
/// still count, and so do another tab's.
#[test]
fn a_worker_keeps_every_tabs_settings_writes() {
    let dir = profile("tabs");
    let set = |id: u64, session: &str| {
        json!({ "id": id, "method": "app.prefsSet", "params": {
            "key": "theme_id", "value": session, "session": session, "seq": 1,
        } })
    };
    let lines = run_worker(
        &dir,
        json!({}),
        &[
            json!({ "id": 1, "method": "app.prefsGet", "params": { "keys": [], "session": "tab-a" } }),
            json!({ "id": 2, "method": "app.prefsGet", "params": { "keys": [], "session": "tab-b" } }),
            set(3, "tab-a"),
            set(4, "tab-b"),
        ],
    );
    for id in [3, 4] {
        let answer = lines.iter().find(|line| line["id"] == id).unwrap();
        assert_eq!(
            answer["result"],
            json!({ "ok": true, "paired": "mobile.app.appearance_mode_v1" }),
            "{lines:?}"
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_worker_never_opens_local_folders() {
    let dir = profile("local");
    let mut child = worker(&dir, true);
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({ "bootstrap": {} })).unwrap();
    for (id, (method, params)) in [
        (
            "messages.move",
            json!({ "account": "local", "folder": "Receipts", "uid": 1, "target_folder": "Old" }),
        ),
        (
            "mail.move",
            json!({ "thread_id": "local#Receipts#1", "target_folder_id": "Old" }),
        ),
        ("mail.delete", json!({ "thread_id": "local#Receipts#1" })),
        (
            "mail.folderCreate",
            json!({ "account_id": "local", "name": "Seeds" }),
        ),
        (
            "mail.folderRename",
            json!({ "account_id": "local", "folder_id": "Receipts", "name": "Bills" }),
        ),
        (
            "mail.markAllRead",
            json!({ "account_id": "local", "folder_id": "Receipts" }),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(
            stdin,
            "{}",
            json!({ "id": id, "method": method, "params": params })
        )
        .unwrap();
    }
    drop(stdin);
    let lines = output(child);
    let refused = lines
        .iter()
        .filter(|line| line["error"]["message"] == "Local folders are unavailable on this device")
        .count();
    assert_eq!(refused, 6, "{lines:?}");
    assert!(!dir.join("archive.db").exists());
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

#[test]
fn the_bootstrap_provides_the_accounts() {
    // An empty profile: the server's first worker for a new user.
    let dir = std::env::temp_dir().join(format!("meron-worker-provide-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut child = worker(&dir, true);
    let mut stdin = child.stdin.take().unwrap();
    let account = json!({
        "id": "u1",
        "email": "ada@example.com",
        "name": "Ada",
        "imap": { "host": "127.0.0.1", "port": 9, "security": "starttls" },
        "smtp": { "host": "127.0.0.1", "port": 9, "security": "none" },
    });
    let bootstrap = json!({ "bootstrap": {
        "accounts": [account],
        "secrets": { "u1": { "password": "pw" } },
    } });
    writeln!(stdin, "{bootstrap}").unwrap();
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
    let accounts = list["result"]["accounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 1, "{list}");
    assert_eq!(accounts[0]["id"], "u1");
    assert_eq!(accounts[0]["email"], "ada@example.com");
    assert_eq!(accounts[0]["needs_reconnect"], false, "{list}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_bootstrap_key_encrypts_the_store() {
    let dir = std::env::temp_dir().join(format!("meron-worker-key-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = "ab".repeat(32);
    let account = json!({
        "id": "u1",
        "email": "ada@example.com",
        "imap": { "host": "127.0.0.1", "port": 9, "security": "tls" },
        "smtp": { "host": "127.0.0.1", "port": 9, "security": "tls" },
    });
    let run = |key: &str| {
        let mut child = worker(&dir, true);
        let mut stdin = child.stdin.take().unwrap();
        let bootstrap = json!({ "bootstrap": { "db_key": key, "accounts": [account] } });
        writeln!(stdin, "{bootstrap}").unwrap();
        writeln!(
            stdin,
            "{}",
            json!({ "id": 1, "method": "account.list", "params": {} })
        )
        .unwrap();
        drop(stdin);
        output(child)
    };
    let first = run(&key);
    assert!(event(&first, "ready").is_some(), "{first:?}");
    // Not readable without the key.
    let header = std::fs::read(dir.join("meron.db")).unwrap();
    assert!(!header.starts_with(b"SQLite format 3"));
    let again = run(&key);
    assert_eq!(
        again.iter().find(|line| line["id"] == 1).unwrap()["result"]["accounts"][0]["id"],
        "u1"
    );
    let wrong = run(&"cd".repeat(32));
    assert!(event(&wrong, "core.fatal").is_some(), "{wrong:?}");
    assert!(event(&wrong, "ready").is_none());
    let _ = std::fs::remove_dir_all(dir);
}

/// A run of one worker on `dir`: the bootstrap, then `requests`, then close.
fn run_worker(dir: &Path, bootstrap: Value, requests: &[Value]) -> Vec<Value> {
    let mut child = worker(dir, true);
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({ "bootstrap": bootstrap })).unwrap();
    for request in requests {
        writeln!(stdin, "{request}").unwrap();
    }
    drop(stdin);
    output(child)
}

fn provided(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "email": format!("{id}@example.com"),
        "name": name,
        "imap": { "host": "127.0.0.1", "port": 9, "security": "tls" },
        "smtp": { "host": "127.0.0.1", "port": 9, "security": "tls" },
    })
}

fn listed(lines: &[Value]) -> Vec<Value> {
    let list = lines
        .iter()
        .find(|line| line["id"] == 99)
        .expect("account.list answered");
    list["result"]["accounts"].as_array().unwrap().clone()
}

#[test]
fn the_bootstrap_list_is_every_account_the_user_has() {
    let dir = std::env::temp_dir().join(format!("meron-worker-reconcile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let list = json!({ "id": 99, "method": "account.list", "params": {} });
    let both = run_worker(
        &dir,
        json!({ "accounts": [provided("u1", "One"), provided("u2", "Two")] }),
        std::slice::from_ref(&list),
    );
    assert_eq!(listed(&both).len(), 2);
    let one = run_worker(
        &dir,
        json!({ "accounts": [provided("u1", "One")] }),
        std::slice::from_ref(&list),
    );
    let ids: Vec<_> = listed(&one)
        .iter()
        .map(|account| account["id"].clone())
        .collect();
    assert_eq!(ids, vec![json!("u1")]);
    // No list: the stored accounts stay.
    let kept = run_worker(&dir, json!({}), &[list]);
    assert_eq!(listed(&kept).len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_user_named_account_keeps_its_names() {
    let dir = std::env::temp_dir().join(format!("meron-worker-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bootstrap = json!({ "accounts": [provided("u1", "Ada")] });
    let rename = json!({ "id": 1, "method": "account.setSenderName", "params": { "id": "u1", "name": "Ada L." } });
    run_worker(&dir, bootstrap.clone(), &[rename]);
    let list = json!({ "id": 99, "method": "account.list", "params": {} });
    let after = run_worker(&dir, bootstrap, &[list]);
    assert_eq!(listed(&after)[0]["sender_name"], "Ada L.", "{after:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_provided_account_sends_through_the_servers_smtp_only() {
    let dir = profile("alias-smtp");
    {
        let conn = store::open_at(dir.join("meron.db")).unwrap();
        let alias = store::Alias {
            email: "ada.alias@example.com".into(),
            smtp: Some(store::AliasSmtp {
                host: "smtp.example.net".into(),
                port: 465,
                security: "tls".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        store::set_account_aliases(&conn, ACCOUNT, &[alias]).unwrap();
        assert!(
            store::account_aliases(&conn, ACCOUNT).unwrap()[0]
                .smtp
                .is_some()
        );
    }
    let secure = dir.join("secure-media").join("gone");
    std::fs::create_dir_all(&secure).unwrap();
    let mut account = provided(ACCOUNT, "Ada");
    account["email"] = json!("ada@example.com");
    run_worker(&dir, json!({ "accounts": [account] }), &[]);
    let conn = store::open_at(dir.join("meron.db")).unwrap();
    let aliases = store::account_aliases(&conn, ACCOUNT).unwrap();
    assert_eq!(aliases.len(), 1);
    assert!(aliases[0].smtp.is_none());
    assert!(
        !secure.exists(),
        "decrypted attachments outlived the worker"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_worker_needs_paths_of_its_profile() {
    let dir = profile("paths");
    let child = Command::new(env!("CARGO_BIN_EXE_meron-core"))
        .env_clear()
        .env("HOME", &dir)
        .env("MERON_CORE_DB", dir.join("meron.db"))
        .env("MERON_MEDIA_DIR", dir.join("media"))
        .env("MERON_KEYRING", "off")
        .env("MERON_WORKER", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let lines = output(child);
    let fatal = event(&lines, "core.fatal").expect("core.fatal");
    assert!(
        fatal["detail"]["message"]
            .as_str()
            .unwrap()
            .contains("MERON_SECURE_MEDIA_DIR"),
        "{lines:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// What running `requests` on someone else's mailbox answers, by request id.
fn as_member(name: &str, permanent_delete: bool, requests: &[Value]) -> Vec<Value> {
    let dir = std::env::temp_dir().join(format!("meron-worker-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut shared = provided("team", "Team");
    shared["shared"] = json!({ "member": true, "permanent_delete": permanent_delete });
    let mut own = provided("own", "Ada");
    own["shared"] = json!({ "member": false, "permanent_delete": false });
    let lines = run_worker(&dir, json!({ "accounts": [shared, own] }), requests);
    let _ = std::fs::remove_dir_all(dir);
    lines
}

fn error_of(lines: &[Value], id: u64) -> String {
    let line = lines
        .iter()
        .find(|line| line["id"] == id)
        .unwrap_or_else(|| panic!("request {id} answered"));
    line["error"].to_string()
}

#[test]
fn a_member_leaves_the_mailbox_itself_to_its_owner() {
    let request = |id: u64, method: &str, params: Value| json!({ "id": id, "method": method, "params": params });
    let folder =
        |account: &str| json!({ "account_id": account, "folder_id": "Trash", "name": "Trash" });
    let requests = [
        request(1, "mail.folderCreate", folder("team")),
        request(2, "mail.folderDelete", folder("team")),
        request(3, "mail.folderRename", folder("team")),
        request(4, "mail.emptyFolder", folder("team")),
        request(
            5,
            "account.setAliases",
            json!({ "id": "team", "aliases": [] }),
        ),
        request(
            6,
            "account.setSaveSentCopy",
            json!({ "account_id": "team", "value": false }),
        ),
        // A mailbox named twice is not the user's own for one of the names.
        request(
            7,
            "account.setAliases",
            json!({ "id": "own", "account_id": "team", "aliases": [] }),
        ),
        // Naming none: it could be about any.
        request(8, "mail.folderCreate", json!({})),
        // Their own copy's settings, and their own mailbox.
        request(
            20,
            "account.setColor",
            json!({ "id": "team", "color": "#112233" }),
        ),
        request(
            21,
            "account.setMuted",
            json!({ "id": "team", "enabled": true }),
        ),
        request(
            22,
            "account.setAliases",
            json!({ "id": "own", "aliases": [] }),
        ),
        request(
            23,
            "account.setSaveSentCopy",
            json!({ "id": "own", "value": false }),
        ),
        // No client says who is a member.
        request(
            30,
            "app.prefsSet",
            json!({ "key": "shared_accounts", "value": {} }),
        ),
        request(99, "account.list", json!({})),
    ];
    let lines = as_member("member", false, &requests);
    for id in 1..=8 {
        let error = error_of(&lines, id);
        assert!(error.contains("Only the owner"), "request {id}: {error}");
    }
    for id in 20..=23 {
        assert_eq!(error_of(&lines, id), "null", "request {id}");
    }
    assert!(error_of(&lines, 30).contains("not available"));
    let accounts = listed(&lines);
    let team = accounts
        .iter()
        .find(|account| account["id"] == "team")
        .unwrap();
    assert_eq!(
        team["shared"],
        json!({ "member": true, "permanent_delete": false })
    );

    // Emptying is the member's too where the owner says so: it fails on the
    // server that isn't there, not on the check.
    let lines = as_member("member-deletes", true, &requests[..4]);
    assert!(error_of(&lines, 3).contains("Only the owner"));
    let error = error_of(&lines, 4);
    assert!(
        error != "null" && !error.contains("Only the owner"),
        "{error}"
    );
}
