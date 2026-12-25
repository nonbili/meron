//! `mail.setMuted`: mute a conversation, or let it notify again.

use rusqlite::Connection;
use serde_json::{Value, json};

use super::MailSetMutedParams;
use super::read::{Target, mail_target};
use crate::store;

/// Mobile asks too, with the same JSON.
pub fn set_muted(conn: &Connection, params: &MailSetMutedParams) -> anyhow::Result<Value> {
    let key = match mail_target(&params.thread_id) {
        Some(Target::Thread { key, .. }) => key,
        Some(Target::Message { .. }) => String::new(),
        _ => anyhow::bail!("not a mail thread: {}", params.thread_id),
    };
    if !store::mutable_thread(&key) {
        anyhow::bail!("this mail has no Message-ID, so it can't be muted");
    }
    store::set_thread_muted(conn, &key, params.muted)?;
    Ok(json!({ "ok": true }))
}
