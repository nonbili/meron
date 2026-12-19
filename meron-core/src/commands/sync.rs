//! `mail.sync`: bring a folder (or a feed account's feeds) up to date in the
//! background. The answer comes at once; what arrives is announced as it
//! does (`mail.synced`).

use serde_json::{Value, json};
use std::sync::Arc;

use super::{CommandHost, MailSyncParams};
use crate::engine::{Engine, canon_folder, run_db};
use crate::store::{self, LOCAL_ACCOUNT_ID};

/// How many of a folder's newest messages a sync asks for.
const SYNC_LIMIT: u32 = 250;

/// Sync `account_id`'s `folder` (the inbox when none is named), or every
/// feed of a feed account. `online` says whether the sync could start.
pub(super) async fn sync(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    params: MailSyncParams,
) -> anyhow::Result<Value> {
    let account = params.account_id.as_str();
    let folder = match params.folder.as_str() {
        "" => "inbox",
        folder => folder,
    };
    // The kind of account its id says, as the frontend reads it.
    let kind = if account.starts_with("rss-") {
        "rss"
    } else {
        "meron_mail"
    };
    let online = if account == LOCAL_ACCOUNT_ID {
        // Local folders have no server: there is nothing to sync, once they
        // are set up.
        engine.host.local_archive(engine).is_ok()
    } else {
        let read_account = account.to_string();
        let stored = run_db(&engine.db, "mail.sync.account", move |db| {
            store::account_engine(db, &read_account)
        })
        .await;
        match stored {
            Ok(stored) if stored.as_deref() == Some("rss") => {
                host.refresh_feeds(account);
                true
            }
            Ok(_) => {
                host.refresh_messages(account, &canon_folder(folder), SYNC_LIMIT);
                true
            }
            Err(_) => false,
        }
    };
    Ok(json!(SyncResult {
        ok: true,
        synced_at: "now",
        engine: kind,
        online,
    }))
}

/// The `mail.sync` answer. The sync itself goes on after it.
#[derive(Debug, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SyncResult {
    pub ok: bool,
    /// Always `now`: the sync was asked for, not finished.
    pub synced_at: &'static str,
    /// `rss` for a feed account, by its id, else `meron_mail`.
    pub engine: &'static str,
    /// Whether the sync could start.
    pub online: bool,
}
