//! Muted conversations: their new mail raises no notification, and stays in
//! the list as unread as any other. Each is a setting of its own, so that mutes
//! made on two devices both survive a sync, keyed by the conversation's card
//! key, which comes from Message-IDs and so is the same on every device.

use std::collections::HashSet;

use anyhow::Result;
use rusqlite::Connection;
use serde_json::json;

/// Settings under it hold whether the conversation named after it is muted.
pub const MUTED_THREAD_PREFIX: &str = "muted_thread:";

/// Whether a conversation can be muted: mail without a Message-ID is a card of
/// its own that no reply joins, and its key names it in one folder only.
pub fn mutable_thread(card_key: &str) -> bool {
    !card_key.is_empty() && !card_key.starts_with("uid:")
}

pub fn set_thread_muted(conn: &Connection, card_key: &str, muted: bool) -> Result<()> {
    let key = format!("{MUTED_THREAD_PREFIX}{card_key}");
    super::setting_set(conn, &key, &json!(muted))
}

/// The card keys of every muted conversation.
pub fn muted_threads(conn: &Connection) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT substr(key, length(?1) + 1) FROM settings
         WHERE substr(key, 1, length(?1)) = ?1 AND value = 'true'",
    )?;
    let keys = stmt.query_map([MUTED_THREAD_PREFIX], |row| row.get(0))?;
    Ok(keys.collect::<rusqlite::Result<_>>()?)
}
