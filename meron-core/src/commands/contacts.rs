//! Contacts: the correspondents the frontend suggests and lists
//! (`mail.suggestContacts`), the threads with one (`mail.contactThreads`),
//! the people of a smart folder grouped by person (`mail.people`) and the mail
//! exchanged with one (`mail.personMessages`), and the user's notes on them (`contacts.noteGet`, `contacts.noteSet`),
//! kept as settings under `contact_note:<address>`.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{
    AppPrefsGetParams, AppPrefsSetParams, CommandHost, ContactsNoteGetParams,
    ContactsNoteSetParams, MailContactThreadsParams, MailPeopleParams, MailPersonMessagesParams,
    MailSuggestContactsParams, parse, prefs,
};
use crate::engine::{Engine, run_db};
use crate::{store, thread_read};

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

/// The folders of the smart folder `account_id` addresses.
fn view_folders(
    db: &rusqlite::Connection,
    account_id: &str,
) -> anyhow::Result<Vec<(String, String)>> {
    let view = store::view_id(account_id)
        .ok_or_else(|| anyhow::anyhow!("not a smart folder: {account_id}"))?;
    store::view_folders(db, view)
}

/// The people the user exchanges mail with in a smart folder, whoever wrote or
/// was written to last first (see [`store::people`]).
pub(super) async fn people(engine: &Arc<Engine>, p: MailPeopleParams) -> anyhow::Result<Value> {
    let limit = p.limit.unwrap_or(200).clamp(1, 2000) as usize;
    let list = run_db(&engine.db, "mail.people", move |db| {
        let folders = view_folders(db, &p.account_id)?;
        let apart = store::custom_views(db)?.iter().any(|view| {
            store::view_id(&p.account_id) == Some(&view.id) && view.keeps_accounts_apart()
        });
        store::people(db, &folders, &p.query, limit, apart)
    })
    .await?;
    Ok(json!(list))
}

/// A page of the mail exchanged with one person, oldest first, in the accounts
/// of a smart folder.
pub(super) async fn person_messages(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: MailPersonMessagesParams,
) -> anyhow::Result<Value> {
    anyhow::ensure!(!p.addr.trim().is_empty(), "addr is required");
    let limit = p.limit.unwrap_or(20).clamp(1, 200) as usize;
    let (mail, next_cursor, accounts) = run_db(&engine.db, "mail.personMessages", move |db| {
        let mut folders = view_folders(db, &p.account_id)?;
        if let Some(only) = &p.only_account {
            folders.retain(|(account, _)| account == only);
        }
        store::person_mail_page(db, &folders, &p.addr, p.before_cursor.as_deref(), limit)
    })
    .await?;
    let messages =
        thread_read::read_person_page(engine, mail, engine.host.media_root(), |account| {
            host.thread_bodies_fetched(account)
        })
        .await?;
    Ok(serde_json::to_value(thread_read::PersonPage {
        messages,
        accounts,
        next_cursor,
    })?)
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
