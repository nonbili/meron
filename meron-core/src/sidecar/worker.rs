//! Worker mode (`MERON_WORKER=1`): one user's core for a multi-user server,
//! started for a burst of that user's requests and stopped by closing stdin.
//!
//! A worker serves one user and exits, so the store, media and cache paths
//! still come from the environment the server starts it with. What must not
//! sit in the environment or on disk comes in the first line on stdin instead:
//!
//!   {"bootstrap":{"db_key":<64 hex chars, or null>,
//!                 "accounts":[{"id":..,"email":..,"name":..,"username":..,
//!                              "imap":{"host":..,"port":993,"security":"tls",
//!                                      "cert_pin":..},
//!                              "smtp":{"host":..,"port":465,"security":"tls"}}],
//!                 "secrets":{<account>:{"password":..}},
//!                 "guard":{"trusted":[{"host":..,"port":993}]},
//!                 "any_host":false}}
//!
//! The server decides which mail accounts a user has: the worker writes the
//! `accounts` it is given into the store before loading them (`security` is
//! `tls`, `starttls` or `none`; `username`, when not the address, and a
//! certificate pin may be left out), removes stored ones the list leaves out,
//! and refuses to add or remove any itself. Names are set when an account is
//! created; after that they are the user's.
//! With a `guard`, the worker connects to servers other than the `trusted`
//! ones (the administrator's own) on public addresses only. With `any_host`,
//! the user's mailboxes may be on servers of theirs, so the worker shows them
//! a server's certificate to pin (`account.probeCert`) and the servers an
//! address suggests (`account.autodiscover`), reaching them as the guard
//! allows, HTTP lookups included.
//! The server keeps the credentials, not the worker: when the core changes one
//! (a refreshed OAuth token), the worker reports it as `worker.secrets`, for the
//! server to hand the next worker. Nothing runs in the background: no IDLE, body
//! prefetch, polls, device sync or scheduled sending. On closing stdin the worker
//! finishes the requests it was given, and the work they started, then exits.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use meron_core::engine::{Engine, EngineHost};
use meron_core::protocol::{Request, ready_event};
use meron_core::secrets::Secrets;
use meron_core::{imap, store};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use crate::{StdinLines, Writer, announce_store_upgrade, emit, serve};

/// How long a closing worker waits for the requests it was given.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(60);

/// Whether the user's mailboxes may be on servers of their choosing, as the
/// bootstrap says.
static ANY_HOST: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("MERON_WORKER").is_some_and(|value| value == "1"))
}

/// Why a worker refuses `req`, if it does: what the server manages itself
/// (adding, reconnecting and removing accounts, whose credentials it holds,
/// and where they connect) or doesn't offer (local folders, backups, IDLE
/// watches, device sync, the outbox, which needs a scheduler).
pub(crate) fn refusal(req: &Request) -> Option<&'static str> {
    if !enabled() {
        return None;
    }
    let method = req.method.as_str();
    let refused = crate::sidecar::local::handles(req)
        // A worker runs no scheduler: send-later mail would never go. Nor
        // does it reach the calendar, contact and task servers a user names.
        || [
            "sync.",
            "watch.",
            "backup.",
            "store.",
            "scheduled.",
            "caldav.",
            "carddav.",
            "googleTasks.",
            // Feeds, OpenPGP key lookups and OAuth reach hosts of the user's
            // choosing; a worker reaches only the servers the gateway names.
            "rss.",
            "pgp.",
            "oauth.",
        ]
            .iter()
            .any(|prefix| method.starts_with(prefix))
        || matches!(
            method,
            "account.connect"
                | "account.addRss"
                | "account.remove"
                // Where an account connects the server keeps with the account;
                // a user-set proxy or alias server would reach hosts of the
                // user's choosing from inside the server's network.
                | "account.setProxy"
                // A pin is the server's to keep, with the account's servers.
                | "account.setCertPin"
                | "account.setAliasSmtp"
                | "account.addLocal"
                | "account.localBackup"
                | "account.localRestore"
                // Files by path: a worker reads and writes none for a user.
                | "eml.read"
                | "messages.saveRaw"
                | "messages.saveRawBatch"
                | "messages.exportUids"
                | "calendar.previewImport"
                | "calendar.importIcs"
                | "calendar.exportIcs"
                // Other hosts, of the sender's or the app's choosing.
                | "avatar.resolve"
                | "changelog.fetch"
                // Rules go through mail.setRules, which checks them; a worker
                // watches no folder.
                | "rules.set"
                | "rules.create"
                | "rules.create_many"
                | "rules.update"
                | "mail.folderSetNotify"
                | "folders.setNotify"
                // The old compose commands, which take attachments by path
                // without asking whether the host reads local files.
                | "send"
                | "save_draft"
                | "discard_draft"
        )
        // A server's certificate, where mailboxes may be on servers of the
        // user's choosing, reached as the guard allows: through no proxy of
        // the request's (the app-wide one a worker can't set).
        // The servers an address suggests, only where they may be the user's:
        // autodiscovery fetches files and greets servers its domain names.
        || (method == "account.autodiscover" && !ANY_HOST.get().copied().unwrap_or(false))
        || (method == "account.probeCert"
            && !(ANY_HOST.get().copied().unwrap_or(false)
                && !matches!(
                    meron_core::proxy::ProxyChoice::from_json(&req.params["proxy"]),
                    meron_core::proxy::ProxyChoice::Custom(_)
                )))
        // Nor an alias's own SMTP server, set with the whole alias list.
        || (method == "account.setAliases" && aliases_name_a_server(&req.params))
        // Nor a setting the core acts on that has a setter of its own, which
        // checks it (a proxy of the user's choosing, rules that read bodies
        // or local folders, keyservers over plain HTTP), or that is the
        // core's own bookkeeping.
        || (method == "app.prefsSet"
            && req
                .params
                .get("key")
                .and_then(serde_json::Value::as_str)
                .is_some_and(guarded_setting));
    refused.then_some("not available in a worker")
}

/// Settings a worker's `app.prefsSet` may not write: the ones that only their
/// own commands, which check them, or the core itself write.
fn guarded_setting(key: &str) -> bool {
    key == meron_core::proxy::SETTING_KEY
        || matches!(
            key,
            "rules" | "sync_scope" | "forwarding_device" | "files_backfill"
        )
        || key.starts_with("openpgp_")
}

/// Whether an `account.setAliases` list gives any alias an SMTP server of its
/// own, which `account.setAliasSmtp` would refuse.
fn aliases_name_a_server(params: &serde_json::Value) -> bool {
    params
        .get("aliases")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|aliases| {
            aliases
                .iter()
                .any(|alias| alias.get("smtp").is_some_and(|smtp| !smtp.is_null()))
        })
}

#[derive(Deserialize)]
struct BootstrapLine {
    bootstrap: Bootstrap,
}

#[derive(Deserialize)]
struct Bootstrap {
    /// The raw SQLCipher key of this user's store; none for a plaintext store.
    #[serde(default)]
    db_key: Option<String>,
    /// When given, every mail account the user has: stored ones not listed
    /// are removed with their mail. Omitted, the stored accounts stay as they are.
    #[serde(default)]
    accounts: Option<Vec<ProvidedAccount>>,
    #[serde(default)]
    secrets: HashMap<String, Secrets>,
    /// Where the worker may connect, if the server limits it.
    #[serde(default)]
    guard: Option<Guard>,
    #[serde(default)]
    any_host: bool,
}

#[derive(Deserialize)]
struct Guard {
    /// The servers reached wherever they are.
    #[serde(default)]
    trusted: Vec<TrustedServer>,
}

#[derive(Deserialize)]
struct TrustedServer {
    host: String,
    port: u16,
}

/// A mail account as the server provides it.
#[derive(Deserialize)]
struct ProvidedAccount {
    id: String,
    email: String,
    #[serde(default)]
    name: String,
    /// Who the mailbox signs in as, when not its address.
    #[serde(default)]
    username: Option<String>,
    imap: Endpoint,
    smtp: Endpoint,
}

#[derive(Deserialize)]
struct Endpoint {
    host: String,
    port: u16,
    security: Security,
    /// A certificate the user accepted for the server.
    #[serde(default)]
    cert_pin: Option<String>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Security {
    Tls,
    Starttls,
    None,
}

impl Security {
    /// Implicit TLS and STARTTLS, as `Creds` keeps them.
    fn flags(self) -> (bool, bool) {
        match self {
            Security::Tls => (true, false),
            Security::Starttls => (false, true),
            Security::None => (false, false),
        }
    }
}

impl ProvidedAccount {
    fn write(&self, conn: &rusqlite::Connection) -> anyhow::Result<()> {
        use rusqlite::OptionalExtension;
        // The server names a new account; renaming it, or the name mail goes
        // out under, is then the user's to do.
        let (display_name, sender_name) = conn
            .query_row(
                "SELECT display_name, sender_name FROM accounts WHERE id = ?1",
                [&self.id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    ))
                },
            )
            .optional()?
            .unwrap_or_else(|| (self.name.clone(), self.name.clone()));
        let meta = store::AccountMeta {
            engine: "mail".into(),
            provider: "imap".into(),
            email: self.email.clone(),
            display_name,
            avatar_url: String::new(),
            sender_name,
        };
        let (tls, starttls) = self.imap.security.flags();
        let (smtp_tls, smtp_starttls) = self.smtp.security.flags();
        let creds = imap::Creds {
            host: self.imap.host.clone(),
            port: self.imap.port,
            user: self
                .username
                .clone()
                .filter(|user| !user.is_empty())
                .unwrap_or_else(|| self.email.clone()),
            password: String::new(),
            tls,
            starttls,
            smtp_host: self.smtp.host.clone(),
            smtp_port: self.smtp.port,
            smtp_tls,
            smtp_starttls,
            auth_type: "password".into(),
            access_token: None,
            refresh_token: None,
            token_expires_at: 0,
            oauth_client_id: String::new(),
            oauth_client_secret: String::new(),
            oauth_token_url: String::new(),
            oauth_scope: String::new(),
            proxy: Default::default(),
            cert_pin: self.imap.cert_pin.clone().filter(|pin| !pin.is_empty()),
            smtp_cert_pin: self.smtp.cert_pin.clone().filter(|pin| !pin.is_empty()),
            rejected_grant: None,
        };
        store::upsert_account(conn, &self.id, &meta, &creds)
    }
}

/// Make the store's mail accounts the ones the server provides: write each, and
/// remove the rest with their mail and media, decrypted attachments included.
fn provide_accounts(
    conn: &rusqlite::Connection,
    accounts: &[ProvidedAccount],
) -> anyhow::Result<()> {
    let stored: Vec<String> = conn
        .prepare("SELECT id FROM accounts WHERE engine = 'mail'")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for id in stored {
        if !accounts.iter().any(|account| account.id == id) {
            store::delete_account(conn, &id)?;
            meron_core::parse::remove_account_media(&meron_core::parse::media_root(), &id);
            meron_core::parse::remove_account_media(&meron_core::parse::secure_media_root(), &id);
        }
    }
    for account in accounts {
        account.write(conn)?;
        // Mail leaves through the server's SMTP only: an alias given its own
        // server before the account was provided loses it.
        for alias in store::account_aliases(conn, &account.id)? {
            if alias.smtp.is_some() {
                store::set_alias_smtp(conn, &account.id, &alias.email, None)?;
            }
        }
    }
    Ok(())
}

/// Credentials the core changed, on their way to the server. Counted so a
/// closing worker can wait until each has been written.
struct SecretReports {
    send: mpsc::UnboundedSender<Value>,
    pending: Arc<AtomicUsize>,
}

impl SecretReports {
    fn report(&self, account: &str, secrets: Option<&Secrets>) {
        self.pending.fetch_add(1, Ordering::SeqCst);
        let detail = json!({ "account": account, "secrets": secrets });
        if self.send.send(detail).is_err() {
            self.pending.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// The engine's host in a worker: the store at `MERON_CORE_DB` under the key
/// the server sent, and the credentials it sent, held in memory only.
struct WorkerHost {
    db_key: Option<String>,
    accounts: Option<Vec<ProvidedAccount>>,
    secrets: Mutex<HashMap<String, Secrets>>,
    reports: SecretReports,
}

impl EngineHost for WorkerHost {
    fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
        let conn = store::open_at_notifying(
            store::store_path(),
            self.db_key.as_deref(),
            announce_store_upgrade,
        )?;
        if let Some(accounts) = &self.accounts {
            provide_accounts(&conn, accounts)?;
        }
        Ok(conn)
    }

    fn apply_secret(&self, _conn: &rusqlite::Connection, account: &str, creds: &mut imap::Creds) {
        if let Some(secrets) = self.secrets.lock().unwrap().get(account) {
            secrets.apply_to(creds);
        }
    }

    fn store_secret(
        &self,
        _conn: &rusqlite::Connection,
        account: &str,
        secrets: &Secrets,
    ) -> anyhow::Result<()> {
        self.secrets
            .lock()
            .unwrap()
            .insert(account.to_string(), secrets.clone());
        self.reports.report(account, Some(secrets));
        Ok(())
    }

    fn load_secret(&self, _conn: &rusqlite::Connection, account: &str) -> Secrets {
        self.secrets
            .lock()
            .unwrap()
            .get(account)
            .cloned()
            .unwrap_or_default()
    }

    fn delete_secret(&self, _conn: &rusqlite::Connection, account: &str) -> anyhow::Result<()> {
        self.secrets.lock().unwrap().remove(account);
        self.reports.report(account, None);
        Ok(())
    }
}

pub(crate) async fn run(out: Writer) {
    let mut lines: StdinLines = BufReader::new(tokio::io::stdin()).lines();
    // Credentials live in the server and in this process's memory only: no OS
    // keychain, and no key file beside the store.
    if std::env::var_os("MERON_KEYRING").is_none_or(|value| value != "off") {
        return fatal(&out, "worker mode needs MERON_KEYRING=off").await;
    }
    // Each path the profile's own: the fallbacks are per OS user, shared by
    // every profile's workers, and a worker empties its decrypted attachments.
    for name in ["MERON_CORE_DB", "MERON_MEDIA_DIR", "MERON_SECURE_MEDIA_DIR"] {
        // `var`, as the paths' readers take them: a value that isn't UTF-8
        // would leave them on the fallback.
        if std::env::var(name).is_ok_and(|value| !value.is_empty()) {
            continue;
        }
        return fatal(&out, &format!("worker mode needs {name}")).await;
    }
    let bootstrap = match lines.next_line().await {
        Ok(Some(line)) => match serde_json::from_str::<BootstrapLine>(&line) {
            Ok(line) => line.bootstrap,
            // Only where and what kind: the line holds credentials, and serde
            // quotes the values it can't read.
            Err(e) => {
                let message = format!(
                    "bad bootstrap: {:?} error at line {} column {}",
                    e.classify(),
                    e.line(),
                    e.column()
                );
                return fatal(&out, &message).await;
            }
        },
        // The server went away before starting this worker.
        _ => return,
    };

    if let Some(guard) = &bootstrap.guard {
        meron_core::net_guard::install(meron_core::net_guard::NetGuard {
            trusted: guard
                .trusted
                .iter()
                .map(|server| {
                    (
                        server.host.trim_end_matches('.').to_ascii_lowercase(),
                        server.port,
                    )
                })
                .collect(),
        });
    }
    let _ = ANY_HOST.set(bootstrap.any_host);

    // Decrypted attachments last as long as the worker: the server runs one
    // worker per profile at a time, so none other shows them.
    clear_decrypted_attachments();

    let (send, mut receive) = mpsc::unbounded_channel::<Value>();
    let pending = Arc::new(AtomicUsize::new(0));
    let forward = {
        let out = out.clone();
        let pending = pending.clone();
        tokio::spawn(async move {
            while let Some(detail) = receive.recv().await {
                emit(&out, "worker.secrets", detail).await;
                pending.fetch_sub(1, Ordering::SeqCst);
            }
        })
    };
    let host = WorkerHost {
        db_key: bootstrap.db_key,
        accounts: bootstrap.accounts,
        secrets: Mutex::new(bootstrap.secrets),
        reports: SecretReports {
            send,
            pending: pending.clone(),
        },
    };
    // A store from a newer Meron fails here too: upgrading one is the
    // server's job, never a prompt in a worker.
    let engine = match Engine::new(Box::new(host)) {
        Ok(engine) => Arc::new(engine),
        Err(e) => return fatal(&out, &format!("store init: {e:#}")).await,
    };
    // Headers only: a body is fetched when its message is opened.
    engine.prefetch_bodies.store(false, Ordering::Relaxed);
    {
        let writer = out.clone();
        let _ = engine.rule_progress.set(Arc::new(move |account, folder| {
            let writer = writer.clone();
            let detail = json!({ "account": account, "folder": folder });
            tokio::spawn(async move { emit(&writer, "mail.synced", detail).await });
        }));
    }

    emit(&out, "ready", ready_event()).await;
    let mut tasks = serve(&engine, &out, &mut lines, Default::default()).await;
    // Requests hand work to tasks of their own and answer before it is done (a
    // sync, filing a sent message's copy), so wait for every task, not just
    // the requests: all that is left alive at the end is the forwarder of
    // credential reports, which stops once none is pending.
    let metrics = tokio::runtime::Handle::current().metrics();
    let drained = tokio::time::timeout(DRAIN_TIMEOUT, async {
        while tasks.join_next().await.is_some() {}
        while metrics.num_alive_tasks() > 1 || pending.load(Ordering::SeqCst) > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    forward.abort();
    clear_decrypted_attachments();
    if drained.is_err() {
        // Exit now, before a request still running writes another decrypted
        // attachment.
        meron_core::elog!("meron-core: worker closed with requests still running");
        std::process::exit(1);
    }
}

fn clear_decrypted_attachments() {
    if let Err(e) = meron_core::parse::reset_secure_media() {
        meron_core::elog!("meron-core: can't clear decrypted attachments: {e}");
    }
}

async fn fatal(out: &Writer, message: &str) {
    meron_core::elog!("meron-core: {message}");
    emit(out, "core.fatal", json!({ "message": message })).await;
}

#[cfg(test)]
mod tests {
    use super::{aliases_name_a_server, guarded_setting};
    use serde_json::json;

    #[test]
    fn an_alias_list_naming_a_server_is_told_apart() {
        assert!(!aliases_name_a_server(&json!({ "aliases": [] })));
        assert!(!aliases_name_a_server(&json!({
            "aliases": [{ "email": "me@example.com", "smtp": null }, { "email": "you@example.com" }]
        })));
        assert!(aliases_name_a_server(&json!({
            "aliases": [{ "email": "me@example.com", "smtp": { "host": "10.0.0.1", "port": 25 } }]
        })));
    }

    #[test]
    fn settings_with_setters_of_their_own_are_guarded() {
        for key in [
            "proxy",
            "rules",
            "openpgp_key_sources",
            "sync_scope",
            "forwarding_device",
        ] {
            assert!(guarded_setting(key), "{key}");
        }
        for key in [
            "theme",
            "custom_views",
            "remote_image_senders",
            "tasks_enabled",
        ] {
            assert!(!guarded_setting(key), "{key}");
        }
    }
}
