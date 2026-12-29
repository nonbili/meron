//! The people of a smart folder grouped by person, and the mail exchanged with
//! each: one conversation per person, across threads, folders and accounts.
//!
//! Only one-to-one mail counts, that whose From, To and Cc name one address
//! besides the user's own, and only with people the user has written to: that
//! leaves out group mail, newsletters and notifications. The folders picked for
//! the smart folder decide who is listed; the conversation is all mail with
//! them in those accounts, so replies in Sent and archived mail are in it.

use super::contacts::{AccountFolders, account_folders, own_addresses, written_to};
use crate::imap::MessageHeader;
use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// Someone the user exchanges mail with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Correspondent {
    /// The display name, empty when no message gave one.
    pub name: String,
    pub addr: String,
    /// The account this is the mail in, where the smart folder keeps accounts
    /// apart; absent where one conversation spans them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    /// When the newest message was written, in epoch seconds.
    pub date: i64,
    pub subject: String,
    /// How the newest message begins, empty while it isn't downloaded.
    pub preview: String,
    /// Whether the user wrote the newest message.
    pub outgoing: bool,
    /// Unread messages from them.
    pub unread: u32,
}

/// People, newest message first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PeopleList {
    pub people: Vec<Correspondent>,
    /// Unread messages from everyone in the smart folder, listed here or not.
    pub unread: u32,
    /// Whether there are more than were asked for.
    pub more: bool,
}

/// A message exchanged with a person; its header names the folder.
#[derive(Clone)]
pub struct PersonMail {
    pub account: String,
    pub header: MessageHeader,
}

impl PersonMail {
    /// Its place in the conversation.
    fn position(&self) -> (i64, &str, &str, u32) {
        let MessageHeader {
            date, folder, uid, ..
        } = &self.header;
        (*date, &self.account, folder, *uid)
    }
}

/// The accounts `folders` are of, each once. Local folders have a store of
/// their own, which isn't read here.
fn accounts_of(folders: &[(String, String)]) -> Vec<&str> {
    let mut accounts: Vec<&str> = Vec::new();
    for (account, _) in folders {
        if !super::is_local_account(account) && !accounts.contains(&account.as_str()) {
            accounts.push(account);
        }
    }
    accounts
}

fn role_of(all: &AccountFolders, account: &str, folder: &str) -> &'static str {
    let folders = all.get(account).map(Vec::as_slice).unwrap_or_default();
    let special_use = folders
        .iter()
        .find(|known| known.name == folder)
        .and_then(|known| known.special_use.as_deref());
    super::resolve_folder_role(folder, special_use, folders)
}

/// The account's folders with cached mail, as a JSON list, without those whose
/// mail is no part of a conversation.
fn conversation_folders(conn: &Connection, all: &AccountFolders, account: &str) -> Result<String> {
    let mut stmt =
        conn.prepare_cached("SELECT DISTINCT folder FROM contacts WHERE account = ?1")?;
    let mut folders = stmt
        .query_map([account], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    folders.retain(|folder| !matches!(role_of(all, account, folder), "junk" | "trash" | "drafts"));
    Ok(serde_json::to_string(&folders)?)
}

/// The messages `ids` name, without the copies: a message is often in several
/// folders (Gmail's All Mail and Inbox), or came to two accounts. Rows synced
/// without their body carry no Message-ID, so copies are told by sender, date
/// and subject, and only across folders: two in one folder are two messages.
/// The unread copy stands for the others, as in a thread. `with` tells whom a
/// message was exchanged with: alike ones sent to two people are no copies.
fn load<K: Eq + std::hash::Hash>(
    conn: &Connection,
    ids: &[i64],
    with: impl Fn(i64) -> K,
) -> Result<Vec<(i64, PersonMail)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT m.id, m.account, m.folder, m.uid, m.subject, m.from_name, m.from_addr, m.date,
                m.seen, m.starred, m.thread_key
         FROM messages m WHERE m.id IN (SELECT value FROM json_each(?1))
         ORDER BY m.seen, m.id",
    )?;
    let rows = stmt.query_map([serde_json::to_string(ids)?], |row| {
        let uid: u32 = row.get(3)?;
        Ok((
            row.get::<_, i64>(0)?,
            PersonMail {
                account: row.get(1)?,
                header: MessageHeader {
                    uid,
                    folder: row.get(2)?,
                    subject: row.get(4)?,
                    from_name: row.get(5)?,
                    from_addr: row.get(6)?,
                    date: row.get(7)?,
                    seen: row.get::<_, i64>(8)? != 0,
                    starred: row.get::<_, i64>(9)? != 0,
                    thread_key: row
                        .get::<_, Option<String>>(10)?
                        .filter(|key| !key.is_empty())
                        .unwrap_or_else(|| format!("uid:{uid}")),
                    ..Default::default()
                },
            },
        ))
    })?;
    let mut seen: HashMap<(K, String, i64, String), HashMap<(String, String), usize>> =
        HashMap::new();
    let mut messages = Vec::new();
    for row in rows {
        let (id, mail) = row?;
        let header = &mail.header;
        let places = seen
            .entry((
                with(id),
                header.from_addr.trim().to_lowercase(),
                header.date,
                header.subject.clone(),
            ))
            .or_default();
        let place = (mail.account.clone(), header.folder.clone());
        let count = places.get(&place).copied().unwrap_or(0) + 1;
        // The nth of these in one folder is a copy of the nth in another.
        let copy = places.values().any(|others| *others >= count);
        places.insert(place, count);
        if !copy {
            messages.push((id, mail));
        }
    }
    Ok(messages)
}

/// The people the user exchanges mail with, of whom `folders` hold some, whose
/// name or address has `query` in it: the `limit` with the newest mail.
/// With `apart`, someone is listed once for each account, for the mail in it.
pub fn people(
    conn: &Connection,
    folders: &[(String, String)],
    query: &str,
    limit: usize,
    apart: bool,
) -> Result<PeopleList> {
    let all = account_folders(conn)?;
    let own = own_addresses(conn)?;
    let own_json = serde_json::to_string(&own)?;
    let written = written_to(conn, "", &all)?;
    let picked: HashSet<(&str, String)> = folders
        .iter()
        .map(|(account, folder)| (account.as_str(), crate::mail_model::canon_folder(folder)))
        .collect();

    // Whom a message is with, and in which account if those are kept apart.
    type With = (String, Option<String>);
    let mut listed: HashSet<With> = HashSet::new();
    let mut mail: HashMap<i64, With> = HashMap::new();
    for account in accounts_of(folders) {
        let mut stmt = conn.prepare_cached(
            "SELECT message_id, min(folder), min(addr_key) FROM contact_participants
             WHERE account = ?1 AND folder IN (SELECT value FROM json_each(?2))
               AND addr_key NOT IN (SELECT value FROM json_each(?3))
             GROUP BY message_id HAVING min(addr_key) = max(addr_key)",
        )?;
        let rows = stmt.query_map(
            params![
                account,
                conversation_folders(conn, &all, account)?,
                own_json
            ],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )?;
        for row in rows {
            let (id, folder, key) = row?;
            // Folded again: SQLite's `lower()` leaves non-ASCII capitals alone.
            let key = key.to_lowercase();
            if own.contains(&key) || !written.contains(&key) {
                continue;
            }
            let with = (key, apart.then(|| account.to_string()));
            if picked.contains(&(account, crate::mail_model::canon_folder(&folder))) {
                listed.insert(with.clone());
            }
            mail.insert(id, with);
        }
    }
    mail.retain(|_, with| listed.contains(with));

    struct Tally {
        newest: PersonMail,
        unread: u32,
    }
    let ids: Vec<i64> = mail.keys().copied().collect();
    let mut tallies: HashMap<&With, Tally> = HashMap::new();
    let is_outgoing = |mail: &PersonMail| {
        own.contains(&mail.header.from_addr.trim().to_lowercase())
            || role_of(&all, &mail.account, &mail.header.folder) == "sent"
    };
    for (id, message) in load(conn, &ids, |id| &mail[&id])? {
        let unread = u32::from(!message.header.seen && !is_outgoing(&message));
        match tallies.entry(&mail[&id]) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Tally {
                    newest: message,
                    unread,
                });
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                let tally = entry.get_mut();
                tally.unread += unread;
                if message.position() > tally.newest.position() {
                    tally.newest = message;
                }
            }
        }
    }

    let unread = tallies.values().map(|tally| tally.unread).sum();

    // The names the directory gives them: an address book's, or the most used.
    let names: HashMap<String, super::Contact> =
        super::list_contacts(conn, "", "", u32::MAX, super::ContactSort::Frequent, false)?
            .into_iter()
            .map(|contact| (contact.addr.to_lowercase(), contact))
            .collect();
    let query = query.trim().to_lowercase();
    let mut found: Vec<(super::Contact, Option<String>, Tally)> = tallies
        .into_iter()
        .map(|((key, account), tally)| {
            let known = names.get(key);
            let contact = super::Contact {
                name: known.map(|known| known.name.clone()).unwrap_or_default(),
                addr: known.map_or(key, |known| &known.addr).clone(),
            };
            (contact, account.clone(), tally)
        })
        .filter(|(contact, _, _)| {
            contact.name.to_lowercase().contains(&query)
                || contact.addr.to_lowercase().contains(&query)
        })
        .collect();
    found.sort_by(|(_, _, a), (_, _, b)| b.newest.position().cmp(&a.newest.position()));
    let more = found.len() > limit;
    found.truncate(limit);

    let people = found
        .into_iter()
        .map(|(contact, account_id, tally)| {
            let newest = tally.newest;
            let uid = newest.header.uid;
            let preview =
                super::card_previews(conn, &newest.account, &newest.header.folder, &[uid])?
                    .remove(&uid)
                    .unwrap_or_default();
            Ok(Correspondent {
                name: contact.name,
                addr: contact.addr,
                account_id,
                date: newest.header.date,
                preview,
                outgoing: is_outgoing(&newest),
                subject: newest.header.subject,
                unread: tally.unread,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(PeopleList {
        people,
        unread,
        more,
    })
}

/// The newest `limit` messages exchanged with `addr` in the accounts of
/// `folders`, oldest first, before `cursor`; the cursor of the page before; and
/// the accounts the whole conversation has mail in, on this page or not.
pub fn person_mail_page(
    conn: &Connection,
    folders: &[(String, String)],
    addr: &str,
    cursor: Option<&str>,
    limit: usize,
) -> Result<(Vec<PersonMail>, Option<String>, Vec<String>)> {
    let all = account_folders(conn)?;
    let own = serde_json::to_string(&own_addresses(conn)?)?;
    let key = addr.trim().to_lowercase();
    let mut ids: Vec<i64> = Vec::new();
    for account in accounts_of(folders) {
        // As they are stored: SQLite folds only ASCII.
        let mut spellings = vec![key.clone()];
        if !key.is_ascii() {
            let mut stmt =
                conn.prepare_cached("SELECT DISTINCT addr_key FROM contacts WHERE account = ?1")?;
            for stored in stmt.query_map([account], |row| row.get::<_, String>(0))? {
                let stored = stored?;
                if stored != key && stored.to_lowercase() == key {
                    spellings.push(stored);
                }
            }
        }
        let mut stmt = conn.prepare_cached(
            "SELECT DISTINCT p.message_id FROM contact_participants p
             WHERE p.account = ?1 AND p.folder IN (SELECT value FROM json_each(?2))
               AND p.addr_key IN (SELECT value FROM json_each(?3))
               AND NOT EXISTS (
                 SELECT 1 FROM contact_participants other
                 WHERE other.message_id = p.message_id AND other.addr_key <> p.addr_key
                   AND other.addr_key NOT IN (SELECT value FROM json_each(?4)))",
        )?;
        let rows = stmt.query_map(
            params![
                account,
                conversation_folders(conn, &all, account)?,
                serde_json::to_string(&spellings)?,
                own
            ],
            |row| row.get(0),
        )?;
        for id in rows {
            ids.push(id?);
        }
    }
    let mut mail: Vec<PersonMail> = load(conn, &ids, |_| ())?
        .into_iter()
        .map(|(_, mail)| mail)
        .collect();
    mail.sort_by(|a, b| a.position().cmp(&b.position()));
    let accounts = accounts_of(folders)
        .into_iter()
        .filter(|account| mail.iter().any(|mail| mail.account == *account))
        .map(str::to_string)
        .collect();
    if let Some(cursor) = cursor.filter(|cursor| !cursor.is_empty()) {
        let (date, account, folder, uid): (i64, String, String, u32) =
            serde_json::from_str(cursor)?;
        mail.retain(|mail| mail.position() < (date, &account, &folder, uid));
    }
    let start = mail.len().saturating_sub(limit);
    let page = mail.split_off(start);
    let next = match page.first() {
        Some(first) if start > 0 => Some(serde_json::to_string(&first.position())?),
        _ => None,
    };
    Ok((page, next, accounts))
}
