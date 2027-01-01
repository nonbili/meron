//! Shared mail Engine: per-account IMAP session pool, OAuth token refresh, and
//! the sync/search/fetch operations used by both the desktop sidecar and the
//! mobile FFI host. Platform differences (where the SQLite DB lives, where
//! per-account secrets are stored) are injected via the [`EngineHost`] trait.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Duration;
use tokio::sync::{Mutex, Notify};

use crate::{imap, secrets, store};

mod append;
mod background_sync;
pub mod connection_slots;
mod flag_writes;
mod folders;
mod older;
mod outgoing;
mod prefetch;
#[cfg(test)]
pub(crate) use prefetch::transfer_clock_tests::slow_fetch_engine;
mod read;
mod rules;
pub mod scheduled;
mod search;
mod sync;
mod transfers;

pub use append::*;
pub use background_sync::{BackgroundSyncCancelled, BackgroundSyncTimedOut, retry_background_sync};
pub use folders::*;
pub use older::{OlderMail, fetch_older};
pub use outgoing::{
    CredsCheck, DRAFT_FORWARDS_HEADER, DraftForwards, SendTransport, SentMessage, discard_draft,
    draft_forwards, draft_message, save_draft, save_draft_keeping_attachments, send_message,
    send_message_checked, set_alias_smtp, transport_creds,
};
pub use prefetch::*;
pub use read::*;
pub use rules::*;
pub use search::*;
pub use sync::*;
pub use transfers::*;

pub use crate::oauth::{GOOGLE_TOKEN_URL, OUTLOOK_SCOPES, OUTLOOK_TOKEN_URL};

#[derive(Clone, Default)]
pub struct OAuthDefaults {
    pub google_client_id: String,
    pub google_client_secret: String,
    pub google_token_url: String,
}

static OAUTH_DEFAULTS: LazyLock<RwLock<OAuthDefaults>> =
    LazyLock::new(|| RwLock::new(OAuthDefaults::default()));

pub fn set_oauth_defaults(defaults: OAuthDefaults) {
    if let Ok(mut current) = OAUTH_DEFAULTS.write() {
        *current = defaults;
    }
}

fn oauth_defaults() -> OAuthDefaults {
    OAUTH_DEFAULTS
        .read()
        .map(|defaults| defaults.clone())
        .unwrap_or_default()
}

/// The app's own OAuth client for a provider ("gmail" or "outlook"), for
/// signing in. Outlook always uses Meron's built-in Microsoft client. Google
/// uses the configured defaults (which `meron-core`'s binary always sets),
/// falling back to `MERON_GOOGLE_*` only for library users that set none.
pub fn default_oauth_client(provider: &str) -> crate::oauth::Client {
    let defaults = oauth_defaults();
    let or_env = |value: &str, name: &str| match value.trim() {
        "" => std::env::var(name).unwrap_or_default().trim().to_string(),
        value => value.to_string(),
    };
    match provider {
        "outlook" => crate::oauth::Client {
            provider: "outlook".to_string(),
            client_id: crate::app::oauth_clients::microsoft_client_id(),
            ..Default::default()
        },
        _ => crate::oauth::Client {
            provider: if matches!(
                provider,
                crate::oauth::GOOGLE_CALENDAR_PROVIDER
                    | crate::oauth::GOOGLE_CONTACTS_PROVIDER
                    | crate::oauth::GOOGLE_TASKS_PROVIDER
            ) {
                provider.to_string()
            } else {
                "gmail".to_string()
            },
            client_id: or_env(&defaults.google_client_id, "MERON_GOOGLE_CLIENT_ID"),
            client_secret: or_env(&defaults.google_client_secret, "MERON_GOOGLE_CLIENT_SECRET"),
            token_url: defaults.google_token_url.trim().to_string(),
            ..Default::default()
        },
    }
}

/// Tells a host of a rule's forward, awaited so that it knows in time
/// ([`Engine::rule_forwarding`]).
pub type RuleForwarding = Arc<
    dyn Fn(bool) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync,
>;

/// Engine state: per-account credentials plus the on-disk store.
/// Reads serve from SQLite; syncs reconnect to IMAP and refresh stored rows.
pub struct Engine {
    pub accounts: Arc<Mutex<HashMap<String, imap::Creds>>>,
    pub db: Arc<std::sync::Mutex<rusqlite::Connection>>,
    scheduled_draft_cleanup: Mutex<()>,
    /// Accounts with a live IDLE task, to avoid spawning duplicates.
    /// Keyed by `account\nfolder` because IMAP IDLE watches one selected mailbox
    /// per connection. The value tells a watch from one started later for the
    /// same folder, which may be while the first is still finishing a sync.
    pub watched: std::sync::Mutex<HashMap<String, u64>>,
    /// In-flight background sync keys, to dedupe concurrent refreshes.
    pub syncing: std::sync::Mutex<HashSet<String>>,
    /// Sync keys asked for again while their sync ran: it may have read the
    /// folder before what the asker came for arrived, so it runs once more.
    pub sync_again: std::sync::Mutex<HashSet<String>>,
    /// Per-thread set of referenced-but-missing message-ids we've already tried
    /// to fetch this session, keyed by `account|thread_key`. A negative cache:
    /// most gaps are permanent (ancestors that were never delivered to this
    /// mailbox, e.g. GitHub notification threads), so without this every thread
    /// open would re-open an IMAP connection to re-search for them. Cleared on
    /// restart, which lets a genuinely-late ancestor be retried.
    pub gap_attempts: std::sync::Mutex<HashMap<String, HashSet<String>>>,
    /// When each account's access token was last renewed ahead of its expiry
    /// because the server refused it (see [`Engine::connect`]).
    early_renewals: std::sync::Mutex<HashMap<String, std::time::Instant>>,
    /// One gate per account, held for the whole of an OAuth token refresh so
    /// each account's token is renewed by one request at a time, while
    /// `accounts` stays free for everything else (see [`Engine::refresh_creds`]).
    refresh_gates: Arc<std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    /// Messages with an in-flight background body fetch, keyed by
    /// [`message_key`], so re-reads cannot duplicate a download while other
    /// pages and new messages in the thread remain independently fetchable.
    pub body_fetches: std::sync::Mutex<HashSet<String>>,
    /// Uncached-body background failures and when each happened, consumed by
    /// the next read so its UI can show an error without starting an automatic
    /// fetch/notification loop. Only answers for [`BODY_FAILURE_TTL`]: an old
    /// failure says nothing about the connection now.
    pub body_fetch_failures: std::sync::Mutex<HashMap<String, (String, std::time::Instant)>>,
    /// Pulsed when a background body fetch ends, so a read waiting on one of
    /// its messages looks at the cache again.
    pub body_fetch_done: Notify,
    /// Messages ([`message_key`]) whose attachment files are not to be
    /// fetched again yet. `None`: a download arrived and the files were still
    /// missing, or a successful FETCH omitted the UID (expunged). Another
    /// download is not known to help, and an open thread would
    /// otherwise refetch, notify and re-read without end. `Some(until)`: the
    /// download itself failed, so readers stop waiting on it until then.
    /// Cleared for a message once its files are on disk.
    pub media_recovery_hold: std::sync::Mutex<HashMap<String, Option<std::time::Instant>>>,
    /// The reactions sent this run, by account and the Message-ID they answer:
    /// the store learns of one only when its Sent copy is read.
    pub sent_reactions: std::sync::Mutex<HashMap<(String, String), HashSet<String>>>,
    /// Messages reactions are about to be sent to, by id, and when each was
    /// read (see [`crate::reaction::prepare`]).
    pub reaction_targets:
        std::sync::Mutex<HashMap<String, (std::time::Instant, Arc<crate::reaction::Target>)>>,
    /// Messages ([`message_key`]) the prefetcher leaves to the on-demand
    /// reader for the rest of this run: each failed to download, then failed
    /// again straight after other mail had come down on the same connection.
    pub prefetch_skipped: std::sync::Mutex<HashSet<String>>,
    /// Tags a mailbox turned down this run, as `account\nfolder\ntag`, so they
    /// stay local without a pointless SELECT on every sync. Per tag: a mailbox
    /// may keep a fixed set of keywords and still refuse new ones. Cleared on
    /// restart, which lets a server that gained support be asked again.
    pub refused_tags: std::sync::Mutex<HashSet<String>>,
    /// One tag push at a time per account. A push works from a snapshot, so an
    /// overlapping one could settle a newer edit while an older write is still
    /// on its way to the server.
    pub tag_pushes: std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Accounts with a spawned tag push still waiting for its turn. It will
    /// read all that is pending then, so no other needs to wait with it.
    pub tag_push_waiting: std::sync::Mutex<HashSet<String>>,
    /// Accounts with a worker going through queued rule actions.
    pub rule_workers: std::sync::Mutex<std::collections::HashSet<String>>,
    /// When each folder's delayed rules next come due, keyed by account and
    /// folder: a timer waits for that time, so they act without a sync.
    pub rule_timers: std::sync::Mutex<HashMap<String, i64>>,
    /// One send at a time of each queued rule forward, keyed by account,
    /// folder, UID and run. The send itself runs detached (see
    /// `forward_rule_mail`), so a retry waits here for one still in flight
    /// instead of sending the message a second time.
    /// Each entry counts the slots holding or waiting on its lock.
    pub rule_forwards: std::sync::Mutex<HashMap<String, (Arc<Mutex<()>>, usize)>>,
    /// Hears the account and folder when rules changed mail with no sync around
    /// to say so. Set once by the host, which knows how to tell its clients.
    pub rule_progress: std::sync::OnceLock<Arc<dyn Fn(&str, &str) + Send + Sync>>,
    /// Hears a rule's forward begin (true), before anything of it is sent, and
    /// end (false), once it is struck off the queue and filed: stopped between
    /// the two, it could go out again. Set once by a host that stops cores.
    pub rule_forwarding: std::sync::OnceLock<RuleForwarding>,
    /// Whether syncs warm message bodies in the background. A multi-user
    /// server's worker keeps headers only and fetches a body when it is opened.
    pub prefetch_bodies: std::sync::atomic::AtomicBool,
    /// Receives sync.applied once the local caches have been refreshed.
    pub sync_applied: std::sync::OnceLock<crate::sync::AppliedCallback>,
    pub sync_service: std::sync::OnceLock<crate::sync::SyncService>,
    /// The chat accounts, on hosts that run them.
    pub chats: std::sync::OnceLock<Arc<crate::chat::service::Chats>>,
    /// Keep an archive destination in place through the server half of a move.
    pub archive_transfers: ArchiveTransfers,
    /// Pulsed when an account is paused so live IDLE watchers wake and re-check
    /// their paused state (and stop) instead of blocking up to the IDLE timeout.
    pub pause_signal: Notify,
    /// Pulsed on OS resume (`system.resumed`) so IDLE watchers abandon sockets
    /// that died during suspend and reconnect, instead of blocking up to the
    /// IDLE timeout / TCP keepalive while no new mail is pushed.
    pub resume_signal: Notify,
    /// Warm, authenticated IMAP sessions reused by the request path so each
    /// thread open / search / sync doesn't pay a fresh TLS + LOGIN/XOAUTH2
    /// handshake. Keyed by account; per-account `Vec` is a LIFO free-list
    /// (reuse the hottest session first). IDLE watcher connections are *not*
    /// pooled — they have a different, long-lived lifecycle. See `with_session`.
    pub pool: std::sync::Mutex<HashMap<String, Vec<Pooled<imap::Session>>>>,
    /// Serialize fresh connection setup per account. Without this, startup's
    /// folder, inbox, companion and body tasks can all observe an empty pool and
    /// perform concurrent TLS and authentication handshakes. The lock covers the
    /// handshake only and is dropped before the caller's IMAP operation runs, so
    /// a long prefetch cannot block interactive work behind it — and the wait
    /// for the lock is itself bounded (see `connect_coordination_timeout`), so
    /// the worst an interactive fresh connect pays is that bound.
    connect_locks: std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Caps the connections of each account.
    pub connection_slots: connection_slots::ConnectionSlots,
    /// Platform integration: opens the SQLite store and loads/stores per-account
    /// secrets (OS keychain on desktop, the keyed DB on mobile).
    pub host: Arc<dyn EngineHost>,
    /// CalDAV credentials cached for this run, including when the host has no keychain.
    pub(crate) dav_credentials:
        std::sync::Mutex<HashMap<String, crate::caldav::service::Credentials>>,
    /// CalDAV accounts with a sync in flight, so overlapping triggers (a
    /// timer, an edit, a manual refresh) run one at a time.
    pub dav_syncing: std::sync::Mutex<HashSet<String>>,
    /// Flag changes made here, so a sync that read the server before one of
    /// them landed keeps it (see [`flag_writes`]).
    pub local_flag_writes: flag_writes::LocalFlagWrites,
    /// The mail each folder has on the server and not here, by account and
    /// folder.
    pub older_mail: std::sync::Mutex<HashMap<(String, String), OlderMail>>,
    pub(crate) carddav_operation: std::sync::Mutex<()>,
    pub(crate) carddav_secrets: std::sync::Mutex<HashMap<String, secrets::Secrets>>,
    pub(crate) google_tasks_operation: std::sync::Mutex<()>,
    /// Google grants shared by Calendar, Contacts and Tasks, cached for this run.
    pub(crate) google_grants: std::sync::Mutex<crate::google_grant::Grants>,
    /// Google connects in flight, by grant: their grant is not released.
    pub(crate) google_connecting: std::sync::Mutex<HashMap<String, Vec<&'static str>>>,
}

/// Platform hooks the [`Engine`] needs but that differ between the desktop
/// sidecar and the mobile FFI host: where the SQLite store lives and how
/// per-account secrets are persisted.
pub trait EngineHost: Send + Sync {
    /// Open the engine's SQLite connection (path and cipher key are host-chosen).
    fn open_db(&self) -> anyhow::Result<rusqlite::Connection>;
    /// Apply the account's stored secret onto `creds` (keychain on desktop, keyed
    /// DB on mobile). `conn` is the engine's open store, for hosts that read or
    /// migrate secrets there.
    fn apply_secret(&self, conn: &rusqlite::Connection, account: &str, creds: &mut imap::Creds);
    /// Whether the host stores secrets in the OS keychain.
    fn uses_keychain(&self) -> bool {
        false
    }
    /// Persist a refreshed secret after an OAuth token refresh.
    fn store_secret(
        &self,
        conn: &rusqlite::Connection,
        account: &str,
        secrets: &secrets::Secrets,
    ) -> anyhow::Result<()>;
    /// The stored secret of an account that is not a mail account (a CalDAV
    /// one), from the same place mail secrets live.
    fn load_secret(&self, _conn: &rusqlite::Connection, _account: &str) -> secrets::Secrets {
        secrets::Secrets::default()
    }
    /// Read a secret for device sync, distinguishing an unavailable backend
    /// from an account with no password.
    fn load_sync_secret(
        &self,
        conn: &rusqlite::Connection,
        account: &str,
    ) -> anyhow::Result<secrets::Secrets> {
        Ok(self.load_secret(conn, account))
    }
    /// Keychain-only access for device sync. These calls run outside the DB lock.
    fn load_keychain_secret(&self, _account: &str) -> anyhow::Result<secrets::Secrets> {
        anyhow::bail!("host has no keychain")
    }
    /// Replace a keychain entry only if it still matches the captured value.
    fn replace_keychain_secret(
        &self,
        _account: &str,
        _expected: &secrets::Secrets,
        _replacement: &secrets::Secrets,
    ) -> anyhow::Result<bool> {
        anyhow::bail!("host has no keychain")
    }
    /// Where attachment files go: the bridge's own directory on mobile.
    fn media_root(&self) -> std::path::PathBuf {
        crate::parse::media_root()
    }
    /// Whether there are local folders, without opening (or creating) them.
    fn has_local_folders(&self, main: &Engine) -> anyhow::Result<bool> {
        store::has_local_account(&main.db.lock().unwrap())
    }
    /// The desktop archive used by manual and rule-driven local transfers.
    fn local_archive(&self, _main: &Engine) -> anyhow::Result<Arc<Engine>> {
        anyhow::bail!("Local folders are unavailable on this device")
    }
    /// Forget an account's stored secret.
    fn delete_secret(&self, conn: &rusqlite::Connection, account: &str) -> anyhow::Result<()> {
        self.store_secret(conn, account, &secrets::Secrets::default())
    }
}

/// One idle, reusable session plus when it was last returned to the pool, so
/// stale connections (silently dropped by the server) can be evicted on acquire
/// instead of failing an operation. Generic over the session type so the
/// free-list policy ([`pool_take`]/[`pool_return`]) is unit-testable without a
/// live IMAP `Session`.
pub struct Pooled<S> {
    pub session: S,
    pub last_used: std::time::Instant,
}

/// Pop the hottest still-fresh session for `account`, discarding any idle longer
/// than `max_idle`. Pure (caller supplies `now`) so it can be tested directly.
pub fn pool_take<S>(
    map: &mut HashMap<String, Vec<Pooled<S>>>,
    account: &str,
    now: std::time::Instant,
    max_idle: Duration,
) -> Option<S> {
    let list = map.get_mut(account)?;
    while let Some(p) = list.pop() {
        if now.saturating_duration_since(p.last_used) < max_idle {
            return Some(p.session);
        }
        // else: too old to trust — drop it and try the next.
    }
    None
}

/// Trace connection-pool decisions when `MERON_POOL_DEBUG` is set. Off by
/// default so production runs stay quiet. Routes through the logger so the trace
/// is visible on mobile (os_log / Logcat), not just desktop stderr.
pub fn pool_debug(account: &str, what: &str) {
    if std::env::var_os("MERON_POOL_DEBUG").is_some() {
        crate::mlog!(
            crate::log::Level::Debug,
            "engine.pool",
            "{what} account={account}"
        );
    }
}

/// Whether `err` is core's "this account must sign in again" failure, from any
/// of the paths that refuse to use missing or rejected credentials. Hosts get
/// it as an `account.needsReconnect` event; see [`needs_reconnect_event`].
pub fn is_needs_reconnect_error(err: &anyhow::Error) -> bool {
    format!("{err:#}").contains("account needs reconnect")
}

/// The event that tells a host `account` has to be reconnected, when `err` is
/// that failure. Carries the account id itself so hosts never have to recover
/// it from the message text.
pub fn needs_reconnect_event(
    account: &str,
    err: &anyhow::Error,
) -> Option<(&'static str, serde_json::Value)> {
    is_needs_reconnect_error(err).then(|| {
        (
            "account.needsReconnect",
            serde_json::json!({ "account": account }),
        )
    })
}

/// Run `work` on the store behind `db` from async code: on the blocking pool,
/// so neither SQLite nor a wait for its mutex holds up a runtime worker.
pub async fn run_db<T: Send + 'static>(
    db: &Arc<std::sync::Mutex<rusqlite::Connection>>,
    operation: &'static str,
    work: impl FnOnce(&mut rusqlite::Connection) -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    let db = db.clone();
    tokio::task::spawn_blocking(move || {
        let mut guard = crate::log::timed_db_lock(&db, operation);
        work(&mut guard)
    })
    .await?
}

pub fn creds_have_required_secret(creds: &imap::Creds) -> bool {
    // A secret the provider has refused is as good as none.
    if creds.auth_rejected() {
        return false;
    }
    if creds.is_oauth() {
        creds
            .refresh_token
            .as_deref()
            .is_some_and(|s| !s.is_empty())
            || creds.access_token.as_deref().is_some_and(|s| !s.is_empty())
    } else {
        !creds.password.is_empty()
    }
}

/// Return a session to `account`'s free-list, or drop it if already at
/// `max_pooled` (the transient-overflow case). Pure for testability.
pub fn pool_return<S>(
    map: &mut HashMap<String, Vec<Pooled<S>>>,
    account: &str,
    session: S,
    now: std::time::Instant,
    max_pooled: usize,
) {
    let list = map.entry(account.to_string()).or_default();
    if list.len() < max_pooled {
        list.push(Pooled {
            session,
            last_used: now,
        });
    }
    // else: drop `session` (closes the socket) instead of pooling it.
}

/// Max warm sessions kept per account; extra concurrent requests open a
/// transient connection that is closed (dropped) after use rather than pooled.
pub const MAX_POOLED: usize = 3;

/// Drop a pooled session rather than reuse it once it's been idle this long.
/// Comfortably under typical server idle timeouts (Gmail ~30 min), so a reused
/// session is almost always still alive.
pub const MAX_IDLE: Duration = Duration::from_secs(120);

/// Cap on a single command run against a *pooled* session in a retryable
/// (read-only) op. A pooled connection the server or a NAT silently dropped
/// doesn't error — it hangs until TCP keepalive gives up (60s+), well past the
/// desktop bridge's 30s call timeout, so the user sees a dead UI. Failing the
/// reuse attempt at 10s leaves room for the stale-retry fresh connection to
/// still answer within the bridge budget. Write ops are exempt: cutting off a
/// slow but progressing APPEND/SEND mid-command is worse than waiting.
pub const POOLED_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a pooled session gets to answer the NOOP that precedes a transfer.
/// A live server answers in a round trip; a socket that died over a sleep or a
/// network change says nothing, and every second spent finding that out comes
/// off the download's budget.
const TRANSFER_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a recorded body download failure stands in for a new attempt.
/// Long enough for the re-read its notification triggers; short enough that
/// reconnecting or retrying by hand reaches the server again.
const BODY_FAILURE_TTL: Duration = Duration::from_secs(60);

/// How often one account may have its access token renewed ahead of expiry.
const EARLY_RENEWAL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(600);

impl Engine {
    /// Note that a background fetch could not deliver `key`'s body.
    pub(crate) fn record_body_failure(&self, key: String, error: String) {
        let now = std::time::Instant::now();
        let mut failures = self.body_fetch_failures.lock().unwrap();
        failures.retain(|_, (_, at)| now.duration_since(*at) < BODY_FAILURE_TTL);
        failures.insert(key, (error, now));
    }

    /// The recent failure recorded for `key`, if any. Taking it is what lets
    /// the read after this one try the server again.
    pub(crate) fn take_body_failure(&self, key: &str) -> Option<String> {
        let (error, at) = self.body_fetch_failures.lock().unwrap().remove(key)?;
        (at.elapsed() < BODY_FAILURE_TTL).then_some(error)
    }
}

/// The key the engine's per-message bookkeeping files a message under.
pub(crate) fn message_key(account: &str, folder: &str, uid: u32) -> String {
    format!("{}{uid}", folder_key_prefix(account, folder))
}

/// What every [`message_key`] of one folder starts with.
pub(crate) fn folder_key_prefix(account: &str, folder: &str) -> String {
    format!("{account}|{folder}|")
}

/// A body download ran out of its budget. Typed so callers can tell a message
/// that is too slow to fetch from a connection that went away.
#[derive(Debug)]
pub struct TransferTimedOut(pub Duration);

impl std::fmt::Display for TransferTimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "IMAP transfer timed out after {}s", self.0.as_secs())
    }
}

impl std::error::Error for TransferTimedOut {}

/// How [`Engine::run_session`] treats the session it runs `f` on.
#[derive(Clone, Copy)]
enum SessionUse {
    /// Mutating. Never interrupted and never run twice, so a connection
    /// dropped mid-command can't double-apply.
    Write,
    /// Read-only. A pooled session that fails, or stalls past
    /// [`POOLED_READ_TIMEOUT`], is replaced by a fresh one and `f` runs once
    /// more.
    Read,
    /// A read that transfers message bytes, due by `deadline` however many
    /// connections it takes. See [`Engine::with_transfer_session`].
    Transfer {
        deadline: tokio::time::Instant,
        budget: Duration,
    },
}

/// Do not let a wedged fresh handshake make every later operation wait for the
/// per-account connection coordinator indefinitely. Normal startup handshakes
/// serialize; after this, availability wins and the caller connects independently.
/// The bound is deliberately short: a handshake slower than this is exactly the
/// case where an interactive open must not queue behind background prefetch, so
/// coordination is traded away rather than latency. Waiters re-check the pool
/// after the wait, so a leader that finished in time is still reused.
fn connect_coordination_timeout() -> Duration {
    std::cmp::min(
        Duration::from_secs(2),
        background_sync_timeout().mul_f32(0.1),
    )
}

impl Engine {
    pub fn new(host: Box<dyn EngineHost>) -> anyhow::Result<Self> {
        let conn = host.open_db()?;
        // Publish the app-wide proxy before anything can open a socket.
        if let Err(err) = crate::proxy::load_global(&conn) {
            crate::elog!("meron-core: could not load the proxy setting: {err:#}");
        }
        // OpenPGP keys for the parser and sender (never logs key material).
        if let Err(err) = crate::openpgp::store::init_main(&conn) {
            crate::elog!("meron-core: could not load OpenPGP keys: {err:#}");
        }
        let mut accounts: HashMap<String, imap::Creds> = HashMap::new();
        for (id, mut creds) in store::load_accounts(&conn)? {
            host.apply_secret(&conn, &id, &mut creds);
            if !creds_have_required_secret(&creds) {
                crate::elog!("meron-core: account {id} needs reconnect; no stored secret found");
                continue;
            }
            accounts.insert(id, creds);
        }
        Ok(Self::from_parts(conn, accounts, host))
    }

    /// An engine over a store that is not the app's: the local-folder archive.
    /// It publishes no proxy setting and loads no accounts, so nothing in it
    /// can reach a server.
    pub fn for_archive(host: Box<dyn EngineHost>) -> anyhow::Result<Self> {
        let conn = host.open_db()?;
        Ok(Self::from_parts(conn, HashMap::new(), host))
    }

    fn from_parts(
        conn: rusqlite::Connection,
        accounts: HashMap<String, imap::Creds>,
        host: Box<dyn EngineHost>,
    ) -> Self {
        Self {
            accounts: Arc::new(Mutex::new(accounts)),
            db: Arc::new(std::sync::Mutex::new(conn)),
            scheduled_draft_cleanup: Mutex::new(()),
            watched: std::sync::Mutex::new(HashMap::new()),
            syncing: std::sync::Mutex::new(HashSet::new()),
            sync_again: std::sync::Mutex::new(HashSet::new()),
            gap_attempts: std::sync::Mutex::new(HashMap::new()),
            early_renewals: std::sync::Mutex::new(HashMap::new()),
            refresh_gates: Arc::new(std::sync::Mutex::new(HashMap::new())),
            body_fetches: std::sync::Mutex::new(HashSet::new()),
            body_fetch_failures: std::sync::Mutex::new(HashMap::new()),
            body_fetch_done: Notify::new(),
            media_recovery_hold: std::sync::Mutex::new(HashMap::new()),
            sent_reactions: std::sync::Mutex::new(HashMap::new()),
            reaction_targets: std::sync::Mutex::new(HashMap::new()),
            prefetch_skipped: std::sync::Mutex::new(HashSet::new()),
            refused_tags: std::sync::Mutex::new(HashSet::new()),
            tag_pushes: std::sync::Mutex::new(HashMap::new()),
            tag_push_waiting: std::sync::Mutex::new(HashSet::new()),
            rule_workers: std::sync::Mutex::new(Default::default()),
            rule_timers: std::sync::Mutex::new(HashMap::new()),
            rule_forwards: std::sync::Mutex::new(HashMap::new()),
            rule_progress: std::sync::OnceLock::new(),
            rule_forwarding: std::sync::OnceLock::new(),
            prefetch_bodies: std::sync::atomic::AtomicBool::new(true),
            sync_applied: std::sync::OnceLock::new(),
            sync_service: std::sync::OnceLock::new(),
            chats: std::sync::OnceLock::new(),
            archive_transfers: ArchiveTransfers::default(),
            pause_signal: Notify::new(),
            resume_signal: Notify::new(),
            pool: std::sync::Mutex::new(HashMap::new()),
            connect_locks: std::sync::Mutex::new(HashMap::new()),
            connection_slots: Default::default(),
            host: Arc::from(host),
            dav_credentials: std::sync::Mutex::new(HashMap::new()),
            dav_syncing: std::sync::Mutex::new(HashSet::new()),
            local_flag_writes: Default::default(),
            older_mail: Default::default(),
            carddav_operation: std::sync::Mutex::new(()),
            carddav_secrets: std::sync::Mutex::new(HashMap::new()),
            google_grants: std::sync::Mutex::new(HashMap::new()),
            google_tasks_operation: std::sync::Mutex::new(()),
            google_connecting: std::sync::Mutex::new(HashMap::new()),
        }
    }

    /// Whether automatic checking is paused for an account (per its stored pref).
    pub fn is_paused(&self, account: &str) -> bool {
        store::account_paused(&self.db.lock().unwrap(), account).unwrap_or(false)
    }

    /// Whether desktop notifications are suppressed for an account.
    pub fn is_muted(&self, account: &str) -> bool {
        store::account_muted(&self.db.lock().unwrap(), account).unwrap_or(false)
    }

    /// Open an IMAP session with `creds`, the account's current credentials.
    ///
    /// A server that refuses an access token we believed good gets one renewed
    /// token before the failure stands. The token lives in the keychain and its
    /// expiry in the store, so the two can disagree (a keychain entry restored
    /// or replaced under us) and the stored expiry would otherwise keep a dead
    /// token in use until it lapsed.
    pub async fn connect(
        &self,
        account: &str,
        creds: &imap::Creds,
    ) -> anyhow::Result<imap::Session> {
        match imap::connect(creds).await {
            Err(err)
                if imap::oauth_login_rejected(&err)
                    && self.expire_access_token(account, creds).await =>
            {
                crate::mlog!(
                    crate::log::Level::Warn,
                    "net",
                    "access token for {account} refused before its expiry, renewing it"
                );
                let creds = self.ensure_valid_creds(account).await?;
                imap::connect(&creds).await
            }
            other => other,
        }
    }

    /// Mark the access token in `refused` as expired so the next
    /// [`Engine::ensure_valid_creds`] renews it. `false` when there is nothing
    /// to renew, or the account was renewed this way within
    /// [`EARLY_RENEWAL_INTERVAL`]: a server that refuses fresh tokens too (IMAP
    /// switched off for the account, say) must not cost a token request per sync.
    async fn expire_access_token(&self, account: &str, refused: &imap::Creds) -> bool {
        let mut accounts = self.accounts.lock().await;
        let Some(creds) = accounts.get_mut(account) else {
            return false;
        };
        let renewable = creds.is_oauth()
            && creds.refresh_token.as_deref().is_some_and(|t| !t.is_empty())
            // Someone else already replaced the refused token: just use theirs.
            && creds.access_token == refused.access_token;
        if !renewable {
            return creds.access_token != refused.access_token;
        }
        let now = std::time::Instant::now();
        let mut renewals = self.early_renewals.lock().unwrap();
        if renewals
            .get(account)
            .is_some_and(|last| now.duration_since(*last) < EARLY_RENEWAL_INTERVAL)
        {
            return false;
        }
        renewals.insert(account.to_string(), now);
        creds.token_expires_at = 0;
        true
    }

    /// Refresh and persist credentials in an owned task. Dropping a read or
    /// transfer must not cancel a refresh after the provider accepted it.
    pub async fn ensure_valid_creds(&self, account: &str) -> anyhow::Result<imap::Creds> {
        let accounts = self.accounts.clone();
        let gates = self.refresh_gates.clone();
        let db = self.db.clone();
        let host = self.host.clone();
        let account = account.to_string();
        tokio::spawn(async move {
            // One refresh per account at a time: a second caller waits here
            // and then finds the token the first one fetched.
            let gate = gates
                .lock()
                .unwrap()
                .entry(account.clone())
                .or_default()
                .clone();
            let _refreshing = gate.lock().await;
            loop {
                let creds = Self::refresh_creds(&accounts, &db, host.as_ref(), &account).await?;
                if let Some(creds) = creds {
                    return Ok(creds);
                }
            }
        })
        .await?
    }

    /// Lazily load an account `live` is missing from the store. The mobile host
    /// adds and edits accounts through the stateless command path, not this
    /// Engine, so a long-lived foreground Engine can miss them. A no-op on
    /// desktop, where the dispatch loop keeps `accounts` authoritative.
    fn hydrate_account(
        live: &mut HashMap<String, imap::Creds>,
        db: &std::sync::Mutex<rusqlite::Connection>,
        host: &dyn EngineHost,
        account: &str,
    ) {
        if live.contains_key(account) {
            return;
        }
        let db = db.lock().unwrap();
        let loaded = store::load_accounts(&db)
            .ok()
            .and_then(|rows| rows.into_iter().find(|(id, _)| id == account));
        if let Some((id, mut creds)) = loaded {
            host.apply_secret(&db, &id, &mut creds);
            live.insert(id, creds);
        }
    }

    /// Callers hold the account's refresh gate (see
    /// [`Engine::ensure_valid_creds`]). `accounts` is held only to read the
    /// credentials and to write the result back, never while the provider is
    /// asked: a token endpoint that hangs must not stall `account.list` and
    /// every other account behind it.
    ///
    /// `None` when the account was reconnected while the provider was asked:
    /// the new sign-in may need a token of its own, so start over with it.
    async fn refresh_creds(
        accounts: &Mutex<HashMap<String, imap::Creds>>,
        db: &std::sync::Mutex<rusqlite::Connection>,
        host: &dyn EngineHost,
        account: &str,
    ) -> anyhow::Result<Option<imap::Creds>> {
        let mut live = accounts.lock().await;
        Self::hydrate_account(&mut live, db, host, account);
        let creds = live
            .get(account)
            .ok_or_else(|| anyhow::anyhow!("account needs reconnect: {account}"))?;
        // Already refused once: asking again only repeats the answer.
        if creds.auth_rejected() {
            anyhow::bail!("account needs reconnect: {account}");
        }
        if !creds.is_oauth() {
            return Ok(Some(creds.clone()));
        }

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        // Still valid for more than 5 minutes (300s): nothing to renew.
        if creds.token_expires_at > now + 300 {
            return Ok(Some(creds.clone()));
        }
        let refresh_token = creds.refresh_token.clone().unwrap_or_default();
        if refresh_token.is_empty() {
            if creds.access_token.as_deref().is_some_and(|s| !s.is_empty()) {
                return Ok(Some(creds.clone()));
            }
            anyhow::bail!("account needs reconnect: {account}");
        }
        // The account's own client, else the app's. Google needs a client
        // secret; Microsoft is a public client (PKCE) with no secret but
        // must request the resource scopes on refresh.
        let outlook = creds.auth_type == "outlook_oauth";
        let app = default_oauth_client(if outlook { "outlook" } else { "gmail" });
        let own = |value: &str| Some(value.trim().to_string()).filter(|v| !v.is_empty());
        let token_url = own(&creds.oauth_token_url).unwrap_or_else(|| app.token_url().to_string());
        let Some(client_id) = own(&creds.oauth_client_id)
            .or_else(|| Some(app.client_id.clone()).filter(|id| !id.is_empty()))
        else {
            if outlook {
                anyhow::bail!("Microsoft sign-in client is missing for Outlook OAuth refresh");
            }
            anyhow::bail!("MERON_GOOGLE_CLIENT_ID is required for Gmail OAuth refresh");
        };
        // The app's secret goes only to the app's own endpoint. No secret
        // anywhere is valid too: mobile's native Google clients are public
        // (installed-app) clients that refresh with client_id only, and
        // `refresh_oauth_token` omits the empty field.
        let client_secret = own(&creds.oauth_client_secret).unwrap_or_else(|| {
            if token_url == app.token_url() {
                app.client_secret.clone()
            } else {
                String::new()
            }
        });
        let scope = own(&creds.oauth_scope).or_else(|| outlook.then(|| OUTLOOK_SCOPES.to_string()));
        let proxy = creds.proxy.resolve();
        drop(live);

        let refreshed = imap::refresh_oauth_token(
            &token_url,
            &client_id,
            &client_secret,
            &refresh_token,
            scope.as_deref(),
            proxy,
        )
        .await;

        let mut live = accounts.lock().await;
        // Missing here need not mean removed: the mobile host also evicts an
        // account it has just edited (its proxy, say), and the answer still
        // belongs to that one. Only an account gone from the store too has
        // nothing left to renew.
        Self::hydrate_account(&mut live, db, host, account);
        let creds = live
            .get_mut(account)
            .ok_or_else(|| anyhow::anyhow!("account needs reconnect: {account}"))?;
        // Reconnected while we were asking: the new sign-in wins over an
        // answer about the grant it replaced.
        let reconnected = creds.refresh_token.as_deref() != Some(refresh_token.as_str());
        let refreshed = match refreshed {
            _ if reconnected => return Ok(None),
            Ok(tokens) => tokens,
            // The grant is dead, not the network: remember it, so the
            // account shows as needing a reconnect and every later sync
            // stops here instead of asking the provider again.
            Err(err) if imap::oauth_grant_rejected(&err) => {
                let fingerprint = imap::grant_fingerprint(&refresh_token);
                if let Err(save_err) =
                    store::set_account_rejected_grant(&db.lock().unwrap(), account, &fingerprint)
                {
                    crate::elog!(
                        "meron-core: could not record rejected sign-in for {account}: {save_err:#}"
                    );
                }
                creds.rejected_grant = Some(fingerprint);
                return Err(err.context(format!("account needs reconnect: {account}")));
            }
            Err(err) => return Err(err),
        };
        creds.access_token = Some(refreshed.access_token);
        creds.token_expires_at = now + refreshed.expires_in;
        // A rotated refresh token replaces the one just used; without
        // it the old one stays, as for providers that never rotate.
        if let Some(rotated) = refreshed.refresh_token {
            creds.refresh_token = Some(rotated);
        }

        // Persist: token_expires_at to SQLite, the new tokens to the
        // host's secret store (keychain on desktop, keyed DB on mobile).
        {
            let db = db.lock().unwrap();
            store::save_account_config(&db, account, creds)?;
            host.store_secret(&db, account, &secrets::Secrets::from_creds(creds))?;
        }
        Ok(Some(creds.clone()))
    }

    /// Pop the hottest non-expired pooled session for `account`, discarding any
    /// that have been idle past `MAX_IDLE` or whose socket the server has
    /// already closed.
    pub fn take_pooled(&self, account: &str) -> Option<imap::Session> {
        loop {
            let session = pool_take(
                &mut self.pool.lock().unwrap(),
                account,
                std::time::Instant::now(),
                MAX_IDLE,
            )?;
            if imap::session_looks_open(&session) {
                return Some(session);
            }
            pool_debug(account, "closed-evict");
        }
    }

    /// Return a healthy session to the pool, or drop it if the account is
    /// paused or already at `MAX_POOLED` (the transient-overflow case).
    ///
    /// The paused check must happen here, not only when `account.setPaused`
    /// clears the pool: a background sync can already have a session checked
    /// out when the account is paused and otherwise return that old session
    /// after the clear.
    pub fn return_pooled(&self, account: &str, session: imap::Session) {
        if self.is_paused(account) {
            return;
        }
        pool_return(
            &mut self.pool.lock().unwrap(),
            account,
            session,
            std::time::Instant::now(),
            MAX_POOLED,
        );
    }

    /// Drop every pooled session for `account`. Called when credentials become
    /// invalid (account removed) or checking is paused, so we never reuse a
    /// session built from stale creds.
    pub fn clear_pool(&self, account: &str) {
        self.pool.lock().unwrap().remove(account);
    }

    /// Drop every warm pooled session. Used on OS resume: a session's freshness
    /// is judged by elapsed `Instant`, but the monotonic clock is frozen across
    /// suspend, so a connection dead for hours still looks recently used and
    /// dodges the `MAX_IDLE` eviction. Clearing forces the next op to reconnect.
    pub fn clear_all_pools(&self) {
        self.pool.lock().unwrap().clear();
    }

    fn connect_lock(&self, account: &str) -> Arc<Mutex<()>> {
        self.connect_locks
            .lock()
            .unwrap()
            .entry(account.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Run `f` against a warm pooled session when one is available, otherwise a
    /// freshly connected one. On success the session is returned to the pool.
    ///
    /// `retry`: when a *pooled* session fails (the likely cause being that the
    /// server silently dropped it), reconnect fresh and run `f` once more. Only
    /// safe for read-only operations — a stale pooled connection fails on its
    /// first command (before any mutation), but a connection that drops *after*
    /// a mutating command reached the server must not be retried. Use
    /// [`with_read_session`](Self::with_read_session) /
    /// [`with_write_session`](Self::with_write_session) instead of calling this
    /// directly.
    pub async fn with_session<T, F>(&self, account: &str, retry: bool, f: F) -> anyhow::Result<T>
    where
        F: FnMut(&mut imap::Session) -> SessionOp<'_, T> + Send,
        T: Send,
    {
        let usage = if retry {
            SessionUse::Read
        } else {
            SessionUse::Write
        };
        self.run_session(account, usage, f).await
    }

    async fn run_session<T, F>(
        &self,
        account: &str,
        usage: SessionUse,
        mut f: F,
    ) -> anyhow::Result<T>
    where
        F: FnMut(&mut imap::Session) -> SessionOp<'_, T> + Send,
        T: Send,
    {
        // Declared before any session, so given up only after it.
        let _slot = match usage {
            SessionUse::Transfer { deadline, .. } => {
                tokio::time::timeout_at(deadline, self.connection_slots.session(account))
                    .await
                    .map_err(|_| anyhow::anyhow!("IMAP session preparation timed out"))??
            }
            SessionUse::Write | SessionUse::Read => self.connection_slots.session(account).await?,
        };
        let mut command_attempted = false;
        if let Some(session) = self.take_pooled(account) {
            match self
                .run_pooled(account, usage, session, &mut f, &mut command_attempted)
                .await
            {
                Some(result) => return result,
                // Fall through to a fresh connection and try once more.
                None => pool_debug(account, "stale-retry"),
            }
        }

        pool_debug(account, "fresh-connect");
        let connect_lock = self.connect_lock(account);
        let mut connect_guard = tokio::time::timeout(
            match usage {
                SessionUse::Transfer { deadline, .. } => connect_coordination_timeout()
                    .min(deadline.saturating_duration_since(tokio::time::Instant::now())),
                _ => connect_coordination_timeout(),
            },
            connect_lock.lock(),
        )
        .await
        .ok();
        if connect_guard.is_none() {
            crate::mlog!(
                crate::log::Level::Warn,
                "net",
                "fresh-connect coordination timed out for {account}; connecting independently"
            );
        }
        // The task ahead of us may have completed its operation and returned the
        // session while we waited for its handshake coordinator.
        if let Some(session) = self.take_pooled(account) {
            drop(connect_guard.take());
            match self
                .run_pooled(account, usage, session, &mut f, &mut command_attempted)
                .await
            {
                Some(result) => return result,
                None => {
                    pool_debug(account, "stale-retry");
                    connect_guard = tokio::time::timeout(
                        match usage {
                            SessionUse::Transfer { deadline, .. } => connect_coordination_timeout()
                                .min(
                                    deadline.saturating_duration_since(tokio::time::Instant::now()),
                                ),
                            _ => connect_coordination_timeout(),
                        },
                        connect_lock.lock(),
                    )
                    .await
                    .ok();
                }
            }
        }
        // The caller's wait is bounded. ensure_valid_creds owns a spawned task,
        // so cancellation still lets a rotated token reach durable storage.
        let creds = match usage {
            SessionUse::Transfer { deadline, .. } => {
                tokio::time::timeout_at(deadline, self.ensure_valid_creds(account))
                    .await
                    .map_err(|_| anyhow::anyhow!("IMAP session preparation timed out"))??
            }
            _ => self.ensure_valid_creds(account).await?,
        };
        let connect_started = std::time::Instant::now();
        let mut session = match usage {
            // Not `TransferTimedOut`: no transfer started, and callers read
            // that one as the message being too slow to download.
            SessionUse::Transfer { deadline, .. } => {
                tokio::time::timeout_at(deadline, self.connect(account, &creds))
                    .await
                    .map_err(|_| anyhow::anyhow!("IMAP connect timed out"))??
            }
            SessionUse::Write | SessionUse::Read => self.connect(account, &creds).await?,
        };
        let connect_ms = connect_started.elapsed().as_millis();
        if connect_ms > 2_000 {
            crate::mlog!(
                crate::log::Level::Warn,
                "net",
                "slow IMAP connect for {account}: {connect_ms}ms"
            );
        }
        drop(connect_guard);
        let result = match usage {
            SessionUse::Transfer { deadline, budget } => {
                match tokio::time::timeout_at(deadline, f(&mut session)).await {
                    Ok(result) => result,
                    Err(_) => Err(TransferTimedOut(budget).into()),
                }
            }
            SessionUse::Write | SessionUse::Read => f(&mut session).await,
        };
        // A failed or timed-out command leaves the socket mid-command. Drop it
        // instead of returning it to the pool.
        let val = result?;
        self.return_pooled(account, session);
        Ok(val)
    }

    /// Run `f` on a pooled session. `None` means the session was stale (it has
    /// been dropped) and the caller should connect fresh and run `f` again.
    async fn run_pooled<T, F>(
        &self,
        account: &str,
        usage: SessionUse,
        mut session: imap::Session,
        f: &mut F,
        command_attempted: &mut bool,
    ) -> Option<anyhow::Result<T>>
    where
        F: FnMut(&mut imap::Session) -> SessionOp<'_, T> + Send,
        T: Send,
    {
        let may_retry = !*command_attempted;
        let result = match usage {
            // Writes must not be interrupted mid-command.
            SessionUse::Write => f(&mut session).await,
            // A bounded reuse attempt, so a dead pooled connection fails over
            // to a fresh one instead of hanging until TCP keepalive notices.
            SessionUse::Read => {
                // A second pooled checkout may also be stale after a network
                // change. Reject it before spending the command's only retry.
                if !may_retry {
                    let probe = tokio::time::timeout(
                        TRANSFER_PROBE_TIMEOUT,
                        session.run_command_and_check_ok("NOOP"),
                    )
                    .await;
                    if !matches!(probe, Ok(Ok(()))) {
                        return None;
                    }
                }
                *command_attempted = true;
                match tokio::time::timeout(POOLED_READ_TIMEOUT, f(&mut session)).await {
                    Ok(result) => result,
                    Err(_) if may_retry => return None,
                    Err(_) => return Some(Err(anyhow::anyhow!("pooled IMAP read timed out"))),
                }
            }
            // The short timeout covers a NOOP only: enough to notice a dead
            // socket without cutting a slow download short.
            SessionUse::Transfer { deadline, budget } => {
                let probe = tokio::time::timeout_at(
                    deadline,
                    tokio::time::timeout(
                        TRANSFER_PROBE_TIMEOUT,
                        session.run_command_and_check_ok("NOOP"),
                    ),
                )
                .await;
                if !matches!(probe, Ok(Ok(Ok(())))) {
                    return None;
                }
                *command_attempted = true;
                match tokio::time::timeout_at(deadline, f(&mut session)).await {
                    Ok(result) => result,
                    // Alive, only slow: starting over would not be faster.
                    Err(_) => return Some(Err(TransferTimedOut(budget).into())),
                }
            }
        };
        match result {
            Ok(val) => {
                pool_debug(account, "reuse");
                self.return_pooled(account, session);
                Some(Ok(val))
            }
            // Discard the suspect session (do not pool it).
            Err(err) => match usage {
                SessionUse::Write => Some(Err(err)),
                SessionUse::Read | SessionUse::Transfer { .. } if may_retry => None,
                // A session returned during coordination can serve the retry,
                // but its command failure must not trigger a third execution.
                SessionUse::Read | SessionUse::Transfer { .. } => Some(Err(err)),
            },
        }
    }

    /// Run a read-only operation against a pooled (or fresh) session, retrying
    /// once on a stale-connection failure.
    pub async fn with_read_session<T, F>(&self, account: &str, f: F) -> anyhow::Result<T>
    where
        F: FnMut(&mut imap::Session) -> SessionOp<'_, T> + Send,
        T: Send,
    {
        self.with_session(account, true, f).await
    }

    /// Run a read that transfers message bytes (a body FETCH).
    ///
    /// A reused socket is only given a short NOOP to prove it is alive.
    /// Wrapping the FETCH itself in [`POOLED_READ_TIMEOUT`] aborts a
    /// slow-but-alive transfer and starts it over, which is how a large or
    /// high-latency message ends up taking twice as long to appear.
    ///
    /// `budget` is for the whole call: the probe, the wait for a reconnect,
    /// the handshake, credential wait and a second run of `f` all come out of
    /// it. A spawned credential refresh continues if this caller times out.
    /// Running out mid-transfer fails with [`TransferTimedOut`]. `f` runs
    /// at most twice on pooled command errors. A session returned during
    /// coordination can serve the retry; otherwise a fresh connection does.
    pub async fn with_transfer_session<T, F>(
        &self,
        account: &str,
        budget: Duration,
        f: F,
    ) -> anyhow::Result<T>
    where
        F: FnMut(&mut imap::Session) -> SessionOp<'_, T> + Send,
        T: Send,
    {
        let deadline = tokio::time::Instant::now() + budget;
        self.run_session(account, SessionUse::Transfer { deadline, budget }, f)
            .await
    }

    /// Run a mutating operation against a pooled (or fresh) session. Never
    /// auto-retries, so a connection dropped mid-command can't double-apply.
    pub async fn with_write_session<T, F>(&self, account: &str, f: F) -> anyhow::Result<T>
    where
        F: FnMut(&mut imap::Session) -> SessionOp<'_, T> + Send,
        T: Send,
    {
        self.with_session(account, false, f).await
    }

    /// Run a mutating operation after a read-only preflight on the same
    /// session. If the preflight fails on a pooled session, discard that
    /// session and retry the preflight on a fresh connection. Once the
    /// mutating closure starts it is never retried.
    ///
    /// This is for commands such as folder deletion, which must first move a
    /// reused session away from the selected mailbox. Keeping the phases
    /// separate lets a dead pooled socket recover without risking a replay of
    /// a mutation whose server-side outcome is unknown.
    pub async fn with_preflighted_write_session<T, P, F>(
        &self,
        account: &str,
        preflight: P,
        f: F,
    ) -> anyhow::Result<T>
    where
        P: FnMut(&mut imap::Session) -> SessionOp<'_, ()> + Send,
        F: FnMut(&mut imap::Session) -> SessionOp<'_, T> + Send,
        T: Send,
    {
        self.preflighted_write(account, false, preflight, f).await
    }

    /// Like [`with_preflighted_write_session`](Self::with_preflighted_write_session),
    /// for idempotent writes such as `+FLAGS`/`-FLAGS` stores. The server can
    /// close a pooled connection between the preflight and the write, so when
    /// the write fails on a pooled session with a dropped connection it is run
    /// again, preflight included, on a fresh one. Applying it twice is harmless.
    pub async fn with_flag_write_session<T, P, F>(
        &self,
        account: &str,
        preflight: P,
        f: F,
    ) -> anyhow::Result<T>
    where
        P: FnMut(&mut imap::Session) -> SessionOp<'_, ()> + Send,
        F: FnMut(&mut imap::Session) -> SessionOp<'_, T> + Send,
        T: Send,
    {
        self.preflighted_write(account, true, preflight, f).await
    }

    async fn preflighted_write<T, P, F>(
        &self,
        account: &str,
        replay_dropped: bool,
        mut preflight: P,
        mut f: F,
    ) -> anyhow::Result<T>
    where
        P: FnMut(&mut imap::Session) -> SessionOp<'_, ()> + Send,
        F: FnMut(&mut imap::Session) -> SessionOp<'_, T> + Send,
        T: Send,
    {
        let replay = |err: &anyhow::Error| {
            let dropped = replay_dropped && background_sync::is_transient_sync_error(err);
            if dropped {
                crate::mlog!(
                    crate::log::Level::Warn,
                    "net",
                    "pooled connection dropped during write for {account}, replaying on a fresh one: {err:#}"
                );
            }
            dropped
        };
        // Declared before any session, so given up only after it.
        let _slot = self.connection_slots.session(account).await?;
        if let Some(mut session) = self.take_pooled(account) {
            let ready =
                match tokio::time::timeout(POOLED_READ_TIMEOUT, preflight(&mut session)).await {
                    Ok(result) => result,
                    Err(_) => Err(anyhow::anyhow!(
                        "pooled session preflight timed out after {}s",
                        POOLED_READ_TIMEOUT.as_secs()
                    )),
                };
            match ready {
                Ok(()) => {
                    let result = f(&mut session).await;
                    match result {
                        Ok(val) => {
                            pool_debug(account, "reuse");
                            self.return_pooled(account, session);
                            return Ok(val);
                        }
                        Err(err) => {
                            // The mutation may have reached the server. Drop
                            // the connection, and report the result as-is
                            // unless the write is safe to replay.
                            drop(session);
                            if !replay(&err) {
                                return Err(err);
                            }
                            pool_debug(account, "stale-replay");
                        }
                    }
                }
                Err(_) => {
                    // No mutation has run, so replacing this dead pooled
                    // connection and repeating the preflight is safe.
                    drop(session);
                    pool_debug(account, "stale-retry");
                }
            }
        }

        pool_debug(account, "fresh-connect");
        let connect_lock = self.connect_lock(account);
        let mut connect_guard =
            tokio::time::timeout(connect_coordination_timeout(), connect_lock.lock())
                .await
                .ok();
        if connect_guard.is_none() {
            crate::mlog!(
                crate::log::Level::Warn,
                "net",
                "fresh-connect coordination timed out for {account}; connecting independently"
            );
        }
        let pooled_after_wait = self.take_pooled(account);
        if let Some(mut session) = pooled_after_wait {
            drop(connect_guard.take());
            let ready =
                match tokio::time::timeout(POOLED_READ_TIMEOUT, preflight(&mut session)).await {
                    Ok(result) => result,
                    Err(_) => Err(anyhow::anyhow!(
                        "pooled session preflight timed out after {}s",
                        POOLED_READ_TIMEOUT.as_secs()
                    )),
                };
            match ready {
                Ok(()) => {
                    let result = f(&mut session).await;
                    match result {
                        Ok(value) => {
                            self.return_pooled(account, session);
                            return Ok(value);
                        }
                        Err(error) => {
                            drop(session);
                            if !replay(&error) {
                                return Err(error);
                            }
                            pool_debug(account, "stale-replay");
                            connect_guard = tokio::time::timeout(
                                connect_coordination_timeout(),
                                connect_lock.lock(),
                            )
                            .await
                            .ok();
                        }
                    }
                }
                Err(_) => {
                    drop(session);
                    pool_debug(account, "stale-retry");
                    connect_guard =
                        tokio::time::timeout(connect_coordination_timeout(), connect_lock.lock())
                            .await
                            .ok();
                }
            }
        }
        let creds = self.ensure_valid_creds(account).await?;
        let connect_started = std::time::Instant::now();
        let mut session = self.connect(account, &creds).await?;
        let connect_ms = connect_started.elapsed().as_millis();
        if connect_ms > 2_000 {
            crate::mlog!(
                crate::log::Level::Warn,
                "net",
                "slow IMAP connect for {account}: {connect_ms}ms"
            );
        }
        drop(connect_guard);
        preflight(&mut session).await?;
        match f(&mut session).await {
            Ok(val) => {
                self.return_pooled(account, session);
                Ok(val)
            }
            Err(err) => Err(err),
        }
    }

    /// Set or clear `\Seen` on UIDs spread over several of the account's
    /// mailboxes — a thread spans folders, and UIDs are mailbox-local — with
    /// one preflighted write per mailbox.
    pub async fn store_seen_by_folder(
        &self,
        account: &str,
        by_folder: &BTreeMap<String, Vec<u32>>,
        seen: bool,
    ) -> anyhow::Result<()> {
        for (folder, uids) in by_folder {
            if uids.is_empty() {
                continue;
            }
            let _noted = self.local_flag_writes.writing(account, folder, uids);
            self.with_flag_write_session(
                account,
                |session| {
                    let folder = folder.clone();
                    Box::pin(async move { imap::prepare_flag_update(session, &folder).await })
                },
                |session| {
                    let uids = uids.clone();
                    Box::pin(async move { imap::store_seen(session, &uids, seen).await })
                },
            )
            .await?;
        }
        Ok(())
    }
}

/// A boxed, `Send` future produced by a session-op closure. The `'a` lifetime
/// ties it to the borrowed `&mut Session`; closures must move any other data
/// they need (clone owned copies) into the future so it borrows only the
/// session — letting the closure be re-invoked for the stale-retry path.
pub type SessionOp<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<T>> + Send + 'a>>;

#[cfg(test)]
mod tests;
