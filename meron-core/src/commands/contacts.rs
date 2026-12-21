//! Contacts: the correspondents the frontend suggests and lists
//! (`mail.suggestContacts`), the threads with one (`mail.contactThreads`),
//! and the user's notes on them (`contacts.noteGet`, `contacts.noteSet`),
//! kept as settings under `contact_note:<address>`.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{
    AppPrefsGetParams, AppPrefsSetParams, CommandHost, ContactsNoteGetParams,
    ContactsNoteSetParams, MailContactThreadsParams, MailSuggestContactsParams, parse, prefs,
};
use crate::engine::Engine;
use crate::store;

/// The settings prefix a contact note is kept under.
const NOTE_PREFIX: &str = "contact_note:";

/// Recipient autocomplete and the Contacts panel (`directory`): distinct
/// correspondents from cached messages, matched against `query`, in the
/// order `sort` names (frequency by default); only addresses no address
/// book holds (`unsaved`), or for autocomplete, which collected addresses
/// it offers (`from`).
pub(super) fn suggest(engine: &Arc<Engine>, p: MailSuggestContactsParams) -> anyhow::Result<Value> {
    let sort = store::ContactSort::parse(&p.sort);
    let source = store::ContactSource::from_params(p.unsaved, &p.from);
    let contacts = store::list_contacts_in(
        &engine.db.lock().unwrap(),
        &p.account,
        &p.query,
        p.limit.unwrap_or(8),
        sort,
        p.directory,
        source,
    )?;
    Ok(json!(store::ContactList { contacts }))
}

/// A page of the threads with the correspondent `addr`, newest first, from
/// `before_cursor`: `limit` of them (50 by default, at most 200). Mobile
/// asks too, with its request's JSON.
pub fn contact_threads(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let p: MailContactThreadsParams = parse("mail.contactThreads", p)?;
    anyhow::ensure!(!p.addr.trim().is_empty(), "addr is required");
    let limit = p.limit.unwrap_or(50).clamp(1, 200) as usize;
    let page = store::contact_thread_page(
        &engine.db.lock().unwrap(),
        &p.addr,
        p.before_cursor.as_deref(),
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
        let mut p: ContactsNoteGetParams = parse(command, p)?;
        p.keys.retain(|key| key.starts_with(NOTE_PREFIX));
        let keys = p.keys;
        return prefs::get(
            engine,
            host,
            AppPrefsGetParams {
                keys,
                ..Default::default()
            },
        );
    }
    let p: ContactsNoteSetParams = parse(command, p)?;
    anyhow::ensure!(
        p.key.starts_with(NOTE_PREFIX),
        "not a contact note: {}",
        p.key
    );
    prefs::set(
        engine,
        host,
        AppPrefsSetParams {
            key: p.key,
            value: p.value,
            seq: None,
            session: String::new(),
            notify_windows: false,
        },
    )
}
