//! OS keychain storage for per-account secrets (IMAP password + OAuth tokens).
//!
//! Secrets live in the platform keychain — Keychain on macOS, Credential Manager
//! on Windows, and the Secret Service (D-Bus, e.g. gnome-keyring) on native Linux.
//! Inside Flatpak, oo7 uses the Secret portal to encrypt an app-private keyring.
//! One entry per account holds a JSON blob; non-secret connection metadata (host,
//! port, user, ...) stays in SQLite.

use anyhow::{Context, Result};
use keyring::Entry;
use serde::{Deserialize, Serialize};

use crate::imap::Creds;

// OS keychain service name, matching the app name.
const SERVICE: &str = "meron";

// Reserved keychain "account" holding the SQLCipher key for the local store.
// The leading underscores keep it out of the real per-account id namespace.
const DB_KEY_ACCOUNT: &str = "__meron_db_key__";

// Reserved keychain "account" holding the meronpan localhost MCP bearer token.
const MERONPAN_TOKEN_ACCOUNT: &str = "__meron_meronpan_token__";

/// How every name starts that Meron keeps something of its own under.
const RESERVED_PREFIX: &str = "__meron_";

/// Whether `account` is such a name, which no account may have. In any case,
/// as Credential Manager ignores it.
pub fn is_reserved(account: &str) -> bool {
    account
        .trim()
        .get(..RESERVED_PREFIX.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(RESERVED_PREFIX))
}

#[derive(Default, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Secrets {
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
}

impl Secrets {
    /// Pull the secret-bearing fields out of a fully-populated `Creds`.
    pub fn from_creds(c: &Creds) -> Self {
        Secrets {
            password: c.password.clone(),
            access_token: c.access_token.clone().filter(|s| !s.is_empty()),
            refresh_token: c.refresh_token.clone().filter(|s| !s.is_empty()),
        }
    }

    /// Overlay these secrets onto a `Creds` loaded from the (secret-free) store.
    pub fn apply_to(&self, c: &mut Creds) {
        c.password = self.password.clone();
        c.access_token = self.access_token.clone();
        c.refresh_token = self.refresh_token.clone();
    }

    pub fn is_empty(&self) -> bool {
        self.password.is_empty()
            && self.access_token.as_deref().unwrap_or("").is_empty()
            && self.refresh_token.as_deref().unwrap_or("").is_empty()
    }
}

/// `MERON_KEYRING` escape hatches, all opt-in and none set in normal use:
///
///   * `off` — no keychain at all: operations become no-ops and `load` returns
///     empty secrets (tests/headless CI). Within a single sidecar run secrets
///     stay in memory, so only cross-restart persistence is lost.
///   * `service` — force the D-Bus Secret Service even inside Flatpak, for
///     sandboxes that can reach the host service directly.
///   * `file` — force the local file keyring, skipping D-Bus entirely. The
///     supported workaround when a desktop has no working secret storage. On
///     macOS, skips the Keychain for the same file keyring: the web version
///     sets it, as a server may have no login keychain to unlock.
fn keyring_disabled() -> bool {
    std::env::var_os("MERON_KEYRING").is_some_and(|v| v == "off")
}

/// With the keychain `off`, what [`store`] keeps for the rest of this run.
/// Account secrets also live on in the engine's in-memory credentials, but an
/// alias's SMTP password is only ever read back from here.
static MEMORY: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Secrets>>> =
    std::sync::LazyLock::new(Default::default);

// Linux talks to the keychain through `backend_*` below, which builds its own
// entries inside the timeout wrapper.
#[cfg(not(target_os = "linux"))]
fn entry(account: &str) -> Result<Entry> {
    Entry::new(SERVICE, account).with_context(|| format!("open keychain entry for {account}"))
}

// ---- Windows blob chunking --------------------------------------------------
//
// Credential Manager caps one credential blob at CRED_MAX_CREDENTIAL_BLOB_SIZE
// (2560 bytes, i.e. 1280 UTF-16 units). A Microsoft OAuth pair alone is bigger
// than that — Google's fits, which is why only Outlook/Hotmail accounts failed
// to connect. Oversized blobs are therefore split across numbered companion
// entries, with the main entry holding a marker naming the chunk count. Blobs
// that fit are still written verbatim, so existing entries keep loading.
//
// An update writes its chunks under the *other* generation and only then swings
// the marker, so the generation the marker points at is never edited in place: a
// write that fails partway leaves the previous secrets intact and readable.

/// Chunk payload size, in UTF-16 units, kept under the 1280-unit platform cap.
const CHUNK_UTF16: usize = 1200;

/// Hard cap on chunks per generation — ~38K of secrets, far past the few
/// kilobytes an OAuth pair needs. Cleanup sweeps this whole range instead of
/// stopping at the first missing index, so a delete that failed earlier cannot
/// hide the chunks after it from every later sweep.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const MAX_CHUNKS: usize = 32;

/// Prefix of the marker written to the main entry, followed by `<generation>:<count>`.
/// Real blobs are JSON objects, so they never start with this.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const CHUNKED_MARKER: &str = "meron-chunked:";

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn chunk_account(account: &str, generation: u8, index: usize) -> String {
    format!("{account}--meron-g{generation}c{index}")
}

/// Read a main entry as a chunk marker: `Some((generation, count))`, or `None`
/// for a plain unchunked blob.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_marker(head: &str) -> Option<(u8, usize)> {
    let (generation, count) = head.strip_prefix(CHUNKED_MARKER)?.split_once(':')?;
    Some((generation.parse().ok()?, count.parse().ok()?))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn fits_in_credential(blob: &str) -> bool {
    blob.encode_utf16().count() <= CHUNK_UTF16
}

/// Split a blob into pieces that each fit one credential, cutting only on char
/// boundaries so no surrogate pair or multi-byte char is torn in half.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn split_blob(blob: &str) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut units = 0;
    for (offset, ch) in blob.char_indices() {
        let width = ch.len_utf16();
        if units + width > CHUNK_UTF16 {
            chunks.push(&blob[start..offset]);
            start = offset;
            units = 0;
        }
        units += width;
    }
    if start < blob.len() {
        chunks.push(&blob[start..]);
    }
    chunks
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn keyring_forced_to(mode: &str) -> bool {
    std::env::var_os("MERON_KEYRING").is_some_and(|v| v == mode)
}

#[cfg(target_os = "linux")]
fn use_portal_keyring() -> bool {
    if keyring_forced_to("service") {
        return false;
    }
    flatpak_detected(
        std::env::var_os("FLATPAK_ID").as_deref(),
        std::path::Path::new("/.flatpak-info").exists(),
    )
}

/// Whether to go through [`crate::secrets_portal`] (Secret portal, or its local
/// file fallback) rather than the D-Bus Secret Service.
#[cfg(target_os = "linux")]
fn use_oo7_keyring() -> bool {
    use_portal_keyring()
        || keyring_forced_to("file")
        || crate::secrets_portal::local_forced()
        || (!keyring_forced_to("service") && crate::secrets_portal::local_keyring_exists())
}

#[cfg(target_os = "linux")]
fn flatpak_detected(flatpak_id: Option<&std::ffi::OsStr>, marker_exists: bool) -> bool {
    flatpak_id.is_some_and(|id| !id.is_empty()) || marker_exists
}

// Serialize mutations so a sync write cannot clobber a local keychain edit
// between the comparison and the replacement.
static SECRET_WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn replace_if_current(
    account: &str,
    expected: &Secrets,
    replacement: &Secrets,
) -> Result<bool> {
    let _writer = SECRET_WRITES.lock().unwrap();
    if load(account)? != *expected {
        return Ok(false);
    }
    if keyring_disabled() {
        let mut memory = MEMORY.lock().unwrap();
        if replacement.is_empty() {
            memory.remove(account);
        } else {
            memory.insert(account.to_string(), replacement.clone());
        }
    } else if replacement.is_empty() {
        backend_delete(account)?;
    } else {
        backend_store(account, &serde_json::to_string(replacement)?)?;
    }
    Ok(true)
}

/// Store (or replace) an account's secrets in the OS keychain.
pub fn store(account: &str, secrets: &Secrets) -> Result<()> {
    if keyring_disabled() {
        MEMORY
            .lock()
            .unwrap()
            .insert(account.to_string(), secrets.clone());
        return Ok(());
    }
    let _writer = SECRET_WRITES.lock().unwrap();
    let blob = serde_json::to_string(secrets)?;
    backend_store(account, &blob)
}

/// Load an account's secrets, or defaults if no entry exists.
pub fn load(account: &str) -> Result<Secrets> {
    if keyring_disabled() {
        return Ok(MEMORY
            .lock()
            .unwrap()
            .get(account)
            .cloned()
            .unwrap_or_default());
    }
    match backend_load(account)? {
        Some(blob) => Ok(serde_json::from_str(&blob).unwrap_or_default()),
        None => Ok(Secrets::default()),
    }
}

/// Store the meronpan localhost MCP bearer token in the OS keychain.
pub fn store_meronpan_token(token: &str) -> Result<()> {
    if keyring_disabled() {
        return Ok(());
    }
    backend_store(MERONPAN_TOKEN_ACCOUNT, token)
}

/// Load the meronpan localhost MCP bearer token, or `None` if absent or disabled.
pub fn load_meronpan_token() -> Result<Option<String>> {
    if keyring_disabled() {
        return Ok(None);
    }
    backend_load(MERONPAN_TOKEN_ACCOUNT)
}

/// Delete the meronpan localhost MCP bearer token from the OS keychain.
pub fn delete_meronpan_token() -> Result<()> {
    if keyring_disabled() {
        return Ok(());
    }
    backend_delete(MERONPAN_TOKEN_ACCOUNT)
}

// Reserved keychain "accounts" holding the desktop app's device tokens for the
// meron-servers it signed in to, one per server profile:
// `__meron_server_token__<profile id>`.
const SERVER_TOKEN_PREFIX: &str = "__meron_server_token__";

/// With the keychain `off`, the server tokens kept for the rest of this run.
static SERVER_TOKENS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, String>>,
> = std::sync::LazyLock::new(Default::default);

/// The keychain entry of a server profile's token. A profile id is the
/// desktop app's own: 1 to 64 lowercase letters, digits and dashes.
fn server_token_account(profile: &str) -> Result<String> {
    let valid = !profile.is_empty()
        && profile.len() <= 64
        && profile
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    anyhow::ensure!(valid, "bad server profile id");
    Ok(format!("{SERVER_TOKEN_PREFIX}{profile}"))
}

/// Store a server profile's device token in the OS keychain.
pub fn store_server_token(profile: &str, token: &str) -> Result<()> {
    let account = server_token_account(profile)?;
    anyhow::ensure!(!token.is_empty(), "empty server token");
    if keyring_disabled() {
        SERVER_TOKENS
            .lock()
            .unwrap()
            .insert(account, token.to_string());
        return Ok(());
    }
    backend_store(&account, token)
}

/// Load a server profile's device token, or `None` if there is none.
pub fn load_server_token(profile: &str) -> Result<Option<String>> {
    let account = server_token_account(profile)?;
    if keyring_disabled() {
        return Ok(SERVER_TOKENS.lock().unwrap().get(&account).cloned());
    }
    backend_load(&account)
}

/// Delete a server profile's device token from the OS keychain.
pub fn delete_server_token(profile: &str) -> Result<()> {
    let account = server_token_account(profile)?;
    if keyring_disabled() {
        SERVER_TOKENS.lock().unwrap().remove(&account);
        return Ok(());
    }
    backend_delete(&account)
}

// ---- Backends ---------------------------------------------------------------
//
// On Linux the keychain is a D-Bus service that may be absent (a Flatpak with
// no Secret portal backend, a Snap whose `password-manager-service` interface
// was never connected) and, when it is, may never answer. Every call is
// therefore bounded, and an unavailable service demotes the process to the
// local file keyring instead of failing every operation for the rest of the
// run. macOS and Windows keep the plain synchronous path, except that
// `MERON_KEYRING=file` puts macOS on that local file keyring too.

#[cfg(target_os = "linux")]
fn backend_store(account: &str, blob: &str) -> Result<()> {
    let owned_account = account.to_owned();
    let owned_blob = blob.to_owned();
    with_service_fallback(
        move || {
            service_call("write", SERVICE_TIMEOUT, move || {
                Entry::new(SERVICE, &owned_account)?.set_password(&owned_blob)
            })
        },
        || {
            crate::secrets_portal::store(account, blob)
                .with_context(|| format!("write keyring entry for {account}"))
        },
    )
}

#[cfg(target_os = "macos")]
fn backend_store(account: &str, blob: &str) -> Result<()> {
    if keyring_forced_to("file") {
        return crate::secrets_portal::store(account, blob)
            .with_context(|| format!("write keyring entry for {account}"));
    }
    write_entry(account, blob)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn backend_store(account: &str, blob: &str) -> Result<()> {
    write_entry(account, blob)
}

#[cfg(target_os = "windows")]
fn backend_store(account: &str, blob: &str) -> Result<()> {
    let live = read_entry(account)?.as_deref().and_then(parse_marker);
    if fits_in_credential(blob) {
        write_entry(account, blob)?;
        // Best-effort cleanup: the secrets are safely stored either way, and a
        // failure here only leaves an unreferenced entry behind.
        let _ = sweep_chunks(account);
        return Ok(());
    }
    // Never touch the generation the current marker points at, so the stored
    // secrets stay loadable until the marker itself is replaced.
    let generation = live.map_or(0, |(live, _)| live ^ 1);
    let chunks = split_blob(blob);
    anyhow::ensure!(
        chunks.len() <= MAX_CHUNKS,
        "secrets for {account} need {} keychain chunks, over the {MAX_CHUNKS} limit",
        chunks.len()
    );
    for (index, chunk) in chunks.iter().enumerate() {
        write_entry(&chunk_account(account, generation, index), chunk)?;
    }
    write_entry(
        account,
        &format!("{CHUNKED_MARKER}{generation}:{}", chunks.len()),
    )?;
    // Best-effort cleanup: the secrets are safely stored either way, and a
    // failure here only leaves an unreferenced entry behind.
    let _ = delete_chunks(account, generation ^ 1, 0..MAX_CHUNKS);
    let _ = delete_chunks(account, generation, chunks.len()..MAX_CHUNKS);
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn write_entry(account: &str, blob: &str) -> Result<()> {
    entry(account)?
        .set_password(blob)
        .with_context(|| format!("write keychain entry for {account}"))
}

/// Delete a generation's chunk entries over `range` — a stale generation, or the
/// tail left behind when a value shrinks. Missing entries are fine; a real
/// failure does not stop the sweep, so one undeletable entry can never hide the
/// ones after it, and the first such error is returned once the range is done.
#[cfg(target_os = "windows")]
fn delete_chunks(account: &str, generation: u8, range: std::ops::Range<usize>) -> Result<()> {
    let mut failure = None;
    for index in range {
        let name = chunk_account(account, generation, index);
        let deleted = entry(&name).and_then(|e| match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e).with_context(|| format!("delete keychain entry for {name}")),
        });
        if let Err(e) = deleted {
            failure.get_or_insert(e);
        }
    }
    failure.map_or(Ok(()), Err)
}

/// Drop every chunk entry for an account, in either generation.
#[cfg(target_os = "windows")]
fn sweep_chunks(account: &str) -> Result<()> {
    let zero = delete_chunks(account, 0, 0..MAX_CHUNKS);
    zero.and(delete_chunks(account, 1, 0..MAX_CHUNKS))
}

#[cfg(target_os = "linux")]
fn backend_load(account: &str) -> Result<Option<String>> {
    backend_load_within(account, SERVICE_TIMEOUT)
}

/// [`backend_load`], allowing the keychain `timeout` to answer instead of the
/// usual [`SERVICE_TIMEOUT`].
#[cfg(target_os = "linux")]
fn backend_load_within(account: &str, timeout: std::time::Duration) -> Result<Option<String>> {
    let owned_account = account.to_owned();
    with_service_fallback(
        move || {
            service_call("read", timeout, move || {
                match Entry::new(SERVICE, &owned_account)?.get_password() {
                    Ok(blob) => Ok(Some(blob)),
                    Err(keyring::Error::NoEntry) => Ok(None),
                    Err(error) => Err(error),
                }
            })
        },
        || {
            crate::secrets_portal::load_within(account, timeout)
                .with_context(|| format!("read keyring entry for {account}"))
        },
    )
}

#[cfg(target_os = "macos")]
fn backend_load(account: &str) -> Result<Option<String>> {
    if keyring_forced_to("file") {
        return crate::secrets_portal::load(account)
            .with_context(|| format!("read keyring entry for {account}"));
    }
    read_entry(account)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn backend_load(account: &str) -> Result<Option<String>> {
    read_entry(account)
}

#[cfg(target_os = "windows")]
fn backend_load(account: &str) -> Result<Option<String>> {
    let Some(head) = read_entry(account)? else {
        return Ok(None);
    };
    let Some((generation, count)) = parse_marker(&head) else {
        return Ok(Some(head));
    };
    let mut blob = String::new();
    for index in 0..count {
        let name = chunk_account(account, generation, index);
        let chunk = read_entry(&name)?
            .with_context(|| format!("missing keychain chunk {index} for {account}"))?;
        blob.push_str(&chunk);
    }
    Ok(Some(blob))
}

#[cfg(not(target_os = "linux"))]
fn read_entry(account: &str) -> Result<Option<String>> {
    match entry(account)?.get_password() {
        Ok(blob) => Ok(Some(blob)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e).with_context(|| format!("read keychain entry for {account}")),
    }
}

#[cfg(target_os = "linux")]
fn backend_delete(account: &str) -> Result<()> {
    let owned_account = account.to_owned();
    with_service_fallback(
        move || {
            service_call("delete", SERVICE_TIMEOUT, move || {
                match Entry::new(SERVICE, &owned_account)?.delete_credential() {
                    Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                    Err(error) => Err(error),
                }
            })
        },
        || {
            crate::secrets_portal::delete(account)
                .with_context(|| format!("delete keyring entry for {account}"))
        },
    )
}

#[cfg(target_os = "windows")]
fn backend_delete(account: &str) -> Result<()> {
    // Chunks first: while the marker survives, a failed sweep leaves an account
    // that still loads rather than one pointing at half-deleted secrets.
    sweep_chunks(account)?;
    delete_entry(account)
}

#[cfg(target_os = "macos")]
fn backend_delete(account: &str) -> Result<()> {
    if keyring_forced_to("file") {
        return crate::secrets_portal::delete(account)
            .with_context(|| format!("delete keyring entry for {account}"));
    }
    delete_entry(account)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn backend_delete(account: &str) -> Result<()> {
    delete_entry(account)
}

#[cfg(not(target_os = "linux"))]
fn delete_entry(account: &str) -> Result<()> {
    match entry(account)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e).with_context(|| format!("delete keychain entry for {account}")),
    }
}

/// A failed Secret Service call. `unavailable` separates "there is no usable
/// service here" — worth falling back for — from a real error such as an
/// ambiguous or oversized entry, which the local keyring would not fix.
#[cfg(target_os = "linux")]
struct ServiceFailure {
    error: anyhow::Error,
    unavailable: bool,
    /// Worth one retry before it counts (see [`service_call`]). A timeout is
    /// not: a wedged service would only cost the wait twice.
    transient: bool,
}

#[cfg(target_os = "linux")]
impl ServiceFailure {
    fn unavailable(message: String) -> Self {
        Self {
            error: anyhow::anyhow!(message),
            unavailable: true,
            transient: false,
        }
    }

    fn from_keyring(what: &str, error: keyring::Error) -> Self {
        let unavailable = matches!(
            error,
            keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_)
        );
        let transient = matches!(error, keyring::Error::PlatformFailure(_));
        Self {
            error: anyhow::Error::new(error).context(format!("Secret Service {what}")),
            unavailable,
            transient,
        }
    }
}

/// How long one Secret Service call may take before the service counts as
/// unavailable.
#[cfg(target_os = "linux")]
const SERVICE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Run one blocking Secret Service call on a throwaway thread, bounded by
/// `timeout` (normally [`SERVICE_TIMEOUT`]). The thread is abandoned on timeout
/// rather than joined: a wedged D-Bus call never returns, and the sticky
/// demotion means we stop issuing these calls after the first one gives up.
///
/// A platform failure is tried once more before it counts: the service
/// encrypts each reply for a per-call session, and that exchange fails now and
/// then ("Unpad Error") against a keychain that is otherwise healthy. Demoting
/// on one such hiccup would strand every secret the service holds.
#[cfg(target_os = "linux")]
fn service_call<T: Send + 'static>(
    what: &str,
    timeout: std::time::Duration,
    call: impl Fn() -> std::result::Result<T, keyring::Error> + Send + Sync + 'static,
) -> std::result::Result<T, ServiceFailure> {
    let call = std::sync::Arc::new(call);
    let first = {
        let call = call.clone();
        service_call_once(what, timeout, move || call())
    };
    match first {
        Err(failure) if failure.transient => service_call_once(what, timeout, move || call()),
        other => other,
    }
}

#[cfg(target_os = "linux")]
fn service_call_once<T: Send + 'static>(
    what: &str,
    timeout: std::time::Duration,
    call: impl FnOnce() -> std::result::Result<T, keyring::Error> + Send + 'static,
) -> std::result::Result<T, ServiceFailure> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("meron-secret-service".into())
        .spawn(move || {
            let _ = sender.send(call());
        })
        .map_err(|error| ServiceFailure::unavailable(format!("spawn keychain thread: {error}")))?;
    match receiver.recv_timeout(timeout) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(ServiceFailure::from_keyring(what, error)),
        Err(_) => Err(ServiceFailure::unavailable(format!(
            "Secret Service {what} timed out after {}s",
            timeout.as_secs()
        ))),
    }
}

/// Try the Secret Service, falling back to the oo7 keyring (portal or local
/// file) when there is no usable service. Once demoted, later calls skip the
/// service entirely.
#[cfg(target_os = "linux")]
fn with_service_fallback<T>(
    service: impl FnOnce() -> std::result::Result<T, ServiceFailure>,
    local: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if use_oo7_keyring() {
        return local();
    }
    match service() {
        Ok(value) => Ok(value),
        Err(failure) if failure.unavailable => {
            crate::secrets_portal::force_local(&format!("{:#}", failure.error));
            local()
        }
        Err(failure) => Err(failure.error),
    }
}

/// Whether the passwords are in a file of our own for want of a system
/// keyring, which only Linux falls back to.
pub fn fell_back_to_file() -> bool {
    #[cfg(target_os = "linux")]
    return !keyring_disabled() && crate::secrets_portal::local_only();
    #[cfg(not(target_os = "linux"))]
    false
}

/// The SQLCipher key for the local store (64 hex chars = a raw 32-byte key),
/// created and persisted in the OS keychain on first use.
///
/// Returns `Ok(None)` when the keychain is disabled (`MERON_KEYRING=off`,
/// tests/headless), so the store falls back to plaintext exactly as before.
///
/// `store_exists` says an encrypted store is already on disk. A fresh key is
/// then never minted: it could not open that store, and persisting it would
/// replace the keychain's answer for good, turning a keychain that is merely
/// unavailable or not yet migrated into a store that can never be opened. The
/// caller gets an error instead and the next launch asks the keychain again.
pub fn db_key(store_exists: bool) -> Result<Option<String>> {
    if keyring_disabled() {
        return Ok(None);
    }
    let read = if store_exists && fallback_cannot_hold_db_key() {
        // Giving up on the keychain now would only fail the store, so wait
        // out the unlock prompt a locked keychain raises — the user may be
        // typing their password. Seen after a fingerprint login, which leaves
        // the login keyring locked.
        read_db_key_patiently()
    } else {
        backend_load(DB_KEY_ACCOUNT)
    };
    match read.context("read db key from keychain")? {
        Some(key) if is_hex_key(&key) => Ok(Some(key)),
        // Missing (first run) or a malformed entry.
        Some(_) | None => {
            #[cfg(target_os = "linux")]
            if let Some(key) = shadowed_db_key(store_exists) {
                crate::secrets_portal::prefer_service();
                return Ok(Some(key));
            }
            anyhow::ensure!(
                !store_exists,
                "the keychain holds no store key for the existing encrypted store; \
                 not creating a new one, which would lock the store for good \
                 (is the keychain locked, or was it replaced?)"
            );
            let key = generate_db_key();
            backend_store(DB_KEY_ACCOUNT, &key).context("store db key in keychain")?;
            Ok(Some(key))
        }
    }
}

/// How long to wait for the keychain when giving up would only fail the store:
/// long enough to notice an unlock prompt and type a password into it.
#[cfg(target_os = "linux")]
const UNLOCK_PATIENCE: std::time::Duration = std::time::Duration::from_secs(180);

static KEYCHAIN_WAIT_HOOK: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Register `hook` to run when the store key read starts waiting on the
/// keychain for longer than usual, so the host can hold its own timeouts.
pub fn on_keychain_wait(hook: fn()) {
    let _ = KEYCHAIN_WAIT_HOOK.set(hook);
}

/// Whether the store key could only ever come from the real keychain: the
/// local file keyring a timeout would demote to is not this profile's, so it
/// cannot hold the key, and falling back to it is a guaranteed failure.
#[cfg(target_os = "linux")]
fn fallback_cannot_hold_db_key() -> bool {
    !keyring_forced_to("file")
        && !crate::secrets_portal::local_forced()
        && !crate::secrets_portal::local_keyring_exists()
}

/// macOS and Windows keychain calls are not bounded, so they already wait out
/// any prompt.
#[cfg(not(target_os = "linux"))]
fn fallback_cannot_hold_db_key() -> bool {
    false
}

/// Start a store key read worth waiting out an unlock prompt for: tell the host
/// to hold its timeouts, and return how long the keychain may take.
#[cfg(target_os = "linux")]
fn unlock_patience() -> std::time::Duration {
    if let Some(hook) = KEYCHAIN_WAIT_HOOK.get() {
        hook();
    }
    UNLOCK_PATIENCE
}

#[cfg(target_os = "linux")]
fn read_db_key_patiently() -> Result<Option<String>> {
    backend_load_within(DB_KEY_ACCOUNT, unlock_patience())
}

#[cfg(not(target_os = "linux"))]
fn read_db_key_patiently() -> Result<Option<String>> {
    backend_load(DB_KEY_ACCOUNT)
}

/// The store key held by the keyring that the local file keyring is shadowing:
/// the Secret portal under Flatpak, the Secret Service natively. `None` when no
/// local keyring is shadowing anything, or the other keyring has no key.
///
/// A local keyring on disk normally means the profile committed to it, store
/// key included (see `secrets_portal::local_keyring_exists`). But a run whose
/// keyring stopped answering is demoted to it mid-life, and that leaves a local
/// keyring holding no store key — or, from builds that minted one there, the
/// wrong one. Either way the real key is still in the keyring it shadows.
///
/// `patient` when an encrypted store depends on the answer: nothing else can
/// supply its key, so the read waits out an unlock prompt (see
/// [`UNLOCK_PATIENCE`]) instead of failing the store after the usual timeout.
#[cfg(target_os = "linux")]
fn shadowed_db_key(patient: bool) -> Option<String> {
    let shadowed = !keyring_forced_to("file")
        && !crate::secrets_portal::local_forced()
        && crate::secrets_portal::local_keyring_exists();
    if !shadowed {
        return None;
    }
    let timeout = if patient {
        unlock_patience()
    } else {
        SERVICE_TIMEOUT
    };
    let key = if use_portal_keyring() {
        crate::secrets_portal::load_from_portal(DB_KEY_ACCOUNT, timeout)
    } else {
        service_call("read", timeout, || {
            match Entry::new(SERVICE, DB_KEY_ACCOUNT)?.get_password() {
                Ok(key) => Ok(Some(key)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(error) => Err(error),
            }
        })
        .ok()
        .flatten()
    };
    key.filter(|key| is_hex_key(key))
}

#[cfg(not(target_os = "linux"))]
fn shadowed_db_key(_patient: bool) -> Option<String> {
    None
}

/// Recover from a local file keyring whose store key does not open the store:
/// if the keyring it shadows holds a key that `opens` accepts, switch back to
/// that keyring — for this run, and for later ones by moving the bogus local
/// keyring aside — and return the key.
pub fn recover_shadowed_db_key(opens: impl Fn(&str) -> bool) -> Option<String> {
    if keyring_disabled() {
        return None;
    }
    // Only called for an existing store the current key does not open.
    let key = shadowed_db_key(true).filter(|key| opens(key))?;
    #[cfg(target_os = "linux")]
    crate::secrets_portal::retire_local_keyring();
    Some(key)
}

/// 32 random bytes (two v4 UUIDs' worth) rendered as 64 lowercase hex chars.
fn generate_db_key() -> String {
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for _ in 0..2 {
        for byte in uuid::Uuid::new_v4().as_bytes() {
            let _ = write!(hex, "{byte:02x}");
        }
    }
    hex
}

pub(crate) fn is_hex_key(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Remove an account's secrets from the keychain. A missing entry is not an error.
pub fn delete(account: &str) -> Result<()> {
    if keyring_disabled() {
        MEMORY.lock().unwrap().remove(account);
        return Ok(());
    }
    let _writer = SECRET_WRITES.lock().unwrap();
    backend_delete(account)
}

#[cfg(test)]
mod server_token_tests {
    use super::server_token_account;

    #[test]
    fn profile_ids_are_the_apps_own() {
        assert_eq!(
            server_token_account("srv-1a2b").unwrap(),
            "__meron_server_token__srv-1a2b"
        );
        for bad in ["", "Srv", "srv/../x", "srv_1", "srv 1", &"a".repeat(65)] {
            assert!(server_token_account(bad).is_err(), "{bad:?}");
        }
    }
}

#[cfg(test)]
mod chunk_tests {
    use super::{
        CHUNK_UTF16, MAX_CHUNKS, chunk_account, fits_in_credential, parse_marker, split_blob,
    };

    #[test]
    fn markers_round_trip_and_plain_blobs_are_not_markers() {
        assert_eq!(parse_marker("meron-chunked:1:4"), Some((1, 4)));
        assert_eq!(parse_marker(r#"{"password":"hunter2"}"#), None);
        assert_eq!(parse_marker("meron-chunked:4"), None);
    }

    #[test]
    fn generations_use_distinct_entries() {
        assert_ne!(
            chunk_account("a@b.com", 0, 0),
            chunk_account("a@b.com", 1, 0)
        );
    }

    #[test]
    fn short_blobs_are_not_chunked() {
        let blob = r#"{"password":"hunter2"}"#;
        assert!(fits_in_credential(blob));
    }

    #[test]
    fn chunks_fit_and_rejoin() {
        // Roughly the size of a Microsoft access + refresh token pair.
        let blob = format!(r#"{{"access_token":"{}"}}"#, "a".repeat(4000));
        assert!(!fits_in_credential(&blob));
        let chunks = split_blob(&blob);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|c| fits_in_credential(c)));
        assert_eq!(chunks.concat(), blob);
    }

    #[test]
    fn chunk_limit_has_room_for_realistic_secrets() {
        // Far larger than any password plus OAuth pair we store.
        let blob = "a".repeat(20_000);
        assert!(split_blob(&blob).len() <= MAX_CHUNKS);
    }

    #[test]
    fn multi_byte_chars_are_not_split() {
        // Emoji are two UTF-16 units each, so an odd boundary would tear one.
        let blob = "😀".repeat(CHUNK_UTF16);
        let chunks = split_blob(&blob);
        assert!(chunks.iter().all(|c| fits_in_credential(c)));
        assert_eq!(chunks.concat(), blob);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::flatpak_detected;
    use std::ffi::OsStr;

    #[test]
    fn flatpak_detection_does_not_match_native_linux() {
        assert!(!flatpak_detected(None, false));
        assert!(!flatpak_detected(Some(OsStr::new("")), false));
        assert!(flatpak_detected(
            Some(OsStr::new("jp.nonbili.meron")),
            false
        ));
        assert!(flatpak_detected(None, true));
    }
}
