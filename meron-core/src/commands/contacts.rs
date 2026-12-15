//! Contacts: the correspondents the frontend suggests and lists
//! (`mail.suggestContacts`), the threads with one (`mail.contactThreads`),
//! and the user's notes on them (`contacts.noteGet`, `contacts.noteSet`),
//! kept as settings under `contact_note:<address>`.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{CommandHost, prefs, req_str};
use crate::engine::Engine;
use crate::store;

/// The settings prefix a contact note is kept under.
const NOTE_PREFIX: &str = "contact_note:";

/// Recipient autocomplete and the Contacts panel (`directory`): distinct
/// correspondents from cached messages, matched against `query`, in the
/// order `sort` names (frequency by default); only addresses no address
/// book holds (`unsaved`), or for autocomplete, which collected addresses
/// it offers (`from`).
pub(super) fn suggest(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let account = req_str(p, "account").unwrap_or_default();
    let query = req_str(p, "query").unwrap_or_default();
    let limit = p
        .get("limit")
        .and_then(Value::as_u64)
        .map(|limit| limit as u32)
        .unwrap_or(8);
    let sort = store::ContactSort::parse(p.get("sort").and_then(Value::as_str).unwrap_or(""));
    let directory = p.get("directory").and_then(Value::as_bool).unwrap_or(false);
    let source = store::ContactSource::from_params(
        p.get("unsaved").and_then(Value::as_bool).unwrap_or(false),
        p.get("from").and_then(Value::as_str).unwrap_or(""),
    );
    let contacts = store::list_contacts_in(
        &engine.db.lock().unwrap(),
        &account,
        &query,
        limit,
        sort,
        directory,
        source,
    )?;
    Ok(json!(store::ContactList { contacts }))
}

/// A page of the threads with the correspondent `addr`, newest first, from
/// `before_cursor`: `limit` of them (50 by default, at most 200).
pub fn contact_threads(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let addr = req_str(p, "addr")?;
    anyhow::ensure!(!addr.trim().is_empty(), "addr is required");
    let limit = p
        .get("limit")
        .and_then(Value::as_u64)
        .map(|limit| limit as u32)
        .unwrap_or(50)
        .clamp(1, 200) as usize;
    let page = store::contact_thread_page(
        &engine.db.lock().unwrap(),
        &addr,
        p.get("before_cursor").and_then(Value::as_str),
        limit,
    )?;
    Ok(crate::thread_list::typed_page(page))
}

/// Read or write contact notes: settings, but only those under
/// [`NOTE_PREFIX`], so neither command reaches any other setting.
pub(super) async fn note(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    command: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    if command == "contacts.noteGet" {
        let keys: Vec<&str> = p
            .get("keys")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|key| key.starts_with(NOTE_PREFIX))
            .collect();
        return prefs::dispatch(engine, host, "app.prefsGet", &json!({ "keys": keys })).await;
    }
    let key = req_str(p, "key")?;
    anyhow::ensure!(key.starts_with(NOTE_PREFIX), "not a contact note: {key}");
    prefs::dispatch(engine, host, "app.prefsSet", p).await
}
