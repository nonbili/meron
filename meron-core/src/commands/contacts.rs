//! Contacts: the correspondents the frontend suggests and lists
//! (`mail.suggestContacts`), the threads with one (`mail.contactThreads`),
//! the people of a smart folder grouped by person (`mail.people`,
//! `mail.markPeopleRead`, `mail.movePerson`) and the mail exchanged with one
//! (`mail.personMessages`), and the user's notes on them
//! (`contacts.noteGet`, `contacts.noteSet`), kept as settings under `contact_note:<address>`.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{
    AppPrefsGetParams, AppPrefsSetParams, CommandHost, ContactsNoteGetParams,
    ContactsNoteSetParams, MailContactThreadsParams, MailMarkPeopleReadParams,
    MailMovePersonParams, MailPeopleParams, MailPersonMessagesParams, MailSuggestContactsParams,
    parse, placement, prefs,
};
use crate::engine::{Engine, run_db};
use crate::{mail_model, store, thread_read};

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

/// How the smart folder `account_id` addresses lists people.
fn view_listing(db: &rusqlite::Connection, account_id: &str) -> anyhow::Result<store::Listing> {
    Ok(store::custom_views(db)?
        .iter()
        .find(|view| store::view_id(account_id) == Some(&view.id))
        .map(store::CustomView::listing)
        .unwrap_or_default())
}

/// The people the user exchanges mail with in a smart folder, whoever wrote or
/// was written to last first (see [`store::people`]).
pub(super) async fn people(engine: &Arc<Engine>, p: MailPeopleParams) -> anyhow::Result<Value> {
    let limit = p.limit.unwrap_or(200).clamp(1, 2000) as usize;
    let list = run_db(&engine.db, "mail.people", move |db| {
        let folders = view_folders(db, &p.account_id)?;
        let filter = store::PeopleFilter {
            query: p.query,
            listing: view_listing(db, &p.account_id)?,
            unread: p.unread_only,
            keep: p.keep_addr.map(|addr| (addr, p.keep_account)),
        };
        store::people(db, &folders, &filter, limit)
    })
    .await?;
    Ok(json!(list))
}

fn ensure_lists_people(db: &rusqlite::Connection, account_id: &str) -> anyhow::Result<()> {
    let lists_people = store::custom_views(db)?
        .iter()
        .any(|view| store::view_id(account_id) == Some(&view.id) && view.lists_people());
    anyhow::ensure!(lists_people, "This smart folder isn't grouped by person");
    Ok(())
}

/// Mark read the mail [`people`] counts as unread, or that of one person or one
/// message of it, and no other in the smart folder: `{ ok, updated, failures }`
/// with the folders' counts, an account that failed listed in `failures` while
/// the rest go on.
pub(super) async fn mark_people_read(
    engine: &Arc<Engine>,
    p: MailMarkPeopleReadParams,
) -> anyhow::Result<Value> {
    let place = |id: &String| {
        let (place, uid) = id.rsplit_once('#')?;
        let (account, folder) = place.split_once('#')?;
        Some((account.to_string(), folder.to_string(), uid.parse().ok()?))
    };
    let messages = p
        .message_ids
        .map(|ids| ids.iter().map(place).collect::<Option<Vec<_>>>())
        .map(|named| named.ok_or_else(|| anyhow::anyhow!("not a message id")))
        .transpose()?;
    let only = store::UnreadOnly {
        person: p.addr.map(|addr| (addr, p.only_account)),
        messages,
    };
    let unread = run_db(&engine.db, "mail.markPeopleRead", move |db| {
        let folders = view_folders(db, &p.account_id)?;
        // One that lists threads or matches shows other mail than this counts.
        ensure_lists_people(db, &p.account_id)?;
        let listing = view_listing(db, &p.account_id)?;
        store::people_unread(db, &folders, listing, &only)
    })
    .await?;
    let mut updated = 0;
    let mut failures: Vec<Value> = Vec::new();
    let mut counts = mail_model::UnreadCounts::default();
    for ((account, folder), uids) in unread {
        // Its other folders would only wait for the same server.
        if failures
            .iter()
            .any(|failed| failed["account_id"] == account.as_str())
        {
            continue;
        }
        let request = json!({ "account": account, "folder": folder, "uids": uids, "seen": true });
        match super::mark_read(engine, &request).await {
            Ok(result) => {
                updated += uids.len();
                counts.absorb(mail_model::UnreadCounts::of(&result));
            }
            Err(err) => {
                failures.push(json!({ "account_id": account, "message": format!("{err:#}") }))
            }
        }
    }
    let mut result = json!({ "ok": failures.is_empty(), "updated": updated, "failures": failures });
    counts.write(&mut result);
    Ok(result)
}

/// Archive, report as spam or move to Trash the mail with one person that lies
/// in the folders of a smart folder: `{ ok, moved, moves, failures }` with the
/// folders' counts. Each of `moves` tells where mail was and is, so that it can
/// be moved back; an account that failed is in `failures` while the rest go on.
pub(super) async fn move_person(
    engine: &Arc<Engine>,
    p: MailMovePersonParams,
) -> anyhow::Result<Value> {
    anyhow::ensure!(!p.addr.trim().is_empty(), "addr is required");
    let role = p.target_role;
    anyhow::ensure!(
        matches!(role.as_str(), "archive" | "junk" | "trash"),
        "not a place to move a person's mail to: {role}"
    );
    let placed = run_db(&engine.db, "mail.movePerson", move |db| {
        ensure_lists_people(db, &p.account_id)?;
        let folders = view_folders(db, &p.account_id)?;
        let listing = view_listing(db, &p.account_id)?;
        store::person_placed(db, &folders, listing, &p.addr, p.only_account.as_deref())
    })
    .await?;
    anyhow::ensure!(
        placed.is_empty() || store::placed_key(&placed) == p.placed_key,
        "This person's mail changed meanwhile. Nothing was moved."
    );
    let mut moved = 0;
    let mut moves: Vec<Value> = Vec::new();
    let mut failures: Vec<Value> = Vec::new();
    let mut counts = mail_model::UnreadCounts::default();
    for ((account, folder), uids) in placed {
        // Its other folders would only wait for the same server.
        if failures
            .iter()
            .any(|failed| failed["account_id"] == account.as_str())
        {
            continue;
        }
        match move_placed(engine, &account, &folder, &uids, &role).await {
            // It lies there already.
            Ok(None) => {}
            Ok(Some(result)) => {
                moved += uids.len();
                counts.absorb(mail_model::UnreadCounts::of(&result));
                moves.push(json!({
                    "account_id": account,
                    "folder_id": folder,
                    "target_folder_id": result["target_folder"],
                    "target_uids": result["target_uids"],
                }));
            }
            Err(err) => {
                failures.push(json!({ "account_id": account, "message": format!("{err:#}") }))
            }
        }
    }
    let mut result =
        json!({ "ok": failures.is_empty(), "moved": moved, "moves": moves, "failures": failures });
    counts.write(&mut result);
    Ok(result)
}

/// Move `uids` of `folder` to the account's folder of `role`; None if that is
/// where they are. Never deletes for good, as deleting does in the folder the
/// server takes for Trash.
async fn move_placed(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    uids: &[u32],
    role: &str,
) -> anyhow::Result<Option<Value>> {
    let target = match role {
        "archive" => crate::engine::archive_folder(engine, account)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Archive folder not found for this account"))?,
        // As deleting finds it.
        "trash" => engine
            .with_read_session(account, |session| {
                Box::pin(async move { crate::imap::find_trash_folder(session).await })
            })
            .await?
            .ok_or_else(|| anyhow::anyhow!("Trash folder not found for this account"))?,
        _ => {
            let folders = store::get_folders(&engine.db.lock().unwrap(), account)?;
            // The one the server flags, over one that is only named so.
            folders
                .iter()
                .find(|folder| folder.special_use.as_deref() == Some(role))
                .or_else(|| folders.iter().find(|folder| folder.role == role))
                .map(|folder| folder.name.clone())
                .ok_or_else(|| anyhow::anyhow!("Spam folder not found for this account"))?
        }
    };
    if mail_model::canon_folder(&target) == mail_model::canon_folder(folder) {
        return Ok(None);
    }
    let request = json!({
        "account": account, "folder": folder, "uids": uids, "target_folder": target,
    });
    placement::move_messages(engine, &request).await.map(Some)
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
        let listing = view_listing(db, &p.account_id)?;
        store::person_mail_page(
            db,
            &folders,
            listing,
            &p.addr,
            p.before_cursor.as_deref(),
            limit,
        )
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
