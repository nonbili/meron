//! `account.list`.

use serde_json::Value;
use std::sync::Arc;

use crate::engine::{Engine, creds_have_required_secret, run_db};
use crate::store;

/// Every account (mail, feed and local folders) in its sort order. A mail
/// account says whether it has to sign in again: whether the engine holds
/// no usable password or token for it.
pub(super) async fn list(engine: &Arc<Engine>) -> anyhow::Result<Value> {
    let mut accounts = run_db(&engine.db, "account.list", |db| {
        store::list_account_records(db)
    })
    .await?;
    let live_accounts = engine.accounts.lock().await;
    for account in &mut accounts {
        if account.auth_type == "rss" || account.auth_type == "local" {
            continue;
        }
        account.needs_reconnect = Some(
            live_accounts
                .get(&account.id)
                .is_none_or(|creds| !creds_have_required_secret(creds)),
        );
    }
    Ok(serde_json::to_value(store::AccountList { accounts })?)
}
