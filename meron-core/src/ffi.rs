//! C ABI entry points for mobile hosts.
//!
//! This is intentionally small while the full engine is still being extracted
//! from the desktop sidecar binary. Android/JNI and iOS can use these functions
//! to assert protocol compatibility before calling the future command API.

use std::collections::HashMap;
use std::ffi::CStr;
use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use jni::JNIEnv;
use jni::JavaVM;
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jstring};
use serde_json::{Value, json};

use crate::engine::{Engine, OAuthDefaults, set_oauth_defaults};
use crate::protocol::{
    MobileHost, PROTOCOL_VERSION, Request, account_needs_reconnect, canon_folder,
    invoke_mobile_protocol_json, is_rss_account, load_mobile_account_creds, mobile_db_key,
    ping_response, ready_event, req_account_id, req_str, sync_mobile_mail,
};
use crate::sync::{Platform, SyncService, dispatch_command};

type EventCallback = unsafe extern "C" fn(event_json: *const c_char, user_data: *mut c_void);

#[derive(Clone, Copy)]
struct EventSink {
    callback: EventCallback,
    user_data: usize,
}

static EVENT_SINK: Mutex<Option<EventSink>> = Mutex::new(None);
static MOBILE_CONFIG: Mutex<Option<MobileConfig>> = Mutex::new(None);
static ANDROID_EVENT_DISPATCHER: OnceLock<AndroidEventDispatcher> = OnceLock::new();
#[cfg(target_os = "android")]
static ANDROID_CONTEXT: Mutex<Option<GlobalRef>> = Mutex::new(None);
static MOBILE_IDLE_WATCHES: Mutex<Option<HashMap<String, Arc<AtomicBool>>>> = Mutex::new(None);

/// The shared mail [`Engine`], hosted while the app is foreground so the request
/// path reuses warm IMAP sessions (and, later, drives foreground IDLE) instead
/// of reconnecting per FFI call. Built on `engine.foreground`, kept across calls,
/// and parked (pool cleared) on `engine.background`. `None` until the first
/// foreground transition.
static ENGINE: Mutex<Option<Arc<Engine>>> = Mutex::new(None);

/// Long-lived multi-thread tokio runtime that owns the Engine's async work
/// (pooled session ops and, later, IDLE watcher tasks). Built once, lazily, so
/// individual FFI calls can `block_on` engine ops without spinning up a runtime
/// each time.
static ENGINE_RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

/// The Engine's runtime, built on first use. Returns `None` only if the runtime
/// failed to build (host out of threads/memory), which the caller surfaces.
fn engine_runtime() -> Option<&'static tokio::runtime::Runtime> {
    if ENGINE_RT.get().is_none() {
        match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => {
                let _ = ENGINE_RT.set(rt);
            }
            Err(err) => {
                crate::elog!("meron-core: engine runtime build failed: {err}");
                return None;
            }
        }
    }
    ENGINE_RT.get()
}

/// A clone of the live Engine handle, if one is hosted (app is foreground).
pub(crate) fn current_engine() -> Option<Arc<Engine>> {
    ENGINE.lock().unwrap().clone()
}

/// Evict `account_id` from the hosted Engine's in-memory creds cache, if an
/// Engine is live. Account mutations (add/reconnect, removal, platform token
/// push via `account.updateOAuthToken`) go through the stateless DB path, and
/// `ensure_valid_creds` only hydrates accounts *missing* from its cache — so
/// without eviction a warm foreground Engine keeps authenticating with the
/// stale creds it loaded before the mutation.
pub(crate) fn evict_engine_account(account_id: &str) {
    if let Some(engine) = current_engine() {
        engine.accounts.blocking_lock().remove(account_id);
        // Pooled sessions were authenticated with the creds we just evicted and
        // may even point at a different server after a settings edit; reusing
        // one would defeat the eviction.
        engine.clear_pool(account_id);
    }
}

/// The Engine to run a mobile command against: the warm hosted one while
/// foreground, or a transient one (own connection, no pooling) built on demand
/// for background/one-off calls (e.g. a `BGAppRefreshTask` sync before any
/// foreground transition). Either way the command path is identical, so there is
/// only one implementation to maintain.
pub(crate) fn engine_for(data_dir: &str) -> Result<Arc<Engine>, String> {
    // As the store itself refuses one: no folder named, no store to open.
    if data_dir.trim().is_empty() {
        return Err("mobile core is not initialized".to_string());
    }
    // The hosted engine when there is one: a mobile process keeps one store,
    // the one its engine was started on, whatever folder a call names.
    if let Some(engine) = current_engine() {
        return Ok(engine);
    }
    let host = Box::new(MobileHost {
        data_dir: data_dir.to_string(),
    });
    Engine::new(host)
        .map(Arc::new)
        .map_err(|err| format!("{err:#}"))
}

/// Run an async engine op on the shared runtime, blocking the calling FFI thread
/// until it completes. Used by the mobile command handlers routed through the
/// Engine.
pub(crate) fn engine_block_on<F, T>(future: F) -> Result<T, String>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    engine_block_on_anyhow(future).map_err(|err| format!("{err:#}"))
}

/// Variant that preserves the concrete error for callers which must reconcile
/// details from a partially applied server mutation.
pub(crate) fn engine_block_on_anyhow<F, T>(future: F) -> anyhow::Result<T>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    let rt = engine_runtime().ok_or_else(|| anyhow::anyhow!("engine runtime unavailable"))?;
    rt.block_on(future)
}

/// IDLE watches the foreground session (`engine.foreground`) wants, as opposed
/// to the ones the host asked for ([`HOST_WATCHES`], the opt-in live-mail-push
/// feature). A watch runs while either side wants it, so each consults the
/// other before stopping one: `engine.background` leaves live-push watches
/// running, and turning live push off leaves the open app's watches running.
static ENGINE_OWNED_WATCHES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// IDLE watches the host asked for through `watch.start`.
static HOST_WATCHES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Held across every "start or stop a watch and update who wants it" step.
/// The two sides run on different threads (the activity backgrounding while
/// the push service acquires its watches), and without it one could stop a
/// watch between the other finding it running and recording its interest.
static WATCH_OWNERSHIP: Mutex<()> = Mutex::new(());

/// Whether the foreground session is up, between `engine.foreground` and
/// `engine.background`. Read and written under [`WATCH_OWNERSHIP`], so a
/// watch start that lost the race with backgrounding is skipped rather than
/// left running with nothing to tear it down.
static FOREGROUND_SESSION: AtomicBool = AtomicBool::new(false);
/// What the host last asked for: `engine.foreground` sets it even when the
/// engine can't start (a store waiting on the user's choice about a newer
/// schema), `engine.background` clears it. Accepting that store resumes
/// foreground sync only while the host still wants it.
static FOREGROUND_WANTED: AtomicBool = AtomicBool::new(false);

/// Record or drop one side's interest in a watch. Returns whether it changed.
fn set_watch_interest(
    interests: &Mutex<Vec<(String, String)>>,
    account: &str,
    folder: &str,
    wanted: bool,
) -> bool {
    let mut interests = interests.lock().unwrap();
    let position = interests
        .iter()
        .position(|(a, f)| a == account && f == folder);
    match (position, wanted) {
        (None, true) => interests.push((account.to_string(), folder.to_string())),
        (Some(index), false) => {
            interests.remove(index);
        }
        _ => return false,
    }
    true
}

fn watch_interest(interests: &Mutex<Vec<(String, String)>>, account: &str, folder: &str) -> bool {
    interests
        .lock()
        .unwrap()
        .iter()
        .any(|(a, f)| a == account && f == folder)
}

/// Build and host the Engine for the foreground session (idempotent), then start
/// foreground IMAP IDLE on each active account's INBOX so new mail lands in the
/// open view live. The Engine holds its own DB connection and warm session pool
/// for the lifetime of the foreground state.
fn engine_foreground() -> Result<Value, String> {
    FOREGROUND_WANTED.store(true, Ordering::SeqCst);
    start_foreground()
}

/// [`engine_foreground`]'s work, without recording that the host asked for it.
fn start_foreground() -> Result<Value, String> {
    let data_dir = MOBILE_CONFIG
        .lock()
        .unwrap()
        .as_ref()
        .map(|config| config.data_dir.clone())
        .ok_or_else(|| "mobile core is not initialized".to_string())?;
    // Make sure the runtime is ready so the first routed op doesn't pay for it.
    let runtime = engine_runtime().ok_or_else(|| "engine runtime unavailable".to_string())?;
    let engine = {
        let mut slot = ENGINE.lock().unwrap();
        if slot.is_none() {
            let host = Box::new(MobileHost {
                data_dir: data_dir.clone(),
            });
            let engine = Engine::new(host).map_err(|err| format!("{err:#}"))?;
            let _ = engine.rule_progress.set(Arc::new(|account, folder| {
                emit_event(
                    "mail.synced",
                    json!({ "account": account, "folder": folder, "synced": 0 }),
                );
            }));
            let engine = Arc::new(engine);
            let applied_dir = data_dir.clone();
            let _ = engine.sync_applied.set(Arc::new(move |changes| {
                let detail = json!(changes);
                let accounts = changes.accounts.clone();
                let data_dir = applied_dir.clone();
                runtime.spawn_blocking(move || {
                    if !accounts.is_empty() {
                        refresh_sync_watches(&data_dir, &accounts);
                    }
                    emit_event("sync.applied", detail);
                });
            }));
            let _entered = runtime.enter();
            let service = engine
                .sync_service
                .get_or_init(|| SyncService::start(&engine, Platform::Mobile));
            let mut status = service.subscribe();
            runtime.spawn(async move {
                while status.changed().await.is_ok() {
                    let detail = json!(status.borrow_and_update().clone());
                    emit_event("sync.status", detail);
                }
            });
            *slot = Some(engine);
        }
        slot.as_ref().unwrap().clone()
    };
    {
        let _ownership = WATCH_OWNERSHIP.lock().unwrap();
        if !FOREGROUND_WANTED.load(Ordering::SeqCst) {
            return Ok(json!({ "ok": true }));
        }
        FOREGROUND_SESSION.store(true, Ordering::SeqCst);
        if let Some(service) = engine.sync_service.get() {
            service.set_foreground(true);
        }
    }
    crate::ffi_chat::set_foreground(runtime, &data_dir, true);
    ensure_notify_poller(&data_dir);
    start_foreground_idle(&data_dir);
    Ok(json!({ "ok": true }))
}

/// Park the Engine for the background state: stop the foreground IDLE watches and
/// drop warm pooled sockets (the OS freezes/reclaims them anyway). The Engine
/// itself (DB + creds) is kept so the next foreground transition resumes fast.
fn engine_background() -> Result<Value, String> {
    FOREGROUND_WANTED.store(false, Ordering::SeqCst);
    let engine = current_engine();
    {
        let _ownership = WATCH_OWNERSHIP.lock().unwrap();
        if FOREGROUND_WANTED.load(Ordering::SeqCst) {
            return Ok(json!({ "ok": true }));
        }
        if let Some(service) = engine.as_ref().and_then(|engine| engine.sync_service.get()) {
            service.set_foreground(false);
        }
        FOREGROUND_SESSION.store(false, Ordering::SeqCst);
        let owned: Vec<(String, String)> = ENGINE_OWNED_WATCHES.lock().unwrap().drain(..).collect();
        for (account, folder) in owned {
            if !watch_interest(&HOST_WATCHES, &account, &folder) {
                let _ = stop_mobile_idle_watch(&account, &folder);
            }
        }
    }
    let data_dir = MOBILE_CONFIG
        .lock()
        .unwrap()
        .as_ref()
        .map(|config| config.data_dir.clone());
    if let (Some(runtime), Some(data_dir)) = (engine_runtime(), data_dir) {
        crate::ffi_chat::set_foreground(runtime, &data_dir, false);
    }
    if let Some(engine) = engine {
        engine.clear_all_pools();
    }
    Ok(json!({ "ok": true }))
}

/// Start IDLE for each active (non-RSS, non-paused) account on INBOX, the
/// account's Sent folder and any folder opted in to notifications — INBOX so
/// received mail appears live, Sent so mail sent from another client (each IDLE
/// connection watches a single mailbox) also shows up live in the cross-folder
/// conversation view. Records the watches we actually
/// started so `engine_background` stops exactly those, leaving any opt-in
/// live-push watches alone.
fn start_foreground_idle(data_dir: &str) {
    let accounts = match mobile_db(data_dir) {
        Ok(conn) => crate::store::load_accounts(&conn).unwrap_or_default(),
        Err(_) => return,
    };
    for (id, _creds) in accounts {
        let (skip, sent, notify) = match mobile_db(data_dir) {
            Ok(conn) => {
                let skip = is_rss_account(&conn, &id).unwrap_or(false)
                    || crate::store::account_paused(&conn, &id).unwrap_or(false);
                let sent = crate::store::get_folders(&conn, &id)
                    .ok()
                    .and_then(|folders| {
                        folders
                            .into_iter()
                            .map(|folder| folder.name)
                            .find(|name| crate::imap::looks_like_sent(name))
                    });
                // The rest of the opted-in folders are polled; see
                // `poll_notify_folders_once`.
                let notify = crate::store::notify_folder_plan(&conn, &id)
                    .map(|plan| plan.live)
                    .unwrap_or_default();
                (skip, sent, notify)
            }
            Err(_) => (true, None, Vec::new()),
        };
        if skip {
            continue;
        }
        start_owned_watch(data_dir, &id, "INBOX");
        if let Some(sent) = sent
            && !sent.eq_ignore_ascii_case("INBOX")
        {
            start_owned_watch(data_dir, &id, &sent);
        }
        // Already-running watches (Sent, above) are skipped by the dedupe.
        for folder in notify {
            start_owned_watch(data_dir, &id, &folder);
        }
    }
}

/// The core has refreshed credentials and pools. Existing IDLE connections
/// must reconnect as well, including a host-owned watch on a changed account.
fn refresh_sync_watches(data_dir: &str, changed: &std::collections::BTreeSet<String>) {
    {
        let _ownership = WATCH_OWNERSHIP.lock().unwrap();
        let mut owned = ENGINE_OWNED_WATCHES.lock().unwrap();
        owned.retain(|(id, folder)| {
            if changed.contains(id) {
                let _ = stop_mobile_idle_watch(id, folder);
                false
            } else {
                true
            }
        });
        for (id, folder) in HOST_WATCHES.lock().unwrap().iter() {
            if changed.contains(id) {
                let _ = stop_mobile_idle_watch(id, folder);
                let _ = start_mobile_idle_watch(data_dir, id.clone(), folder.clone());
            }
        }
    }
    if FOREGROUND_SESSION.load(Ordering::SeqCst) {
        start_foreground_idle(data_dir);
    }
}

/// Stop watching a folder that no longer exists, whoever wanted the watch.
pub(crate) fn forget_deleted_folder_watch(account: &str, folder: &str) {
    let _ownership = WATCH_OWNERSHIP.lock().unwrap();
    set_watch_interest(&ENGINE_OWNED_WATCHES, account, folder, false);
    set_watch_interest(&HOST_WATCHES, account, folder, false);
    let _ = stop_mobile_idle_watch(account, folder);
}

/// Apply a folder's notification opt-in to the running foreground session:
/// start watching it now, or drop the foreground session's interest in it. A
/// no-op in the background, where the host decides what is watched.
pub(crate) fn sync_foreground_notify_watch(
    data_dir: &str,
    account: &str,
    folder: &str,
    enabled: bool,
) {
    if folder.eq_ignore_ascii_case("INBOX") {
        return;
    }
    // Sent stays watched for the conversation view whatever its opt-in says.
    if !enabled && !crate::imap::looks_like_sent(folder) {
        // A watch the host also wants is the host's to stop once it re-reads the flags.
        let _ownership = WATCH_OWNERSHIP.lock().unwrap();
        if set_watch_interest(&ENGINE_OWNED_WATCHES, account, folder, false)
            && !watch_interest(&HOST_WATCHES, account, folder)
        {
            let _ = stop_mobile_idle_watch(account, folder);
        }
    }
    start_live_notify_watches(data_dir, account);
}

/// Watch an account's live opted-in folders for the foreground session.
/// Called whenever the opt-ins change: an enabled folder inside the live set
/// starts now, and one that was polled moves into a slot a disable or delete
/// freed. Skipped while the session is in the background.
pub(crate) fn start_live_notify_watches(data_dir: &str, account: &str) {
    let live = mobile_db(data_dir)
        .ok()
        .and_then(|conn| crate::store::notify_folder_plan(&conn, account).ok())
        .map(|plan| plan.live)
        .unwrap_or_default();
    for folder in live {
        start_owned_watch(data_dir, account, &folder);
    }
}

/// How often opted-in folders past the live set are checked for new mail.
const NOTIFY_POLL_INTERVAL: Duration = Duration::from_secs(120);

/// Whether the poller thread is up. Flipped off under [`WATCH_OWNERSHIP`], as
/// the interests that keep it alive are set, so a start cannot be lost to an
/// exit decided a moment earlier.
static NOTIFY_POLLER_RUNNING: AtomicBool = AtomicBool::new(false);

/// Make sure the poller runs. Call after recording the interest (foreground
/// session or host watch) that needs it.
fn ensure_notify_poller(data_dir: &str) {
    if NOTIFY_POLLER_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let data_dir = data_dir.to_string();
    let spawned = std::thread::Builder::new()
        .name("meron-notify-poll".to_string())
        .spawn(move || {
            loop {
                std::thread::sleep(NOTIFY_POLL_INTERVAL);
                {
                    let _ownership = WATCH_OWNERSHIP.lock().unwrap();
                    if !FOREGROUND_SESSION.load(Ordering::SeqCst)
                        && HOST_WATCHES.lock().unwrap().is_empty()
                    {
                        NOTIFY_POLLER_RUNNING.store(false, Ordering::SeqCst);
                        return;
                    }
                }
                poll_notify_folders_once(&data_dir);
            }
        });
    if spawned.is_err() {
        NOTIFY_POLLER_RUNNING.store(false, Ordering::SeqCst);
    }
}

/// Check the opted-in folders that have no IDLE connection of their own, over
/// pooled sessions. Covers every active account while the app is in the
/// foreground, and otherwise the accounts the host (live push) is watching.
fn poll_notify_folders_once(data_dir: &str) {
    let Ok(conn) = mobile_db(data_dir) else {
        return;
    };
    let accounts = crate::store::load_accounts(&conn).unwrap_or_default();
    let mut targets = Vec::new();
    for (account, _creds) in accounts {
        if is_rss_account(&conn, &account).unwrap_or(true)
            || crate::store::account_paused(&conn, &account).unwrap_or(true)
        {
            continue;
        }
        let wanted = FOREGROUND_SESSION.load(Ordering::SeqCst)
            || HOST_WATCHES
                .lock()
                .unwrap()
                .iter()
                .any(|(a, _)| *a == account);
        if !wanted {
            continue;
        }
        let polled = crate::store::notify_folder_plan(&conn, &account)
            .map(|plan| plan.polled)
            .unwrap_or_default();
        targets.extend(polled.into_iter().map(|folder| (account.clone(), folder)));
    }
    drop(conn);
    for (account, folder) in targets {
        let watched = MOBILE_IDLE_WATCHES
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|watches| watches.contains_key(&watch_key(&account, &folder)));
        if watched {
            continue;
        }
        match sync_mobile_folder(data_dir, &account, &folder) {
            Ok(sync) => emit_mobile_sync_result(&account, &folder, &sync),
            Err(err) => crate::mlog!(
                crate::log::Level::Warn,
                "mail.sync",
                "poll of {account}/{folder} failed: {err}"
            ),
        }
    }
}

/// One folder's `mail.sync`, without relisting the account's folders.
fn sync_mobile_folder(data_dir: &str, account: &str, folder: &str) -> Result<Value, String> {
    sync_mobile_mail(
        data_dir,
        &json!({
            "account_id": account,
            "folder_id": folder,
            "limit": 50,
            "folders": false,
        }),
    )
}

/// Tell listeners what a sync found: the arrivals, or just that it ran.
fn emit_mobile_sync_result(account: &str, folder: &str, sync: &Value) {
    if let Some(detail) = sync.get("new_messages").filter(|value| value.is_object()) {
        // Message numbers only: the detail also carries senders and subjects.
        let uids: Vec<u64> = detail
            .get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|message| message.get("uid").and_then(Value::as_u64))
            .collect();
        let count = detail.get("count").and_then(Value::as_u64).unwrap_or(0);
        crate::mlog!(
            crate::log::Level::Info,
            "mail.arrivals",
            "{account}/{folder}: {count} new, uids={uids:?}"
        );
        emit_event("mail.newMessages", detail.clone());
    } else {
        let synced = sync.get("synced").and_then(Value::as_u64).unwrap_or(0);
        emit_event(
            "mail.synced",
            json!({ "account": account, "folder": folder, "synced": synced }),
        );
    }
}

/// Start one IDLE watch for the foreground session and, unless it was skipped
/// as rss/paused, record the session's interest in it — also when the host
/// already had it running, so it survives the host letting go. Does nothing
/// once the session has gone to the background.
fn start_owned_watch(data_dir: &str, account: &str, folder: &str) {
    let _ownership = WATCH_OWNERSHIP.lock().unwrap();
    if !FOREGROUND_SESSION.load(Ordering::SeqCst) {
        return;
    }
    if let Ok(result) = start_mobile_idle_watch(data_dir, account.to_string(), folder.to_string())
        && watch_is_running(&result)
    {
        set_watch_interest(&ENGINE_OWNED_WATCHES, account, folder, true);
    }
}

/// Whether a `start_mobile_idle_watch` answer means the watch is up, rather
/// than skipped for an RSS or paused account.
fn watch_is_running(result: &Value) -> bool {
    result.get("rss").is_none() && result.get("paused").is_none()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MobileConfig {
    data_dir: String,
    /// SQLCipher key (64 hex chars), or empty for an unencrypted store.
    db_key: String,
}

struct AndroidEventDispatcher {
    vm: JavaVM,
    class: GlobalRef,
}

#[unsafe(no_mangle)]
pub extern "C" fn meron_core_protocol_version() -> u32 {
    PROTOCOL_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn Java_jp_nonbili_meron_MeronCoreNative_meronCoreProtocolVersion(
    _env: *mut c_void,
    _class: *mut c_void,
) -> c_int {
    PROTOCOL_VERSION as c_int
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_nonbili_meron_MeronCoreNative_meronCoreInitializeAndroidContext(
    mut env: JNIEnv,
    _class: JClass,
    context: JObject,
    cache_dir: JString,
) {
    if let Ok(cache_dir) = env.get_string(&cache_dir) {
        crate::avatar::configure_android_cache(&cache_dir.to_string_lossy());
    }
    let mut stored_context = ANDROID_CONTEXT.lock().unwrap();
    if stored_context.is_some() {
        return;
    }
    let Ok(vm) = env.get_java_vm() else {
        return;
    };
    let Ok(context) = env.new_global_ref(context) else {
        return;
    };
    // Hickory reads Android's active DNS servers through ndk-context when it
    // performs the SRV fallback used by account autodiscovery. Keep the Java
    // context alive for as long as ndk-context can hand its raw pointer out.
    unsafe {
        ndk_context::initialize_android_context(
            vm.get_java_vm_pointer().cast(),
            context.as_obj().as_raw().cast(),
        );
    }
    *stored_context = Some(context);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_nonbili_meron_MeronCoreNative_meronCoreConfigureOAuthDefaults(
    mut env: JNIEnv,
    _class: JClass,
    google_client_id: JString,
    google_token_url: JString,
) {
    let google_client_id = env
        .get_string(&google_client_id)
        .map(|value| value.to_string_lossy().trim().to_string())
        .unwrap_or_default();
    let google_token_url = env
        .get_string(&google_token_url)
        .map(|value| value.to_string_lossy().trim().to_string())
        .unwrap_or_default();
    set_oauth_defaults(OAuthDefaults {
        google_client_id,
        google_token_url,
        ..OAuthDefaults::default()
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_nonbili_meron_MeronCoreNative_meronCoreInvokeJson(
    mut env: JNIEnv,
    _class: JClass,
    request: JString,
) -> jstring {
    let request = match env.get_string(&request) {
        Ok(value) => value.to_string_lossy().into_owned(),
        Err(err) => {
            return java_string(
                &env,
                serde_json::json!({ "error": { "message": format!("bad JNI string: {err}") } })
                    .to_string(),
            );
        }
    };
    java_string(&env, invoke_mobile_request_json(&request).to_string())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_nonbili_meron_MeronCoreNative_meronCoreInitJson(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
) -> jstring {
    let data_dir = match env.get_string(&data_dir) {
        Ok(value) => value.to_string_lossy().into_owned(),
        Err(err) => {
            return java_string(
                &env,
                serde_json::json!({ "error": { "message": format!("bad JNI string: {err}") } })
                    .to_string(),
            );
        }
    };
    java_string(&env, init_mobile_core(&data_dir, None).to_string())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_nonbili_meron_MeronCoreNative_meronCoreConfigureJsonKeyed(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    db_key: JString,
) -> jstring {
    let strings = env
        .get_string(&data_dir)
        .map(|value| value.to_string_lossy().into_owned())
        .and_then(|data_dir| {
            env.get_string(&db_key)
                .map(|value| (data_dir, value.to_string_lossy().into_owned()))
        });
    let response = match strings {
        Ok((data_dir, db_key)) => configure_mobile_core(&data_dir, Some(&db_key)),
        Err(err) => serde_json::json!({ "error": { "message": format!("bad JNI string: {err}") } }),
    };
    java_string(&env, response.to_string())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_nonbili_meron_MeronCoreNative_meronCoreInitJsonKeyed(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    db_key: JString,
) -> jstring {
    let data_dir = match env.get_string(&data_dir) {
        Ok(value) => value.to_string_lossy().into_owned(),
        Err(err) => {
            return java_string(
                &env,
                serde_json::json!({ "error": { "message": format!("bad JNI string: {err}") } })
                    .to_string(),
            );
        }
    };
    let db_key = match env.get_string(&db_key) {
        Ok(value) => value.to_string_lossy().into_owned(),
        Err(err) => {
            return java_string(
                &env,
                serde_json::json!({ "error": { "message": format!("bad JNI string: {err}") } })
                    .to_string(),
            );
        }
    };
    java_string(&env, init_mobile_core(&data_dir, Some(&db_key)).to_string())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_nonbili_meron_MeronCoreNative_meronCoreRegisterEventCallback(
    env: JNIEnv,
    class: JClass,
) {
    let Ok(vm) = env.get_java_vm() else {
        return;
    };
    let Ok(class) = env.new_global_ref(class) else {
        return;
    };
    let _ = ANDROID_EVENT_DISPATCHER.set(AndroidEventDispatcher { vm, class });
    meron_core_register_event_callback(Some(android_event_callback), ptr::null_mut());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_nonbili_meron_MeronCoreNative_meronCoreUnregisterEventCallback(
    _env: JNIEnv,
    _class: JClass,
) {
    meron_core_register_event_callback(None, ptr::null_mut());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_jp_nonbili_meron_MeronCoreNative_meronCoreEmitReadyEvent(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    meron_core_emit_ready_event().into()
}

#[unsafe(no_mangle)]
pub extern "C" fn meron_core_ready_json() -> *mut c_char {
    json_to_c_string(ready_event())
}

#[unsafe(no_mangle)]
pub extern "C" fn meron_core_ping_json() -> *mut c_char {
    json_to_c_string(ping_response())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn meron_core_invoke_json(request: *const c_char) -> *mut c_char {
    if request.is_null() {
        return json_to_c_string(serde_json::json!({
            "error": { "message": "request pointer is null" }
        }));
    }
    let request = unsafe { CStr::from_ptr(request) }.to_string_lossy();
    json_to_c_string(invoke_mobile_request_json(&request))
}

/// Set up the core without opening the store; see [`configure_mobile_core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meron_core_configure_json_keyed(
    data_dir: *const c_char,
    db_key: *const c_char,
) -> *mut c_char {
    if data_dir.is_null() || db_key.is_null() {
        return json_to_c_string(serde_json::json!({
            "error": { "message": "data_dir and db_key are required" }
        }));
    }
    let data_dir = unsafe { CStr::from_ptr(data_dir) }.to_string_lossy();
    let db_key = unsafe { CStr::from_ptr(db_key) }.to_string_lossy();
    json_to_c_string(configure_mobile_core(&data_dir, Some(&db_key)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn meron_core_init_json(data_dir: *const c_char) -> *mut c_char {
    if data_dir.is_null() {
        return json_to_c_string(serde_json::json!({
            "error": { "message": "data_dir pointer is null" }
        }));
    }
    let data_dir = unsafe { CStr::from_ptr(data_dir) }.to_string_lossy();
    json_to_c_string(init_mobile_core(&data_dir, None))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn meron_core_init_json_keyed(
    data_dir: *const c_char,
    db_key: *const c_char,
) -> *mut c_char {
    if data_dir.is_null() || db_key.is_null() {
        return json_to_c_string(serde_json::json!({
            "error": { "message": "data_dir and db_key pointers are required" }
        }));
    }
    let data_dir = unsafe { CStr::from_ptr(data_dir) }.to_string_lossy();
    let db_key = unsafe { CStr::from_ptr(db_key) }.to_string_lossy();
    json_to_c_string(init_mobile_core(&data_dir, Some(&db_key)))
}

/// Registers the mobile host event callback.
///
/// Passing `None` unregisters the callback. The callback receives a pointer
/// that is valid only for the duration of the call, so platform hosts must copy
/// the JSON string before returning.
#[unsafe(no_mangle)]
pub extern "C" fn meron_core_register_event_callback(
    callback: Option<EventCallback>,
    user_data: *mut c_void,
) {
    let mut sink = EVENT_SINK.lock().unwrap();
    *sink = callback.map(|callback| EventSink {
        callback,
        user_data: user_data as usize,
    });
}

/// Emits the initial ready event through the registered callback.
///
/// Mobile hosts call this after registering their callback to verify event
/// delivery before issuing commands. Later extraction work will route all core
/// events through the same sink.
#[unsafe(no_mangle)]
pub extern "C" fn meron_core_emit_ready_event() -> bool {
    emit_event("ready", ready_event())
}

/// Frees strings returned from Meron core FFI functions.
///
/// # Safety
///
/// `ptr` must be either null or a pointer returned by this library from a
/// function documented as returning an owned C string. Passing any other pointer
/// is undefined behavior.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meron_core_string_free(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    unsafe {
        drop(CString::from_raw(ptr));
    }
}

fn json_to_c_string(value: serde_json::Value) -> *mut c_char {
    match CString::new(value.to_string()) {
        Ok(s) => s.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

/// Which data dir's store is ready for commands. Held across the upgrade, so
/// everything that needs the store waits here instead of racing the migration on
/// a second connection.
static STORE_PREPARED: Mutex<Option<String>> = Mutex::new(None);
/// Whether [`prepare_mobile_store`] is upgrading the store right now, for
/// `core.status`, which must answer without waiting on it.
static STORE_UPGRADING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Everything a host needs to set up without touching the store: safe on a main
/// thread, where a migration would stall the launch until the OS kills it and
/// rolls the migration back. The first command prepares the store.
fn configure_mobile_core(data_dir: &str, db_key: Option<&str>) -> serde_json::Value {
    let data_dir = data_dir.trim();
    if data_dir.is_empty() {
        return serde_json::json!({ "error": { "message": "data_dir is required" } });
    }
    let db_key = db_key.map(str::trim).unwrap_or_default();
    // Checked before it is published: a malformed key would otherwise surface
    // only as each command's failure to open the store.
    if !db_key.is_empty() && !crate::secrets::is_hex_key(db_key) {
        return serde_json::json!({
            "error": { "message": "db_key must be 64 hex characters" }
        });
    }
    crate::parse::configure_mobile_secure_media(std::path::Path::new(data_dir));
    *MOBILE_CONFIG.lock().unwrap() = Some(MobileConfig {
        data_dir: data_dir.to_string(),
        db_key: db_key.to_string(),
    });
    // Publish the key so `with_mobile_db` opens the encrypted store. An empty
    // key (unkeyed init) leaves the store plaintext.
    crate::protocol::set_mobile_db_key(if db_key.is_empty() {
        None
    } else {
        Some(db_key.to_string())
    });
    // Route core logs to the platform over the event channel; the host forwards
    // `log` events to os_log / Logcat. Without this the core's logs (which use
    // `eprintln!` on desktop) are invisible on device.
    crate::log::set_sink(Box::new(|level, tag, message| {
        let _ = emit_event(
            "log",
            json!({ "level": level.as_str(), "tag": tag, "message": message }),
        );
    }));
    // A panic unwinding out of an `extern "C"` entry point aborts the process,
    // so the host never sees a Kotlin/Swift exception. The hook runs first and
    // gets the panic into the diagnostic log before the abort.
    crate::log::install_panic_hook();
    serde_json::json!({
        "ok": true,
        "protocol": PROTOCOL_VERSION,
        "data_dir": data_dir,
    })
}

/// [`configure_mobile_core`] plus the store, for hosts already off the main
/// thread that want it ready before their first command.
fn init_mobile_core(data_dir: &str, db_key: Option<&str>) -> serde_json::Value {
    let configured = configure_mobile_core(data_dir, db_key);
    if configured.get("error").is_none() {
        prepare_mobile_store(data_dir.trim());
    }
    configured
}

/// Upgrade the store and load what commands assume is loaded. Once per process
/// and data dir; every command comes through here, so none can run ahead of it,
/// and a failure is retried by the next one, which then reports its own error.
fn prepare_mobile_store(data_dir: &str) {
    let mut prepared = STORE_PREPARED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if prepared.as_deref() == Some(data_dir) {
        return;
    }
    let db_path = Path::new(data_dir).join("meron.db");
    let key = crate::protocol::mobile_db_key();
    let opened = crate::store::open_at_notifying(&db_path, key.as_deref(), || {
        STORE_UPGRADING.store(true, Ordering::SeqCst);
    });
    STORE_UPGRADING.store(false, Ordering::SeqCst);
    let conn = match opened {
        Ok(conn) => conn,
        Err(err) => {
            crate::mlog!(crate::log::Level::Warn, "store", "prepare: {err:#}");
            return;
        }
    };
    // Publish the app-wide proxy before any command can open a socket. Mobile
    // has stateless command paths that connect without ever building an Engine
    // (background syncs, one-off sends).
    if let Err(err) = crate::proxy::load_global(&conn) {
        crate::mlog!(crate::log::Level::Warn, "store", "proxy: {err:#}");
    }
    drop(conn);
    *prepared = Some(data_dir.to_string());
    drop(prepared);
    // List cards name attachments from a column older caches lack. Fill it on
    // its own connection, a batch at a time, so commands opening the store in
    // the meantime only ever wait on one short transaction. Once per process.
    static FILES_BACKFILL_STARTED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    if !FILES_BACKFILL_STARTED.swap(true, Ordering::SeqCst) {
        let data_dir = data_dir.to_string();
        std::thread::spawn(move || {
            let result = crate::protocol::with_mobile_db(&data_dir, |conn| {
                while !crate::store::backfill_files_batch(
                    &conn,
                    crate::engine::FILES_BACKFILL_BATCH,
                )
                .map_err(|err| format!("{err:#}"))?
                {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Ok(json!({ "ok": true }))
            });
            if let Err(err) = result {
                crate::mlog!(
                    crate::log::Level::Warn,
                    "store",
                    "attachment backfill: {err}"
                );
            }
        });
    }
}

fn invoke_mobile_request_json(request: &str) -> serde_json::Value {
    let data_dir = MOBILE_CONFIG
        .lock()
        .unwrap()
        .as_ref()
        .map(|config| config.data_dir.clone());
    // Neither needs the store, and they are what a host can ask while it waits.
    let req = serde_json::from_str::<Request>(request).ok();
    let method = req.as_ref().map(|req| req.method.as_str());
    if method == Some("core.status") {
        let migrating = STORE_UPGRADING.load(Ordering::SeqCst);
        return json!({ "id": req.map(|req| req.id), "result": { "migrating": migrating } });
    }
    // Asked, and answered, before anything opens the store: one a newer Meron
    // last used waits for the user's choice.
    if let (Some(data_dir), Some(req)) = (data_dir.as_deref(), req.as_ref())
        && matches!(req.method.as_str(), "store.checkNewer" | "store.openNewer")
    {
        return match newer_store_request(data_dir, req) {
            Ok(result) => json!({ "id": req.id, "result": result }),
            Err(err) => json!({ "id": req.id, "error": { "message": format!("{err:#}") } }),
        };
    }
    if method != Some("ping")
        && let Some(data_dir) = data_dir.as_deref()
    {
        prepare_mobile_store(data_dir);
    }
    if let Some(req) = req.as_ref()
        && req.method.starts_with("sync.")
    {
        return match dispatch_mobile_sync(current_engine().as_deref(), req) {
            Ok(result) => json!({ "id": req.id, "result": result }),
            Err(message) => json!({ "id": req.id, "error": { "message": message } }),
        };
    }
    if let Some(data_dir) = data_dir.as_deref()
        && let Some(req) = req.as_ref()
        && req.method.starts_with("chat.")
    {
        let run = crate::ffi_chat::run(data_dir, &req.method, &req.params);
        return match engine_block_on(run) {
            Ok(result) => json!({ "id": req.id, "result": result }),
            Err(message) => json!({ "id": req.id, "error": { "message": message } }),
        };
    }
    if let Some(data_dir) = data_dir.as_deref()
        && let Some(req) = req.as_ref()
        && matches!(
            req.method.as_str(),
            "watch.start" | "watch.stop" | "engine.foreground" | "engine.background"
        )
    {
        let result = match req.method.as_str() {
            "engine.foreground" => engine_foreground(),
            "engine.background" => engine_background(),
            _ => dispatch_mobile_watch_request(data_dir, req),
        };
        return match result {
            Ok(result) => json!({ "id": req.id, "result": result }),
            Err(message) => json!({ "id": req.id, "error": { "message": message } }),
        };
    }
    let response = invoke_mobile_protocol_json(request, data_dir.as_deref());
    // The session's watches start as the app comes to the front. An account
    // added, signed in to again or resumed while it is there needs its own now,
    // or new mail would show only after the app was left and opened again.
    // Its connections start afresh: a new password or server is used at once,
    // and those of a paused account close.
    if let Some(req) = req.as_ref()
        && changes_watches(&req.method)
        && response.get("error").is_none()
        && let Some(data_dir) = data_dir
    {
        let account = response["result"]["account"]["id"]
            .as_str()
            .map(str::to_string)
            .or_else(|| req_account_id(&req.params).ok());
        std::thread::spawn(move || {
            refresh_sync_watches(&data_dir, &account.into_iter().collect());
        });
    }
    response
}

/// Commands after which an account is watched otherwise, or not any more.
fn changes_watches(method: &str) -> bool {
    matches!(
        method,
        "account.addPassword"
            | "account.addOAuth"
            | "account.exchangeOAuthCode"
            | "account.setPaused"
    )
}

fn dispatch_mobile_sync(engine: Option<&Engine>, req: &Request) -> Result<Value, String> {
    let engine = engine.ok_or_else(|| "device sync requires the foreground".to_string())?;
    let service = engine
        .sync_service
        .get()
        .ok_or_else(|| "device sync unavailable".to_string())?;
    engine_block_on(dispatch_command(
        service,
        Platform::Mobile,
        &req.method,
        &req.params,
    ))
}

/// `store.checkNewer`: `{"newerSchema": {"found", "supported"}}` when a newer
/// Meron last used the store and the user hasn't chosen to open it anyway,
/// else `{"newerSchema": null}`. `store.openNewer` (`{"backup": bool, "found": n}`): copy
/// the store beside itself first when asked, then record the choice, so every
/// open takes the store as it is; answers with the copies made.
fn newer_store_request(data_dir: &str, req: &Request) -> anyhow::Result<serde_json::Value> {
    // One choice at a time (each window of an iPad asks): the check that the
    // store still waits on it, the copy and the acceptance happen together,
    // so no copy is taken of a store another window has opened meanwhile.
    static CHOOSING: Mutex<()> = Mutex::new(());
    let _choosing = CHOOSING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let db_path = Path::new(data_dir).join("meron.db");
    let key = crate::protocol::mobile_db_key();
    if req.method == "store.checkNewer" {
        let newer = crate::store::check_newer_schema_at(&db_path, key.as_deref());
        return Ok(json!({
            "newerSchema": newer.map(|newer| json!({
                "found": newer.found,
                "supported": newer.supported,
            })),
        }));
    }
    let backup = req
        .params
        .get("backup")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    // Copied only while the store still waits on the choice, when nothing can
    // have it open. Once it doesn't (another window chose first), it may be in
    // use, and a file copy of a live database is no backup.
    let waiting = crate::store::check_newer_schema_at(&db_path, key.as_deref()).is_some();
    let backups = if backup && waiting {
        crate::store::backup_database_files(&db_path)?
            .into_iter()
            .map(|path| path.display().to_string())
            .collect()
    } else {
        Vec::new()
    };
    // The schema the user was asked about; a store an even newer Meron has
    // touched since is asked about again.
    let shown = req
        .params
        .get("found")
        .and_then(serde_json::Value::as_i64)
        .or_else(|| {
            crate::store::check_newer_schema_at(&db_path, key.as_deref()).map(|newer| newer.found)
        });
    if let Some(shown) = shown {
        crate::store::accept_newer_schema_at(&db_path, key.as_deref(), shown)?;
    }
    // The host's launch-time foreground request failed on the refused store.
    if FOREGROUND_WANTED.load(Ordering::SeqCst)
        && crate::store::check_newer_schema_at(&db_path, key.as_deref()).is_none()
        && let Err(err) = start_foreground()
    {
        crate::mlog!(
            crate::log::Level::Warn,
            "store",
            "foreground after accepting: {err}"
        );
    }
    // The host went to the background while that started: park it again.
    if !FOREGROUND_WANTED.load(Ordering::SeqCst) && FOREGROUND_SESSION.load(Ordering::SeqCst) {
        let _ = engine_background();
    }
    Ok(json!({ "backups": backups }))
}

fn event_envelope(name: &str, detail: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "event": name, "detail": detail })
}

pub(crate) fn emit_event(name: &str, detail: serde_json::Value) -> bool {
    let sink = *EVENT_SINK.lock().unwrap();
    let Some(sink) = sink else {
        return false;
    };
    let Ok(event_json) = CString::new(event_envelope(name, detail).to_string()) else {
        return false;
    };
    unsafe {
        (sink.callback)(event_json.as_ptr(), sink.user_data as *mut c_void);
    }
    true
}

fn dispatch_mobile_watch_request(data_dir: &str, req: &Request) -> Result<Value, String> {
    let account = req_account_id(&req.params)?;
    let folder =
        canon_folder(&req_str(&req.params, "folder").unwrap_or_else(|_| "INBOX".to_string()));
    match req.method.as_str() {
        "watch.start" => {
            let _ownership = WATCH_OWNERSHIP.lock().unwrap();
            let result = start_mobile_idle_watch(data_dir, account.clone(), folder.clone())?;
            // The host (the live-push service) now counts on this watch, even
            // one `engine.foreground` started first; going to the background
            // must not stop it.
            if watch_is_running(&result) {
                set_watch_interest(&HOST_WATCHES, &account, &folder, true);
                ensure_notify_poller(data_dir);
            }
            Ok(result)
        }
        "watch.stop" => {
            let _ownership = WATCH_OWNERSHIP.lock().unwrap();
            set_watch_interest(&HOST_WATCHES, &account, &folder, false);
            // The open app keeps the watches its foreground session wants.
            if watch_interest(&ENGINE_OWNED_WATCHES, &account, &folder) {
                return Ok(json!({ "ok": true, "stopped": false }));
            }
            stop_mobile_idle_watch(&account, &folder)
        }
        _ => Err(format!("unknown watch method: {}", req.method)),
    }
}

fn watch_key(account: &str, folder: &str) -> String {
    format!("{account}\n{folder}")
}

pub(crate) fn mobile_db(data_dir: &str) -> Result<rusqlite::Connection, String> {
    let db_path = Path::new(data_dir.trim()).join("meron.db");
    match mobile_db_key() {
        Some(key) => crate::store::open_at_keyed(&db_path, &key),
        None => crate::store::open_at(&db_path),
    }
    .map_err(|err| format!("{err:#}"))
}

fn start_mobile_idle_watch(
    data_dir: &str,
    account: String,
    folder: String,
) -> Result<Value, String> {
    {
        let conn = mobile_db(data_dir)?;
        if is_rss_account(&conn, &account)? {
            return Ok(json!({ "ok": true, "rss": true }));
        }
        if crate::store::account_paused(&conn, &account).map_err(|err| format!("{err:#}"))? {
            return Ok(json!({ "ok": true, "paused": true }));
        }
        let creds = load_mobile_account_creds(&conn, &account)?;
        if account_needs_reconnect(&creds) {
            return Err(format!("account needs reconnect: {account}"));
        }
    }

    let key = watch_key(&account, &folder);
    let mut watches = MOBILE_IDLE_WATCHES.lock().unwrap();
    let watches = watches.get_or_insert_with(HashMap::new);
    if watches.contains_key(&key) {
        return Ok(json!({ "ok": true, "already": true }));
    }
    let stop = Arc::new(AtomicBool::new(false));
    watches.insert(key, stop.clone());
    let data_dir = data_dir.to_string();
    std::thread::Builder::new()
        .name(format!("meron-idle-{account}-{folder}"))
        .spawn({
            let account = account.clone();
            let folder = folder.clone();
            move || mobile_idle_thread(data_dir, account, folder, stop)
        })
        .map_err(|err| format!("spawn idle watcher: {err}"))?;
    Ok(json!({ "ok": true, "already": false }))
}

fn stop_mobile_idle_watch(account: &str, folder: &str) -> Result<Value, String> {
    let key = watch_key(account, folder);
    let removed = MOBILE_IDLE_WATCHES
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|watches| watches.remove(&key));
    if let Some(stop) = removed.as_ref() {
        stop.store(true, Ordering::SeqCst);
    }
    Ok(json!({ "ok": true, "stopped": removed.is_some() }))
}

fn mobile_idle_thread(data_dir: String, account: String, folder: String, stop: Arc<AtomicBool>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            emit_event(
                "error",
                json!({ "message": format!("idle runtime: {err}") }),
            );
            return;
        }
    };
    runtime.block_on(async {
        let mut failures = 0;
        while !stop.load(Ordering::SeqCst) {
            let began = std::time::Instant::now();
            match mobile_idle_once(&data_dir, &account, &folder, &stop).await {
                Ok(WatchEnd::Stopped) => {}
                Ok(WatchEnd::Paused) => wait_unless_stopped(&stop, PAUSED_WATCH_RECHECK).await,
                Err(err) => {
                    if let Some((name, detail)) =
                        crate::engine::needs_reconnect_event(&account, &err)
                    {
                        emit_event(name, detail);
                    }
                    emit_event(
                        "error",
                        json!({ "message": format!("idle {account}/{folder}: {err:#}") }),
                    );
                    // One that held for a while is a dropped connection, not a
                    // server that can't be reached.
                    if began.elapsed() >= Duration::from_secs(60) {
                        failures = 0;
                    }
                    wait_unless_stopped(&stop, idle_retry_delay(failures)).await;
                    failures += 1;
                }
            }
        }
        // Only our own entry: a stop followed by a quick restart leaves a
        // replacement watcher under the same key, which must stay findable.
        if let Some(watches) = MOBILE_IDLE_WATCHES.lock().unwrap().as_mut() {
            let key = watch_key(&account, &folder);
            if watches
                .get(&key)
                .is_some_and(|current| Arc::ptr_eq(current, &stop))
            {
                watches.remove(&key);
            }
        }
    });
}

/// Why a watch ended without an error.
#[derive(Debug, PartialEq)]
enum WatchEnd {
    Stopped,
    /// The account is paused: it is watched again once it no longer is.
    Paused,
}

/// How often a watch looks whether its account is still paused. The app stops
/// the watches of an account paused in its settings; this is for one paused
/// elsewhere, by device sync.
const PAUSED_WATCH_RECHECK: Duration = Duration::from_secs(60);

/// The wait after `failures` failed connections in a row: a phone may be
/// offline for hours.
fn idle_retry_delay(failures: u32) -> Duration {
    Duration::from_secs((15u64 << failures.min(5)).min(300))
}

async fn wait_unless_stopped(stop: &AtomicBool, wait: Duration) {
    let _ = tokio::time::timeout(wait, wait_for_mobile_watch_stop(stop)).await;
}

fn mobile_account_paused(data_dir: &str, account: &str) -> anyhow::Result<bool> {
    let conn = mobile_db(data_dir).map_err(|err| anyhow::anyhow!(err))?;
    Ok(crate::store::account_paused(&conn, account).unwrap_or(false))
}

async fn mobile_idle_once(
    data_dir: &str,
    account: &str,
    folder: &str,
    stop: &AtomicBool,
) -> anyhow::Result<WatchEnd> {
    if mobile_account_paused(data_dir, account)? {
        return Ok(WatchEnd::Paused);
    }
    // IDLE used to load the stored credentials directly and authenticate before
    // entering the normal Engine sync path. An expired browser-flow OAuth token
    // therefore failed the connection before Engine::ensure_valid_creds could
    // refresh it. Use the same credential path as every other live IMAP op.
    // Platform-managed Android Gmail is refreshed by the host before it invokes
    // engine.foreground/watch.start; ensure_valid_creds then picks up that token.
    let engine = engine_for(data_dir).map_err(|err| anyhow::anyhow!(err))?;
    let creds = engine.ensure_valid_creds(account).await?;
    if account_needs_reconnect(&creds) {
        anyhow::bail!("account needs reconnect: {account}");
    }
    let mut session = engine.connect(account, &creds).await?;
    session.select(folder).await?;
    crate::mlog!(
        crate::log::Level::Info,
        "idle",
        "{account}/{folder}: connected"
    );
    mobile_sync_and_notify(data_dir, account, folder).await?;

    // Updates sent outside the IDLE wait are only queued here; see imap::idle.
    // What SELECT and the catch-up sync covered is already stale.
    let unsolicited = session.unsolicited_responses.clone();
    crate::imap::idle::drain_mailbox_changes(&unsolicited);

    while !stop.load(Ordering::SeqCst) {
        let mut handle = session.idle();
        handle.init().await?;
        // A change announced while IDLE was starting needs no wait.
        let pushed = crate::imap::idle::drain_mailbox_changes(&unsolicited)
            || tokio::select! {
                biased;
                // Stopped: give the connection back now, without waiting for
                // DONE. A quiet mailbox would otherwise hold it until the IDLE
                // timeout, alongside whatever watch replaced this one.
                _ = wait_for_mobile_watch_stop(stop) => return Ok(WatchEnd::Stopped),
                pushed = crate::imap::idle::wait_for_push(&mut handle, crate::imap::idle::IDLE_CYCLE) => pushed?,
            };
        session = handle.done().await?;
        // Drain even after a push, so a change queued with it is not taken
        // for a fresh one next cycle.
        let announced = crate::imap::idle::drain_mailbox_changes(&unsolicited);
        // Paused since: neither synced nor notified of.
        if mobile_account_paused(data_dir, account)? {
            return Ok(WatchEnd::Paused);
        }
        if pushed || announced {
            let how = if pushed {
                "push"
            } else {
                "update outside IDLE"
            };
            crate::mlog!(
                crate::log::Level::Info,
                "idle",
                "{account}/{folder}: woken by {how}"
            );
            mobile_sync_and_notify(data_dir, account, folder).await?;
        } else {
            // Ask the server directly whether it skipped announcing mail.
            let known = mobile_db(data_dir)
                .ok()
                .and_then(|conn| crate::store::get_folder_state(&conn, account, folder).ok())
                .flatten();
            let check = crate::imap::idle::missed_arrivals(&mut session, folder, known);
            if tokio::time::timeout(Duration::from_secs(30), check)
                .await
                .map_err(|_| anyhow::anyhow!("missed-mail check timed out"))??
            {
                crate::mlog!(
                    crate::log::Level::Info,
                    "idle",
                    "{account}/{folder}: found a change IDLE never announced"
                );
                mobile_sync_and_notify(data_dir, account, folder).await?;
            } else {
                crate::mlog!(
                    crate::log::Level::Debug,
                    "idle",
                    "{account}/{folder}: cycle ended quietly"
                );
            }
        }
    }
    Ok(WatchEnd::Stopped)
}

/// Resolves once a watch's stop flag is set. The flag is a plain atomic set
/// from other threads, so it is checked on a short tick.
async fn wait_for_mobile_watch_stop(stop: &AtomicBool) {
    while !stop.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

async fn mobile_sync_and_notify(data_dir: &str, account: &str, folder: &str) -> anyhow::Result<()> {
    let data_dir_owned = data_dir.to_string();
    let account_owned = account.to_string();
    let folder_owned = folder.to_string();
    let sync = tokio::task::spawn_blocking(move || {
        sync_mobile_folder(&data_dir_owned, &account_owned, &folder_owned)
    })
    .await?
    .map_err(|err| anyhow::anyhow!(err))?;
    emit_mobile_sync_result(account, folder, &sync);
    Ok(())
}

/// `mail.newMessages` detail for `headers` (the arrivals from
/// [`mobile_new_unread_inbox_messages`]). Shared by the IDLE watch event and the
/// `mail.sync` response so background workers — which have no live event
/// listener — can notify from the response alone.
pub(crate) fn mobile_new_messages_detail(
    data_dir: &str,
    account: &str,
    folder: &str,
    headers: &[crate::imap::MessageHeader],
) -> Option<Value> {
    let account_name = mobile_account_label(data_dir, account);
    let muted = mobile_account_muted(data_dir, account);
    let conn = mobile_db(data_dir).ok()?;
    crate::mail_model::new_messages_detail(&conn, account, &account_name, folder, muted, headers)
}

/// Inbox messages that arrived between the two `uid_next` snapshots and are
/// still unread, newest first; None when nothing new landed.
#[cfg(test)]
pub(crate) fn mobile_new_unread_inbox_messages(
    data_dir: &str,
    account: &str,
    uid_next_before: u32,
    uid_next_after: u32,
    synced_messages: &[crate::imap::MessageHeader],
) -> Option<Vec<crate::imap::MessageHeader>> {
    let conn = mobile_db(data_dir).ok()?;
    crate::store::new_unread_inbox_messages(
        &conn,
        account,
        uid_next_before,
        uid_next_after,
        synced_messages,
    )
    .ok()
    .flatten()
}

fn mobile_account_label(data_dir: &str, account: &str) -> String {
    let Ok(conn) = mobile_db(data_dir) else {
        return account.to_string();
    };
    crate::store::account_label(&conn, account)
}

fn mobile_account_muted(data_dir: &str, account: &str) -> bool {
    mobile_db(data_dir)
        .ok()
        .and_then(|conn| crate::store::account_muted(&conn, account).ok())
        .unwrap_or(false)
}

unsafe extern "C" fn android_event_callback(event_json: *const c_char, _user_data: *mut c_void) {
    if event_json.is_null() {
        return;
    }
    let Some(dispatcher) = ANDROID_EVENT_DISPATCHER.get() else {
        return;
    };
    let event_json = unsafe { CStr::from_ptr(event_json) }.to_string_lossy();
    let Ok(mut env) = dispatcher.vm.attach_current_thread() else {
        return;
    };
    let Ok(event) = env.new_string(event_json.as_ref()) else {
        return;
    };
    let event = JObject::from(event);
    let class = unsafe { JClass::from_raw(dispatcher.class.as_raw() as jni::sys::jclass) };
    let _ = env.call_static_method(
        class,
        "dispatchCoreEventFromNative",
        "(Ljava/lang/String;)V",
        &[JValue::Object(&event)],
    );
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

fn java_string(env: &JNIEnv, value: String) -> jstring {
    match env.new_string(value) {
        Ok(output) => output.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;
    use std::sync::Mutex;

    static CAPTURED_EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static EVENT_CALLBACK_TEST_LOCK: Mutex<()> = Mutex::new(());
    /// Held by tests that set or depend on the process-wide mobile config.
    static MOBILE_CONFIG_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn idle_retries_back_off_to_a_limit() {
        let waits: Vec<u64> = [0, 1, 2, 4, 5, 60]
            .into_iter()
            .map(|failures| idle_retry_delay(failures).as_secs())
            .collect();
        assert_eq!(waits, [15, 30, 60, 240, 300, 300]);
    }

    /// A paused account's watch says so, for its loop to wait: it used to come
    /// back at once, again and again.
    #[test]
    fn a_paused_account_is_not_watched() {
        let _config = MOBILE_CONFIG_TEST_LOCK.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("meron-paused-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let data_dir = dir.to_str().unwrap();
        {
            let conn = mobile_db(data_dir).unwrap();
            conn.execute(
                "INSERT INTO accounts(id, engine, provider, email, config)
                 VALUES('me', 'mail', 'custom', 'me@example.com', '{}')",
                [],
            )
            .unwrap();
            crate::store::set_account_pref(&conn, "me", "paused", true).unwrap();
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let stop = AtomicBool::new(false);
        let end = runtime
            .block_on(mobile_idle_once(data_dir, "me", "INBOX", &stop))
            .unwrap();
        assert_eq!(end, WatchEnd::Paused);
        let _ = std::fs::remove_dir_all(&dir);
    }

    unsafe extern "C" fn capture_event(event_json: *const c_char, _user_data: *mut c_void) {
        assert!(!event_json.is_null());
        let value = unsafe { CStr::from_ptr(event_json) }
            .to_string_lossy()
            .into_owned();
        CAPTURED_EVENTS.lock().unwrap().push(value);
    }

    unsafe fn take_owned_string(ptr: *mut c_char) -> String {
        assert!(!ptr.is_null());
        let value = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { meron_core_string_free(ptr) };
        value
    }

    #[test]
    fn ffi_exposes_protocol_version() {
        assert_eq!(meron_core_protocol_version(), PROTOCOL_VERSION);
    }

    #[test]
    fn ffi_ready_json_contains_protocol() {
        let raw = unsafe { take_owned_string(meron_core_ready_json()) };
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["protocol"], PROTOCOL_VERSION);
    }

    #[test]
    fn ffi_ping_json_contains_pong() {
        let raw = unsafe { take_owned_string(meron_core_ping_json()) };
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["pong"], true);
        assert_eq!(value["protocol"], PROTOCOL_VERSION);
    }

    #[test]
    fn ffi_invoke_json_wraps_ping() {
        let _guard = MOBILE_CONFIG_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let request = CString::new(r#"{"id":5,"method":"ping"}"#).unwrap();
        let raw = unsafe { take_owned_string(meron_core_invoke_json(request.as_ptr())) };
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["id"], 5);
        assert_eq!(value["result"]["pong"], true);
        assert_eq!(value["result"]["protocol"], PROTOCOL_VERSION);
    }

    #[test]
    fn ffi_invoke_json_handles_null() {
        let raw = unsafe { take_owned_string(meron_core_invoke_json(ptr::null())) };
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(value["error"]["message"].as_str().unwrap().contains("null"));
    }

    #[test]
    fn an_account_added_while_the_app_is_open_is_watched() {
        let _guard = MOBILE_CONFIG_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!("meron-added-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        configure_mobile_core(dir.to_str().unwrap(), None);
        FOREGROUND_SESSION.store(true, Ordering::SeqCst);
        let added = invoke_mobile_request_json(
            r#"{"id":1,"method":"account.addPassword","params":{"validate":false,"email":"new@example.com","imap_host":"127.0.0.1","imap_port":1,"smtp_host":"127.0.0.1","smtp_port":1,"username":"new@example.com","password":"secret","tls":true}}"#,
        );
        assert!(added.get("error").is_none(), "{added}");
        let account = added["result"]["account"]["id"].as_str().unwrap();
        let watched = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            watch_interest(&ENGINE_OWNED_WATCHES, account, "INBOX")
        });
        FOREGROUND_SESSION.store(false, Ordering::SeqCst);
        forget_deleted_folder_watch(account, "INBOX");
        std::fs::remove_dir_all(&dir).ok();
        assert!(watched);
    }

    #[test]
    fn ffi_init_json_records_mobile_data_dir() {
        let _guard = MOBILE_CONFIG_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let data_dir = CString::new("/tmp/meron-mobile-test").unwrap();
        let raw = unsafe { take_owned_string(meron_core_init_json(data_dir.as_ptr())) };
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["protocol"], PROTOCOL_VERSION);
        assert_eq!(value["data_dir"], "/tmp/meron-mobile-test");
        assert_eq!(
            *MOBILE_CONFIG.lock().unwrap(),
            Some(MobileConfig {
                data_dir: "/tmp/meron-mobile-test".to_string(),
                db_key: String::new(),
            })
        );
    }

    #[test]
    fn configuring_leaves_the_store_for_the_first_command() {
        let _guard = MOBILE_CONFIG_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!("meron-configure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let data_dir = dir.to_str().unwrap();
        let configured = configure_mobile_core(data_dir, None);
        assert_eq!(configured["ok"], true);
        assert!(!dir.join("meron.db").exists());

        let ping = invoke_mobile_request_json(r#"{"id":1,"method":"ping","params":{}}"#);
        assert_eq!(ping["result"]["pong"], true);
        let status = invoke_mobile_request_json(r#"{"id":2,"method":"core.status","params":{}}"#);
        assert_eq!(status["result"]["migrating"], false);
        assert!(!dir.join("meron.db").exists());

        invoke_mobile_request_json(r#"{"id":3,"method":"account.list","params":{}}"#);
        assert!(dir.join("meron.db").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_malformed_key_is_refused_before_it_is_published() {
        let _guard = MOBILE_CONFIG_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let configured = configure_mobile_core("/tmp/meron-mobile-test", Some("not-a-key"));
        assert!(
            configured["error"]["message"]
                .as_str()
                .unwrap()
                .contains("64 hex")
        );
        assert!(!configured.to_string().contains("not-a-key"));
    }

    #[test]
    fn a_newer_store_waits_for_the_users_choice() {
        let _guard = MOBILE_CONFIG_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!("meron-newer-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let data_dir = dir.to_str().unwrap();
        configure_mobile_core(data_dir, None);
        let check =
            || invoke_mobile_request_json(r#"{"id":1,"method":"store.checkNewer","params":{}}"#);
        // No store yet, then a current one: nothing to ask.
        assert!(check()["result"]["newerSchema"].is_null());
        assert!(!dir.join("meron.db").exists(), "the check created nothing");
        invoke_mobile_request_json(r#"{"id":2,"method":"account.list","params":{}}"#);
        assert!(check()["result"]["newerSchema"].is_null());

        let newer = crate::store::check_newer_schema_at(dir.join("meron.db"), None);
        assert_eq!(newer, None);
        {
            let conn = rusqlite::Connection::open(dir.join("meron.db")).unwrap();
            conn.pragma_update(None, "user_version", 9_999).unwrap();
        }
        assert_eq!(check()["result"]["newerSchema"]["found"], 9_999);

        let opened = invoke_mobile_request_json(
            r#"{"id":3,"method":"store.openNewer","params":{"backup":true}}"#,
        );
        let backups = opened["result"]["backups"].as_array().unwrap();
        assert_eq!(backups.len(), 1);
        assert!(Path::new(backups[0].as_str().unwrap()).exists());
        assert!(check()["result"]["newerSchema"].is_null());
        // Another window choosing after this one: the store may be in use by
        // now, so nothing is copied.
        let again = invoke_mobile_request_json(
            r#"{"id":4,"method":"store.openNewer","params":{"backup":true,"found":9999}}"#,
        );
        assert_eq!(again["result"]["backups"].as_array().unwrap().len(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ffi_mobile_sync_commands_require_webdav_and_a_foreground_session() {
        struct TestHost;
        impl crate::engine::EngineHost for TestHost {
            fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
                crate::store::open_at(":memory:")
            }

            fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut crate::imap::Creds) {}

            fn store_secret(
                &self,
                _: &rusqlite::Connection,
                _: &str,
                _: &crate::secrets::Secrets,
            ) -> anyhow::Result<()> {
                Ok(())
            }
        }
        let engine = Arc::new(Engine::new(Box::new(TestHost)).unwrap());
        let service = {
            let _runtime = engine_runtime().unwrap().enter();
            engine
                .sync_service
                .get_or_init(|| SyncService::start(&engine, Platform::Mobile))
        };
        service.set_foreground(true);
        let call = |method: &str, params: Value| {
            let req = Request {
                id: 7,
                method: method.into(),
                params,
            };
            match dispatch_mobile_sync(Some(&engine), &req) {
                Ok(result) => json!({"result": result}),
                Err(message) => json!({"error": {"message": message}}),
            }
        };
        assert_eq!(call("sync.status", json!({}))["result"]["enabled"], false);
        assert_eq!(
            call("sync.devices", json!({}))["result"],
            json!({"devices": []})
        );
        assert_eq!(
            call("sync.accounts_directory", json!({}))["result"],
            json!({"accounts": []})
        );
        let params = json!({"choices": {"passwords": true, "scope": {
            "all": false, "accounts": ["mobile@example.test"]
        }}});
        let saved = call("sync.set_choices", params.clone());
        assert_eq!(saved["result"]["choices"]["passwords"], true);
        assert_eq!(
            saved["result"]["choices"]["scope"],
            params["choices"]["scope"]
        );
        assert_eq!(call("sync.get_choices", json!({})), saved);
        let enable = call(
            "sync.enable",
            json!({"device_name":"Phone", "folder_path": "/fixture/sync"}),
        );
        assert!(
            enable["error"]["message"]
                .as_str()
                .unwrap()
                .contains("WebDAV")
        );
        let join = call(
            "sync.join",
            json!({
                "device_name": "Phone",
                "payload": {
                    "location": {"type": "folder"},
                    "group_id": "0123456789abcdef0123456789abcdef",
                    "invite_id": "0123456789abcdef0123456789abcdef",
                    "secret": "AAAAAAAAAAAAAAAAAAAAAA"
                }
            }),
        );
        assert!(
            join["error"]["message"]
                .as_str()
                .unwrap()
                .contains("folder")
        );
        assert_eq!(call("sync.disable", json!({}))["result"]["enabled"], false);
        service.set_foreground(false);
        let background = call("sync.now", json!({}));
        assert!(
            background["error"]["message"]
                .as_str()
                .unwrap()
                .contains("foreground")
        );
    }

    #[test]
    fn mobile_host_round_trips_device_sync_secrets_without_account_rows() -> anyhow::Result<()> {
        use crate::{engine::EngineHost, secrets::Secrets};

        let db = crate::store::open_at(":memory:")?;
        let host = MobileHost {
            data_dir: String::new(),
        };
        assert!(!host.uses_keychain());
        for id in ["__meron_sync_fixture__", "__meron_sync_webdav_fixture__"] {
            let secret = Secrets {
                password: "fictional sync secret".into(),
                ..Default::default()
            };
            host.store_secret(&db, id, &secret)?;
            assert_eq!(host.load_sync_secret(&db, id)?.password, secret.password);
            host.delete_secret(&db, id)?;
            assert!(host.load_sync_secret(&db, id)?.password.is_empty());
        }
        Ok(())
    }

    #[test]
    fn ffi_init_json_rejects_missing_data_dir() {
        let data_dir = CString::new("  ").unwrap();
        let raw = unsafe { take_owned_string(meron_core_init_json(data_dir.as_ptr())) };
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains("data_dir")
        );
    }

    #[test]
    fn ffi_init_json_handles_null() {
        let raw = unsafe { take_owned_string(meron_core_init_json(ptr::null())) };
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(value["error"]["message"].as_str().unwrap().contains("null"));
    }

    #[test]
    fn ffi_free_accepts_null() {
        unsafe { meron_core_string_free(ptr::null_mut()) };
    }

    #[test]
    fn ffi_ready_event_reaches_registered_callback() {
        let _guard = EVENT_CALLBACK_TEST_LOCK.lock().unwrap();
        CAPTURED_EVENTS.lock().unwrap().clear();
        meron_core_register_event_callback(None, ptr::null_mut());
        meron_core_register_event_callback(Some(capture_event), ptr::null_mut());
        assert!(meron_core_emit_ready_event());
        meron_core_register_event_callback(None, ptr::null_mut());

        let events = CAPTURED_EVENTS.lock().unwrap();
        assert_eq!(events.len(), 1);
        let value: serde_json::Value = serde_json::from_str(&events[0]).unwrap();
        assert_eq!(value["event"], "ready");
        assert_eq!(value["detail"]["protocol"], PROTOCOL_VERSION);
    }

    #[test]
    fn ffi_ready_event_reports_false_without_callback() {
        let _guard = EVENT_CALLBACK_TEST_LOCK.lock().unwrap();
        meron_core_register_event_callback(None, ptr::null_mut());
        CAPTURED_EVENTS.lock().unwrap().clear();
        assert!(!meron_core_emit_ready_event());
    }

    #[test]
    fn watch_interest_is_tracked_once_per_folder_and_side() {
        let app: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
        let host: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
        assert!(set_watch_interest(&app, "acc", "Work", true));
        // Foregrounding again must not double-count the same watch.
        assert!(!set_watch_interest(&app, "acc", "Work", true));
        assert!(set_watch_interest(&host, "acc", "Work", true));

        // The host letting go leaves the open app's interest in place.
        assert!(set_watch_interest(&host, "acc", "Work", false));
        assert!(!watch_interest(&host, "acc", "Work"));
        assert!(watch_interest(&app, "acc", "Work"));
        assert!(!watch_interest(&app, "acc", "Other"));
        assert!(set_watch_interest(&app, "acc", "Work", false));
        assert!(!set_watch_interest(&app, "acc", "Work", false));
    }
}
