use super::*;

pub(crate) fn req_account_id(params: &Value) -> Result<String, String> {
    req_str(params, "account_id").or_else(|_| req_str(params, "account"))
}

pub(crate) fn is_rss_account(
    conn: &rusqlite::Connection,
    account_id: &str,
) -> Result<bool, String> {
    Ok(store::account_engine(conn, account_id)
        .map_err(|err| err.to_string())?
        .as_deref()
        == Some("rss"))
}

pub(crate) fn account_needs_reconnect(creds: &Creds) -> bool {
    if creds.auth_rejected() {
        return true;
    }
    if creds.is_oauth() {
        // Healthy when we hold a refresh token (iOS/desktop refresh in-core) OR
        // an access token (Android AccountManager keeps it fresh out-of-core via
        // `account.updateOAuthToken`). Only flag reconnect when both are absent.
        let has_refresh_token = creds
            .refresh_token
            .as_deref()
            .is_some_and(|token| !token.trim().is_empty());
        let has_access_token = creds
            .access_token
            .as_deref()
            .is_some_and(|token| !token.trim().is_empty());
        !has_refresh_token && !has_access_token
    } else {
        creds.password.trim().is_empty()
    }
}

/// Mobile secret persistence. Unlike desktop (OS keychain via `secrets`),
/// mobile has no keychain, so the per-account secret blob lives in the
/// app-private SQLite DB. Keep these the only secret read/write on the mobile
/// path so password/token persistence stays consistent.
pub(crate) fn store_mobile_secret(
    conn: &rusqlite::Connection,
    account_id: &str,
    creds: &Creds,
) -> Result<(), String> {
    let blob = serde_json::to_string(&Secrets::from_creds(creds)).map_err(|err| err.to_string())?;
    store::upsert_secret(conn, account_id, &blob).map_err(|err| err.to_string())
}

pub(crate) fn load_mobile_secret(conn: &rusqlite::Connection, account_id: &str) -> Secrets {
    store::load_secret(conn, account_id)
        .ok()
        .flatten()
        .and_then(|blob| serde_json::from_str::<Secrets>(&blob).ok())
        .unwrap_or_default()
}

/// [`EngineHost`](crate::engine::EngineHost) for the mobile FFI: opens the
/// app-private (optionally SQLCipher-keyed) store and persists per-account
/// secrets in that DB rather than an OS keychain.
pub(crate) struct MobileHost {
    pub data_dir: String,
}

impl crate::engine::EngineHost for MobileHost {
    /// Mobile keeps no local folders, whatever accounts its store lists
    /// (`local_archive` always refuses), so shared commands never look.
    fn has_local_folders(&self, _main: &crate::engine::Engine) -> anyhow::Result<bool> {
        Ok(false)
    }

    fn media_root(&self) -> std::path::PathBuf {
        Path::new(self.data_dir.trim()).join("attachments")
    }

    fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
        let db_path = Path::new(self.data_dir.trim()).join("meron.db");
        match mobile_db_key() {
            Some(key) => store::open_at_keyed(&db_path, &key),
            None => store::open_at(&db_path),
        }
    }

    fn apply_secret(&self, conn: &rusqlite::Connection, account: &str, creds: &mut Creds) {
        load_mobile_secret(conn, account).apply_to(creds);
    }

    fn store_secret(
        &self,
        conn: &rusqlite::Connection,
        account: &str,
        secrets: &Secrets,
    ) -> anyhow::Result<()> {
        let blob = serde_json::to_string(secrets)?;
        store::upsert_secret(conn, account, &blob).map_err(|err| anyhow::anyhow!(err))
    }

    fn load_secret(&self, conn: &rusqlite::Connection, account: &str) -> Secrets {
        load_mobile_secret(conn, account)
    }

    fn load_sync_secret(
        &self,
        conn: &rusqlite::Connection,
        account: &str,
    ) -> anyhow::Result<Secrets> {
        store::load_secret(conn, account)?
            .map(|blob| serde_json::from_str(&blob))
            .transpose()
            .map(Option::unwrap_or_default)
            .map_err(Into::into)
    }

    fn delete_secret(&self, conn: &rusqlite::Connection, account: &str) -> anyhow::Result<()> {
        store::delete_secret(conn, account)
    }
}

pub(crate) fn load_mobile_account_creds(
    conn: &rusqlite::Connection,
    account_id: &str,
) -> Result<Creds, String> {
    let mut creds = store::load_accounts(conn)
        .map_err(|err| err.to_string())?
        .into_iter()
        .find(|(id, _)| id == account_id)
        .map(|(_, creds)| creds)
        .ok_or_else(|| format!("account not found: {account_id}"))?;
    load_mobile_secret(conn, account_id).apply_to(&mut creds);
    Ok(creds)
}

pub(crate) fn parse_mobile_attachments(params: &Value) -> Result<Vec<AttachmentInput>, String> {
    match params.get("attachments") {
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                serde_json::from_value::<AttachmentInput>(value.clone())
                    .map_err(|err| format!("invalid attachment: {err}"))
            })
            .collect(),
        Some(_) => Err("attachments must be an array".to_string()),
        None => Ok(Vec::new()),
    }
}

/// The mobile send/draft paths' view of the shared send-as rule; an address the
/// account doesn't own fails the call instead of going out under a substituted
/// sender.
pub(crate) fn resolve_mobile_send_from(
    conn: &rusqlite::Connection,
    account_id: &str,
    creds: &Creds,
    requested_from: &str,
) -> Result<(String, String), String> {
    store::resolve_send_from(conn, account_id, &creds.user, requested_from)
        .map_err(|err| format!("{err:#}"))
}

pub(crate) fn with_mobile_db<F, T>(data_dir: &str, f: F) -> Result<T, String>
where
    F: FnOnce(rusqlite::Connection) -> Result<T, String>,
{
    let data_dir = data_dir.trim();
    if data_dir.is_empty() {
        return Err("mobile core is not initialized".to_string());
    }
    let db_path = Path::new(data_dir).join("meron.db");
    let conn = match mobile_db_key() {
        Some(key) => store::open_at_keyed(&db_path, &key),
        // No key set (tests/unkeyed init): plaintext, matching prior behavior.
        None => store::open_at(&db_path),
    }
    .map_err(|err| format!("{err:#}"))?;
    f(conn)
}

/// SQLCipher key for the mobile store. The platform host (Android Keystore /
/// iOS Keychain) owns the key and passes it through the keyed `init` FFI; we
/// keep it process-global so every `with_mobile_db` opens the encrypted store
/// without threading the key through every command handler.
static MOBILE_DB_KEY: Mutex<Option<String>> = Mutex::new(None);

/// Set (or clear, with an empty/`None` key) the mobile store's SQLCipher key.
pub fn set_mobile_db_key(key: Option<String>) {
    *MOBILE_DB_KEY.lock().unwrap() = key.filter(|k| !k.is_empty());
}

pub(crate) fn mobile_db_key() -> Option<String> {
    MOBILE_DB_KEY.lock().unwrap().clone()
}

pub(crate) fn with_mobile_db_mutex<F>(data_dir: &str, f: F) -> Result<Value, String>
where
    F: FnOnce(Mutex<rusqlite::Connection>) -> Result<Value, String>,
{
    with_mobile_db(data_dir, |conn| f(Mutex::new(conn)))
}

pub(crate) fn account_id(email: &str) -> String {
    email.trim().to_lowercase()
}

pub(crate) fn now_epoch_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub(crate) fn tls_mode(tls: bool, port: u16) -> (bool, bool) {
    if !tls {
        return (false, false);
    }
    match port {
        3143 | 3587 => (false, false),
        143 | 25 | 587 => (false, true),
        _ => (true, false),
    }
}

pub(crate) fn req_str(params: &Value, key: &str) -> Result<String, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{key} required"))
}

pub(crate) fn req_str_array(params: &Value, key: &str) -> Result<Vec<String>, String> {
    let values = params
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{key} required"))?;
    Ok(values
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect())
}

pub(crate) fn opt_str(params: &Value, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

pub(crate) fn req_u16(params: &Value, key: &str) -> Option<u16> {
    params.get(key)?.as_u64()?.try_into().ok()
}

pub(crate) fn opt_u32(params: &Value, key: &str) -> Option<u32> {
    params.get(key)?.as_u64()?.try_into().ok()
}

pub(crate) fn req_bool(params: &Value, key: &str) -> Result<bool, String> {
    params
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{key} required"))
}
