//! Worker mode (`MERON_WORKER=1`): one user's core for a multi-user server,
//! started for a burst of that user's requests and stopped by closing stdin.
//!
//! A worker serves one user and exits, so the store, media and cache paths
//! still come from the environment the server starts it with. What must not
//! sit in the environment or on disk comes in the first line on stdin instead:
//!
//!   {"bootstrap":{"db_key":<64 hex chars, or null>,"secrets":{<account>:{"password":..}}}}
//!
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

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("MERON_WORKER").is_some_and(|value| value == "1"))
}

/// Why a worker refuses `req`, if it does: what the server manages itself
/// (adding, reconnecting and removing accounts, whose credentials it holds)
/// or doesn't offer (local folders, backups, IDLE watches, device sync).
pub(crate) fn refusal(req: &Request) -> Option<&'static str> {
    if !enabled() {
        return None;
    }
    let method = req.method.as_str();
    let refused = crate::sidecar::local::handles(req)
        || ["sync.", "watch.", "backup.", "store."]
            .iter()
            .any(|prefix| method.starts_with(prefix))
        || matches!(
            method,
            "account.connect"
                | "account.addRss"
                | "account.remove"
                | "account.addLocal"
                | "account.localBackup"
                | "account.localRestore"
        );
    refused.then_some("not available in a worker")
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
    #[serde(default)]
    secrets: HashMap<String, Secrets>,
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
    secrets: Mutex<HashMap<String, Secrets>>,
    reports: SecretReports,
}

impl EngineHost for WorkerHost {
    fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
        store::open_at_notifying(
            store::store_path(),
            self.db_key.as_deref(),
            announce_store_upgrade,
        )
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
    if !std::env::var_os("MERON_KEYRING").is_some_and(|value| value == "off") {
        return fatal(&out, "worker mode needs MERON_KEYRING=off").await;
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
    if drained.is_err() {
        eprintln!("meron-core: worker closed with requests still running");
    }
    forward.abort();
}

async fn fatal(out: &Writer, message: &str) {
    eprintln!("meron-core: {message}");
    emit(out, "core.fatal", json!({ "message": message })).await;
}
