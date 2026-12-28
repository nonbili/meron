//! Mailboxes one user of a multi-user server shares with others: what the
//! server said of them when it started this worker (src/sidecar/worker.rs).

use anyhow::Result;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The setting they are kept in, which no client may write.
pub const SHARED_ACCOUNTS_KEY: &str = "shared_accounts";

/// How a mailbox is shared, for the user whose store this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SharedAccount {
    /// Someone else's mailbox, not the user's own that they share.
    pub member: bool,
    /// Whether its members may delete mail for good.
    pub permanent_delete: bool,
}

impl SharedAccount {
    /// Whether the user may delete its mail for good.
    pub fn deletes_for_good(self) -> bool {
        !self.member || self.permanent_delete
    }
}

/// The shared mailboxes, by account.
pub fn shared_accounts(conn: &Connection) -> Result<HashMap<String, SharedAccount>> {
    let mut stored = super::settings_get(conn, &[SHARED_ACCOUNTS_KEY.to_string()])?;
    match stored
        .as_object_mut()
        .and_then(|settings| settings.remove(SHARED_ACCOUNTS_KEY))
    {
        Some(value) => Ok(serde_json::from_value(value)?),
        None => Ok(HashMap::new()),
    }
}

pub fn set_shared_accounts(
    conn: &Connection,
    shared: &HashMap<String, SharedAccount>,
) -> Result<()> {
    if shared.is_empty() && shared_accounts(conn).is_ok_and(|stored| stored.is_empty()) {
        return Ok(());
    }
    super::setting_set(conn, SHARED_ACCOUNTS_KEY, &serde_json::to_value(shared)?)
}

/// Whether `account` is someone else's mailbox, shared with this user.
pub fn is_member_account(conn: &Connection, account: &str) -> Result<bool> {
    Ok(shared_accounts(conn)?
        .get(account)
        .is_some_and(|shared| shared.member))
}
