//! The people of a smart folder grouped by person, and the mail exchanged with
//! each: one conversation per person, across threads, folders and accounts.
//!
//! Only one-to-one mail counts, that whose From, To and Cc name one address
//! besides the user's own: that leaves out group mail. Someone the user never
//! wrote to is listed for having written themselves, not for newsletters and
//! notifications, unless the smart folder takes those in: see [`Listing`]. The folders picked for the smart folder decide
//! who is listed; the conversation is all mail with them in those accounts, so
//! replies in Sent and archived mail are in it.

use super::contacts::{
    AccountFolders, account_folders, is_automated_address, own_addresses, written_to,
};
use crate::imap::MessageHeader;
use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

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
    /// The account the newest message is in: the one to write to them from.
    pub last_account_id: String,
    /// When the newest message was written, in epoch seconds.
    pub date: i64,
    pub subject: String,
    /// How the newest message begins, empty while it isn't downloaded.
    pub preview: String,
    /// Whether the user wrote the newest message.
    pub outgoing: bool,
    /// Unread messages from them.
    pub unread: u32,
    /// Messages in the smart folder's own folders: those archiving, reporting
    /// or trashing this person's mail takes.
    pub placed: u32,
    /// Tells those messages from any other: moving them takes it, so that mail
    /// that came in since is not moved along unseen.
    pub placed_key: String,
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

/// What the copies of a message have in common: sender, date and subject.
type Identity = (String, i64, String);

impl PersonMail {
    fn identity(&self) -> Identity {
        let header = &self.header;
        (
            header.from_addr.trim().to_lowercase(),
            header.date,
            header.subject.clone(),
        )
    }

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
    let mut seen: HashMap<(K, Identity), HashMap<(String, String), usize>> = HashMap::new();
    let mut messages = Vec::new();
    for row in rows {
        let (id, mail) = row?;
        let header = &mail.header;
        let places = seen.entry((with(id), mail.identity())).or_default();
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

/// How a smart folder lists people. What it takes in of senders the user never
/// wrote to matters for those alone: all mail with the others is listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Listing {
    /// List someone once for each account, for the mail in it.
    pub apart: bool,
    /// Take in mail from addresses that don't read replies, such as sign-in codes.
    pub automated: bool,
    /// Take in mail that came through a mailing list or a bulk sender,
    /// whatever its address.
    pub newsletters: bool,
}

impl Listing {
    /// Whether mail from `key`, an address never written to, is taken in.
    fn takes_stranger(self, key: &str, bulk: bool) -> bool {
        if bulk {
            self.newsletters
        } else {
            self.automated || !is_automated_address(key)
        }
    }
}

/// What an account's mail tells of those the user never wrote to, by message.
/// Mail synced before this was read is in neither until its body is downloaded.
#[derive(Default)]
struct Senders {
    /// Came through a mailing list or a bulk sender: no part of a conversation,
    /// unless the user wrote back.
    bulk: HashSet<i64>,
    /// Known not to have.
    personal: HashSet<i64>,
}

impl Senders {
    fn read(conn: &Connection, account: &str) -> Result<Self> {
        let mut senders = Self::default();
        let mut stmt = conn.prepare_cached(
            "SELECT id, json_extract(json, '$.mailing_list')
             FROM messages INDEXED BY messages_mailing_list_idx
             WHERE account = ?1 AND json_extract(json, '$.mailing_list') IS NOT NULL",
        )?;
        let mut rows = stmt.query([account])?;
        while let Some(row) = rows.next()? {
            let kind = if row.get(1)? {
                &mut senders.bulk
            } else {
                &mut senders.personal
            };
            kind.insert(row.get(0)?);
        }
        Ok(senders)
    }
}

/// [`Senders::bulk`], of these messages only.
fn bulk_among(conn: &Connection, account: &str, ids: &[i64]) -> Result<HashSet<i64>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id FROM messages INDEXED BY messages_mailing_list_idx
         WHERE account = ?1 AND json_extract(json, '$.mailing_list') = 1
           AND json_extract(json, '$.mailing_list') IS NOT NULL
           AND id IN (SELECT value FROM json_each(?2))",
    )?;
    let bulk = stmt.query_map(params![account, serde_json::to_string(ids)?], |row| {
        row.get(0)
    })?;
    Ok(bulk.collect::<rusqlite::Result<_>>()?)
}

/// Whom a message is with, and in which account if those are kept apart.
type With = (String, Option<String>);

/// The one-to-one mail of the people a smart folder lists.
struct PeopleMail {
    all: AccountFolders,
    own: HashSet<String>,
    /// By message, copies included.
    with: HashMap<i64, With>,
    /// Those in the picked folders, by account and folder; not in Sent.
    placed: HashMap<i64, (String, String)>,
    /// Those people as the directory has them, by address in lower case: named
    /// by an address book, or by the most used name.
    known: HashMap<String, super::Contact>,
}

impl PeopleMail {
    /// Whether the user wrote it, so it is never unread.
    fn outgoing(&self, mail: &PersonMail) -> bool {
        self.own
            .contains(&mail.header.from_addr.trim().to_lowercase())
            || role_of(&self.all, &mail.account, &mail.header.folder) == "sent"
    }

    fn contact(&self, key: &str) -> super::Contact {
        let known = self.known.get(key);
        super::Contact {
            name: known.map(|known| known.name.clone()).unwrap_or_default(),
            addr: known.map_or(key, |known| &known.addr).to_string(),
        }
    }

    /// Whether the name or address has `query`, in lower case, in it.
    fn matches(&self, key: &str, query: &str) -> bool {
        let contact = self.contact(key);
        contact.name.to_lowercase().contains(query) || contact.addr.to_lowercase().contains(query)
    }
}

/// The mail of everyone `folders` hold some of, as `listing` has it. `unlisted` takes in those without mail in `folders` as well.
fn people_mail(
    conn: &Connection,
    folders: &[(String, String)],
    listing: Listing,
    unlisted: bool,
) -> Result<PeopleMail> {
    let all = account_folders(conn)?;
    let own = own_addresses(conn)?;
    let own_json = serde_json::to_string(&own)?;
    let written = written_to(conn, "", &all)?;
    let picked: HashSet<(&str, String)> = folders
        .iter()
        .map(|(account, folder)| (account.as_str(), crate::mail_model::canon_folder(folder)))
        .collect();

    let mut listed: HashSet<With> = HashSet::new();
    let mut mail: HashMap<i64, With> = HashMap::new();
    let mut placed: HashMap<i64, (String, String)> = HashMap::new();
    for account in accounts_of(folders) {
        let senders = Senders::read(conn, account)?;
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
            if own.contains(&key) {
                continue;
            }
            let stranger = !written.contains(&key);
            let bulk = senders.bulk.contains(&id);
            if stranger && !listing.takes_stranger(&key, bulk) {
                continue;
            }
            // Mail not known to be either may be a newsletter.
            let lists = !stranger || listing.newsletters || senders.personal.contains(&id);
            let with = (key, listing.apart.then(|| account.to_string()));
            if picked.contains(&(account, crate::mail_model::canon_folder(&folder))) {
                if lists {
                    listed.insert(with.clone());
                }
                if role_of(&all, account, &folder) != "sent" {
                    placed.insert(id, (account.to_string(), folder));
                }
            }
            mail.insert(id, with);
        }
    }
    if !unlisted {
        mail.retain(|_, with| listed.contains(with));
        placed.retain(|id, _| mail.contains_key(id));
    }
    let known = super::list_contacts(conn, "", "", u32::MAX, super::ContactSort::Frequent, false)?
        .into_iter()
        .map(|contact| (contact.addr.to_lowercase(), contact))
        .collect();
    Ok(PeopleMail {
        all,
        own,
        with: mail,
        placed,
        known,
    })
}

/// Which people to list.
#[derive(Debug, Clone, Default)]
pub struct PeopleFilter {
    /// Only those whose name or address holds this.
    pub query: String,
    pub listing: Listing,
    /// Only those with unread mail.
    pub unread: bool,
    /// Someone listed though they have none: their address, and the account if
    /// those are kept apart.
    pub keep: Option<(String, Option<String>)>,
}

/// The people the user exchanges one-to-one mail with, of whom `folders` hold
/// some: the `limit` with the newest mail.
pub fn people(
    conn: &Connection,
    folders: &[(String, String)],
    filter: &PeopleFilter,
    limit: usize,
) -> Result<PeopleList> {
    let gathered = people_mail(conn, folders, filter.listing, false)?;
    let mail = &gathered.with;

    struct Tally {
        newest: PersonMail,
        unread: u32,
    }
    let ids: Vec<i64> = mail.keys().copied().collect();
    let mut tallies: HashMap<&With, Tally> = HashMap::new();
    for (id, message) in load(conn, &ids, |id| &mail[&id])? {
        let unread = u32::from(!message.header.seen && !gathered.outgoing(&message));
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
    let placed = placed_mail(conn, &gathered)?;

    let query = filter.query.trim().to_lowercase();
    let keep = filter
        .keep
        .as_ref()
        .map(|(addr, account)| (addr.trim().to_lowercase(), account.clone()));
    let mut found: Vec<(&With, Tally)> = tallies
        .into_iter()
        .filter(|(with, tally)| {
            !filter.unread || tally.unread > 0 || keep.as_ref().is_some_and(|keep| keep == *with)
        })
        .filter(|((key, _), _)| gathered.matches(key, &query))
        .collect();
    found.sort_by(|(_, a), (_, b)| b.newest.position().cmp(&a.newest.position()));
    let rest = found.split_off(limit.min(found.len()));
    // The one to keep is listed however old their mail is.
    let (kept, rest): (Vec<_>, Vec<_>) = rest
        .into_iter()
        .partition(|(with, _)| filter.unread && keep.as_ref() == Some(*with));
    found.extend(kept);
    let more = !rest.is_empty();

    let people = found
        .into_iter()
        .map(|(with, tally)| {
            let (key, account_id) = with;
            let contact = gathered.contact(key);
            let newest = tally.newest;
            let uid = newest.header.uid;
            let preview =
                super::card_previews(conn, &newest.account, &newest.header.folder, &[uid])?
                    .remove(&uid)
                    .unwrap_or_default();
            Ok(Correspondent {
                name: contact.name,
                addr: contact.addr,
                account_id: account_id.clone(),
                last_account_id: newest.account.clone(),
                date: newest.header.date,
                preview,
                outgoing: gathered.outgoing(&newest),
                subject: newest.header.subject,
                unread: tally.unread,
                placed: placed
                    .get(with)
                    .map_or(0, |placed| placed.values().map(Vec::len).sum::<usize>())
                    as u32,
                placed_key: placed.get(with).map(placed_key).unwrap_or_default(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(PeopleList {
        people,
        unread,
        more,
    })
}

/// Which of the unread mail to take; all of it by default.
#[derive(Debug, Clone, Default)]
pub struct UnreadOnly {
    /// Of this address, and in this account if those are kept apart.
    pub person: Option<(String, Option<String>)>,
    /// These messages, by account, folder and uid; the user's own too, which
    /// count as unread nowhere but can be marked so by hand.
    pub messages: Option<Vec<(String, String, u32)>>,
}

/// The unread mail [`people`] counts, by account and folder. Every unread copy
/// is in it, as one left unread would still count.
pub fn people_unread(
    conn: &Connection,
    folders: &[(String, String)],
    listing: Listing,
    only: &UnreadOnly,
) -> Result<BTreeMap<(String, String), Vec<u32>>> {
    // A conversation can stay open after its last message in `folders` is gone.
    let gathered = people_mail(conn, folders, listing, only.messages.is_some())?;
    let person = only
        .person
        .as_ref()
        .map(|(addr, account)| (addr.trim().to_lowercase(), account.clone()));
    let ids: Vec<i64> = gathered
        .with
        .iter()
        .filter(|(_, with)| person.as_ref().is_none_or(|person| person == *with))
        .map(|(id, _)| *id)
        .collect();
    let mut unread: BTreeMap<(String, String), Vec<u32>> = BTreeMap::new();
    // Each is of its own, so that none is left out as a copy.
    let mut mail = load(conn, &ids, |id| id)?;
    if let Some(messages) = &only.messages {
        // As in `load`: a copy of the nth alike in one folder is the nth in
        // another, and the others are messages of their own.
        let mut alike: HashMap<_, usize> = HashMap::new();
        let nth: HashMap<i64, usize> = mail
            .iter()
            .map(|(id, mail)| {
                let place = (mail.account.clone(), mail.header.folder.clone());
                let count = alike
                    .entry((&gathered.with[id], mail.identity(), place))
                    .or_default();
                *count += 1;
                (*id, *count)
            })
            .collect();
        let key = |id: &i64, mail: &PersonMail| (&gathered.with[id], mail.identity(), nth[id]);
        let named: HashSet<_> = messages
            .iter()
            .filter_map(|(account, folder, uid)| {
                mail.iter().find(|(_, mail)| {
                    (&mail.account, &mail.header.folder, mail.header.uid) == (account, folder, *uid)
                })
            })
            .map(|(id, mail)| key(id, mail))
            .collect();
        mail.retain(|(id, mail)| named.contains(&key(id, mail)));
    }
    for (_, message) in mail {
        if !message.header.seen && (only.messages.is_some() || !gathered.outgoing(&message)) {
            let PersonMail { account, header } = message;
            unread
                .entry((account, header.folder))
                .or_default()
                .push(header.uid);
        }
    }
    Ok(unread)
}

/// Messages by account and folder, their uids in order.
pub type Placed = BTreeMap<(String, String), Vec<u32>>;

/// What tells these messages from any other selection.
pub fn placed_key(placed: &Placed) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{placed:?}").as_bytes());
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The mail in the picked folders, by whom it is with.
fn placed_mail<'a>(
    conn: &Connection,
    gathered: &'a PeopleMail,
) -> Result<HashMap<&'a With, Placed>> {
    let ids: Vec<i64> = gathered.placed.keys().copied().collect();
    let mut stmt = conn.prepare_cached(
        "SELECT id, uid FROM messages WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY uid",
    )?;
    let mut rows = stmt.query([serde_json::to_string(&ids)?])?;
    let mut placed: HashMap<&With, Placed> = HashMap::new();
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        placed
            .entry(&gathered.with[&id])
            .or_default()
            .entry(gathered.placed[&id].clone())
            .or_default()
            .push(row.get(1)?);
    }
    Ok(placed)
}

/// The mail exchanged with `addr`, in `account` if those are kept apart, that
/// lies in `folders`: what taking someone out of the list moves. Replies in
/// Sent stay where they are.
pub fn person_placed(
    conn: &Connection,
    folders: &[(String, String)],
    listing: Listing,
    addr: &str,
    account: Option<&str>,
) -> Result<Placed> {
    let gathered = people_mail(conn, folders, listing, false)?;
    let person = (addr.trim().to_lowercase(), account.map(str::to_string));
    Ok(placed_mail(conn, &gathered)?
        .remove(&person)
        .unwrap_or_default())
}

/// The newest `limit` messages exchanged with `addr` in the accounts of
/// `folders`, oldest first, before `cursor`; the cursor of the page before; and
/// the accounts the whole conversation has mail in, on this page or not.
pub fn person_mail_page(
    conn: &Connection,
    folders: &[(String, String)],
    listing: Listing,
    addr: &str,
    cursor: Option<&str>,
    limit: usize,
) -> Result<(Vec<PersonMail>, Option<String>, Vec<String>)> {
    let all = account_folders(conn)?;
    let own = serde_json::to_string(&own_addresses(conn)?)?;
    let key = addr.trim().to_lowercase();
    let stranger = !written_to(conn, "", &all)?.contains(&key);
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
        let mut found = rows.collect::<rusqlite::Result<Vec<i64>>>()?;
        if stranger {
            let bulk = bulk_among(conn, account, &found)?;
            found.retain(|id| listing.takes_stranger(&key, bulk.contains(id)));
        }
        ids.extend(found);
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
