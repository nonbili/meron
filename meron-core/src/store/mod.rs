//! Local SQLite store (rusqlite, bundled) — the single source of truth.
//!
//! `meron.db` (renamed from the old `cache.sqlite`) holds *all* accounts (mail and
//! RSS), fetched folders/messages, per-folder UID sync state, and RSS
//! subscriptions, so the UI renders instantly from disk and history persists
//! across runs. The desktop bridge sets `MERON_CORE_DB` to the active app
//! profile (`meron` or `meron-dev`); standalone runs default under
//! `~/.config/meron`.
//!
//! Accounts and messages share one table each, with a catch-all JSON column
//! absorbing per-engine fields so new account kinds don't force schema
//! migrations (accounts: `config` for mail connection metadata, plus `prefs` for
//! user preferences; messages: `json` for rss item fields). Mail's hot-path
//! columns (integer `uid`, `seen`, `thread_key`) stay typed; JSON carries the
//! divergent tail.

mod db;

pub use db::{
    LockAttempt, NewerSchema, StoreInUse, StoreLock, accept_newer_schema_at, accept_newer_schemas,
    app_dir, backup_archive_to, backup_database_files, check_newer_schema_at, lock_store,
    newer_schemas, now_unix, open, open_archive, open_archive_at, open_at_notifying,
    open_notifying, quit_socket_path, store_path,
};
pub(crate) use db::{Migration, Step, open_encrypted_at, store_key};

#[allow(dead_code)]
pub fn open_at(path: impl AsRef<std::path::Path>) -> Result<Connection> {
    db::open_at(path)
}

#[allow(dead_code)]
pub fn open_at_keyed(path: impl AsRef<std::path::Path>, key: &str) -> Result<Connection> {
    db::open_at_keyed(path, key)
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn run_migrations(conn: &Connection) -> Result<()> {
    db::run_migrations(conn)
}

use anyhow::Result;
use rusqlite::Connection;

use crate::imap::MessageHeader;

pub const DEFAULT_RSS_SYNC_INTERVAL_MINUTES: u64 = 60;

mod accounts;
mod archive;
mod calendar;
mod contacts;
mod folders;
mod messages;
mod mutes;
mod people;
mod rss;
mod rules;
mod search;
mod settings;
mod tags;
mod tasks;
mod threads;
mod updates;
mod views;

pub use accounts::*;
pub use archive::*;
pub use calendar::*;
pub use contacts::*;
pub use folders::*;
pub use messages::*;
pub use mutes::*;
pub use people::*;
pub use rss::*;
pub use rules::*;
pub use search::*;
pub use settings::*;
pub use tags::*;
pub use tasks::*;
pub use threads::*;
pub use updates::*;
pub use views::*;

/// SQL for a cached row's `encrypted` column: end-to-end encrypted by its
/// headers at fetch (`$.encrypted`) or by its decrypted body
/// (`$.crypto.encrypted`). Read only for a subject that could be the
/// protected-headers placeholder (`...`, `[...]`), so no other row pays for the
/// JSON reads. A `...` subject is a placeholder only when this is set.
pub(super) const ENCRYPTED_COLUMN: &str = "(subject LIKE '%...%' AND (json_extract(json, '$.encrypted') = 1 \
     OR json_extract(json, '$.crypto.encrypted') = 1)) AS encrypted";
/// [`ENCRYPTED_COLUMN`] for queries that name the table `m`.
pub(super) const ENCRYPTED_COLUMN_M: &str = "(m.subject LIKE '%...%' AND (json_extract(m.json, '$.encrypted') = 1 \
     OR json_extract(m.json, '$.crypto.encrypted') = 1)) AS encrypted";

fn message_header_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessageHeader> {
    let uid = row.get(0)?;
    Ok(MessageHeader {
        uid,
        // Selected by name: a query without the column reads as not encrypted.
        encrypted: row
            .get::<_, Option<bool>>("encrypted")
            .ok()
            .flatten()
            .unwrap_or(false),
        subject: row.get(1)?,
        from_name: row.get(2)?,
        from_addr: row.get(3)?,
        date: row.get(4)?,
        seen: row.get::<_, i64>(5)? != 0,
        starred: row.get::<_, i64>(6)? != 0,
        thread_key: row
            .get::<_, Option<String>>(7)?
            .filter(|key| !key.is_empty())
            .unwrap_or_else(|| format!("uid:{}", uid)),
        to: parse_recipients_json(row.get::<_, Option<String>>(8)?),
        folder: String::new(),
        ..Default::default()
    })
}

/// [`message_header_from_row`] for cached list reads that select the
/// Message-ID as a tenth column. Card grouping needs the id to see two copies
/// of one message — a self-sent message in Inbox and Sent, or a message
/// delivered twice to one folder — as one message rather than two.
fn search_header_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessageHeader> {
    let mut header = message_header_from_row(row)?;
    header.message_id = row.get(9)?;
    Ok(header)
}

/// Parse a cached `$.to` JSON array into recipients, tolerating null/garbage.
fn parse_recipients_json(json: Option<String>) -> Vec<crate::imap::Recipient> {
    json.and_then(|s| serde_json::from_str::<Vec<crate::imap::Recipient>>(&s).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
