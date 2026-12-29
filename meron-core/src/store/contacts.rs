//! Recipient autocomplete from correspondents seen in the store.

use super::ENCRYPTED_COLUMN;
use anyhow::Result;
use rusqlite::{Connection, params};

/// Each account's folders, by its id.
pub(super) type AccountFolders = std::collections::HashMap<String, Vec<crate::imap::Folder>>;

/// Cached mail involving an exact address, across folders and accounts. Never
/// match body text (or a substring of another person's address).
pub fn contact_messages(
    conn: &Connection,
    addr: &str,
) -> Result<Vec<(String, crate::imap::MessageHeader)>> {
    let addr = addr.trim();
    // FTS narrows candidates before exact JSON participant checks. Short
    // addresses fall back to the scan (the trigram index cannot answer them).
    let candidate = if addr.chars().count() >= 3 {
        "AND m.id IN (SELECT rowid FROM messages_fts WHERE messages_fts MATCH ?2
          UNION SELECT rowid FROM messages_recipients_fts WHERE messages_recipients_fts MATCH ?3)"
    } else {
        "AND (?2 IS NOT NULL AND ?3 IS NOT NULL)"
    };
    let phrase = format!("\"{}\"", addr.replace('"', "\"\""));
    let mut stmt = conn.prepare(&format!(
        "SELECT uid, subject, from_name, from_addr, date, seen, starred, thread_key,
                json_extract(json, '$.to'), COALESCE(json_extract(json, '$.message_id'), ''),
                account, folder, json_extract(json, '$.cc'), {ENCRYPTED_COLUMN}
         FROM messages m WHERE uid <> 0 {candidate} AND ?1 IS NOT NULL
         ORDER BY date DESC, uid DESC, account, folder",
    ))?;
    let rows = stmt.query_map(
        params![addr, format!("from_addr : {phrase}"), phrase],
        |row| {
            let mut header = super::search_header_from_row(row)?;
            header.folder = row.get(11)?;
            let cc = super::parse_recipients_json(row.get(12)?);
            let key = addr.to_lowercase();
            let matches = header.from_addr.to_lowercase() == key
                || header
                    .to
                    .iter()
                    .chain(cc.iter())
                    .any(|r| r.addr.to_lowercase() == key);
            let account: String = row.get(10)?;
            Ok(matches.then_some((account, header)))
        },
    )?;
    let candidates = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut excluded = std::collections::HashMap::new();
    let mut messages = Vec::new();
    for (account, header) in candidates.into_iter().flatten() {
        let key = (account.clone(), header.folder.clone());
        let hidden = match excluded.get(&key) {
            Some(hidden) => *hidden,
            None => {
                let role = super::folder_role(conn, &account, &header.folder)?;
                let hidden = matches!(role.as_str(), "junk" | "trash");
                excluded.insert(key, hidden);
                hidden
            }
        };
        if !hidden {
            messages.push((account, header));
        }
    }
    Ok(messages)
}

/// Build details only for the requested page. Grouping first preserves thread
/// identities across folders, but expensive counts/tags/roles stay page-sized.
pub fn contact_thread_page(
    conn: &Connection,
    addr: &str,
    cursor: Option<&str>,
    limit: usize,
) -> Result<serde_json::Value> {
    use std::collections::{BTreeMap, HashSet};
    let mut accounts = BTreeMap::<String, Vec<_>>::new();
    for (account, header) in contact_messages(conn, addr)? {
        accounts.entry(account).or_default().push(header);
    }
    // Same correspondent identity as every other thread list: a thread whose
    // newest message is the user's own reply still shows the other party.
    for (account, headers) in &mut accounts {
        super::apply_card_identity(conn, account, "INBOX", headers);
    }
    let identity = |account: &str, folder: &str, key: &str| {
        if key.starts_with("uid:") {
            format!("{account}\n{folder}\n{key}")
        } else {
            format!("{account}\n{key}")
        }
    };
    let mut candidates = Vec::new();
    for (account, headers) in &accounts {
        for card in super::group_thread_cards(headers.clone(), "INBOX") {
            candidates.push((
                card.header.date,
                identity(account, &card.header.folder, &card.thread_key),
            ));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let after: Option<(i64, String)> = cursor
        .filter(|v| !v.is_empty())
        .map(serde_json::from_str)
        .transpose()?;
    if let Some((date, key)) = after {
        candidates.retain(|(d, k)| *d < date || (*d == date && *k > key));
    }
    let more = candidates.len() > limit;
    candidates.truncate(limit);
    let next = if more {
        candidates.last().map(serde_json::to_string).transpose()?
    } else {
        None
    };
    let selected: HashSet<_> = candidates.iter().map(|(_, key)| key.clone()).collect();
    let mut threads = Vec::new();
    for (account, headers) in accounts {
        let headers: Vec<_> = headers
            .into_iter()
            .filter(|h| {
                selected.contains(&identity(&account, &h.folder, &super::card_thread_key(h)))
            })
            .collect();
        if headers.is_empty() {
            continue;
        }
        let drafts = super::draft_thread_keys(conn, &account)?;
        threads.extend(crate::mail_model::thread_cards_json(
            conn, &account, "INBOX", headers, &drafts,
        )?);
    }
    threads.sort_by(|a, b| {
        b["date"]
            .as_i64()
            .cmp(&a["date"].as_i64())
            .then_with(|| a["thread_id"].as_str().cmp(&b["thread_id"].as_str()))
    });
    Ok(serde_json::json!({ "threads": threads, "next_cursor": next }))
}

/// A correspondent surfaced for recipient autocomplete.
#[derive(serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Contact {
    /// The display name, empty when no message gave one.
    pub name: String,
    pub addr: String,
}

/// Correspondents matching a search, in the order asked for.
#[derive(serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContactList {
    pub contacts: Vec<Contact>,
}

/// Suggest contacts for recipient autocomplete, drawn from both the senders and
/// the To/Cc recipients of cached messages. Results are distinct by address and
/// ranked by how many messages the address appears on. An empty `query` returns
/// the top correspondents; otherwise we match the substring against address and
/// display name. When `account` is empty we search across all accounts (unified
/// compose).
///
/// Reads the `contacts` directory the `messages` triggers keep (see migration
/// `0024_contacts_by_folder`), matching in Rust so a name's non-ASCII case folds,
/// which SQLite's `lower()` doesn't.
pub fn suggest_contacts(
    conn: &Connection,
    account: &str,
    query: &str,
    limit: u32,
) -> Result<Vec<Contact>> {
    list_contacts(conn, account, query, limit, ContactSort::Frequent, false)
}

/// How [`list_contacts`] orders its results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactSort {
    /// Best match first while searching, then most messages.
    Frequent,
    /// By display name (the address when there is none), A to Z.
    Name,
    /// Newest message first.
    Recent,
}

impl ContactSort {
    /// Unknown values fall back to [`ContactSort::Frequent`], the autocomplete
    /// order, so older clients keep their behaviour.
    pub fn parse(value: &str) -> Self {
        match value {
            "name" => Self::Name,
            "recent" => Self::Recent,
            _ => Self::Frequent,
        }
    }
}

/// [`suggest_contacts`] in a chosen order. Only [`ContactSort::Frequent`]
/// puts the best match first: the Contacts panel's other orders hold while
/// its search narrows them.
///
/// A `directory` listing (the Contacts panel) leaves out the user's own
/// addresses, which every sent message counts, and, until a search asks for
/// them, automated senders nobody writes back to. Autocomplete keeps both:
/// mailing yourself is a real use.
pub fn list_contacts(
    conn: &Connection,
    account: &str,
    query: &str,
    limit: u32,
    sort: ContactSort,
    directory: bool,
) -> Result<Vec<Contact>> {
    list_contacts_in(
        conn,
        account,
        query,
        limit,
        sort,
        directory,
        ContactSource::All,
    )
}

/// Which contacts [`list_contacts_in`] lists, by whether an enabled address
/// book holds their address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactSource {
    /// Everyone: the address books and the people known from mail.
    All,
    /// Only the people known only from mail ("Only in your mail").
    Unsaved,
    /// The people in an address book, the user's own addresses, and those
    /// the user has sent mail to: autocomplete without everyone who only
    /// ever wrote in, or was copied in (newsletters, shops, strangers).
    Written,
    /// Only the people in an address book (and the user's own addresses):
    /// autocomplete when the user keeps collected addresses out of it.
    Saved,
}

impl ContactSource {
    /// From a request's `unsaved` flag and its `from`: which collected
    /// addresses autocomplete offers, `written` or `none` (anything else:
    /// every one).
    pub fn from_params(unsaved: bool, from: &str) -> Self {
        match (unsaved, from) {
            (true, _) => Self::Unsaved,
            (false, "written") => Self::Written,
            (false, "none") => Self::Saved,
            _ => Self::All,
        }
    }
}

/// [`list_contacts`] limited to the contacts `source` names.
pub fn list_contacts_in(
    conn: &Connection,
    account: &str,
    query: &str,
    limit: u32,
    sort: ContactSort,
    directory: bool,
    source: ContactSource,
) -> Result<Vec<Contact>> {
    use std::collections::{HashMap, HashSet};

    let q = query.trim().to_lowercase();
    let own: HashSet<String> =
        if directory || matches!(source, ContactSource::Saved | ContactSource::Written) {
            own_addresses(conn)?
        } else {
            HashSet::new()
        };
    let hide_automated = directory && q.is_empty();
    // Resolve metadata once, not once per contact. Folder roles can change
    // after messages were cached, so exclusion belongs on the read side, not
    // in the participant triggers. Missing metadata still uses name heuristics.
    // Roles as `folder_role` resolves them, account by account, so the
    // directory hides the same folders a contact's thread history does.
    let account_folders = account_folders(conn)?;
    let mut folder_roles = HashMap::new();
    for (account, folders) in &account_folders {
        for folder in folders {
            let role =
                super::resolve_folder_role(&folder.name, folder.special_use.as_deref(), folders);
            folder_roles.insert((account.clone(), folder.name.clone()), role);
        }
    }
    let account_filter = if account.is_empty() {
        "?1 = ''"
    } else {
        "account = ?1"
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT addr_key, addr, name, count, last_date, account, folder
         FROM contacts WHERE {account_filter}
         ORDER BY addr_key, name"
    ))?;
    let rows = stmt.query_map(params![account], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, u32>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
        ))
    })?;

    // One entry per address, across accounts and the names it came with.
    struct Tally {
        names: Vec<(String, u32, bool)>,
        addr: String,
        count: u32,
        last_date: i64,
    }
    let mut tallies: HashMap<String, Tally> = HashMap::new();
    for row in rows {
        let (key, addr, name, count, last_date, account, folder) = row?;
        let folders = account_folders
            .get(&account)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let role = folder_roles
            .entry((account.clone(), folder.clone()))
            .or_insert_with(|| super::resolve_folder_role(&folder, None, folders));
        if matches!(*role, "junk" | "trash") {
            continue;
        }
        // Folded again: SQLite's `lower()` leaves non-ASCII capitals alone.
        let entry = tallies.entry(key.to_lowercase()).or_insert_with(|| Tally {
            names: Vec::new(),
            addr: String::new(),
            count: 0,
            last_date: 0,
        });
        entry.count += count;
        entry.last_date = entry.last_date.max(last_date);
        // Casing differs between rows; take one regardless of their order.
        if addr > entry.addr {
            entry.addr = addr;
        }
        if !name.is_empty() {
            match entry.names.iter_mut().find(|(seen, _, _)| *seen == name) {
                Some((_, seen, _)) => *seen += count,
                None => entry.names.push((name, count, false)),
            }
        }
    }

    // Book contacts are separate records, but the directory and composer
    // return one suggestion per mailbox address across all contact sources.
    let booked = crate::carddav::contacts(conn)?;
    match source {
        ContactSource::All => {}
        ContactSource::Unsaved => {
            for (_, addr) in &booked {
                tallies.remove(&addr.to_lowercase());
            }
        }
        ContactSource::Saved | ContactSource::Written => {
            let saved: HashSet<String> = booked
                .iter()
                .map(|(_, addr)| addr.to_lowercase())
                .chain(own.iter().cloned())
                .collect();
            let written = if source == ContactSource::Written {
                written_to(conn, account, &account_folders)?
            } else {
                Default::default()
            };
            tallies.retain(|key, _| saved.contains(key) || written.contains(key));
        }
    }
    for (name, addr) in booked
        .into_iter()
        .filter(|_| source != ContactSource::Unsaved)
    {
        let entry = tallies.entry(addr.to_lowercase()).or_insert_with(|| Tally {
            names: Vec::new(),
            addr,
            count: 0,
            last_date: 0,
        });
        if !name.is_empty() {
            if let Some((_, _, saved)) = entry.names.iter_mut().find(|(known, _, _)| *known == name)
            {
                *saved = true;
            } else {
                entry.names.push((name, 0, true));
            }
        }
    }

    // How well `text` holds the query: 0 at its start or a word's, 1 inside
    // a word.
    let rank = |text: &str| -> Option<u8> {
        let text = text.to_lowercase();
        let at = text.find(&q)?;
        let word_start = !text[..at]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        Some(if word_start { 0 } else { 1 })
    };
    // Prefer an address-book name, then the most frequent; ties go to the alphabetically first, for a
    // stable pick.
    let top = |names: &[&(String, u32, bool)]| {
        names
            .iter()
            .rev()
            .max_by(|a, b| (a.2, a.1).cmp(&(b.2, b.1)).then_with(|| b.0.cmp(&a.0)))
            .map(|(name, _, _)| name.clone())
            .unwrap_or_default()
    };
    struct Hit {
        rank: u8,
        count: u32,
        last_date: i64,
        name: String,
        addr: String,
    }
    let mut hits: Vec<Hit> = tallies
        .into_values()
        .filter_map(|t| {
            let key = t.addr.to_lowercase();
            if (directory && own.contains(&key)) || (hide_automated && is_automated_address(&key)) {
                return None;
            }
            let all: Vec<_> = t.names.iter().collect();
            if q.is_empty() {
                return Some(Hit {
                    rank: 0,
                    count: t.count,
                    last_date: t.last_date,
                    name: top(&all),
                    addr: t.addr,
                });
            }
            let named: Vec<_> = t
                .names
                .iter()
                .filter_map(|entry| Some((entry, rank(&entry.0)?)))
                .collect();
            let name_rank = named.iter().map(|(_, rank)| *rank).min();
            if let Some(addr_rank) = rank(&t.addr) {
                return Some(Hit {
                    rank: name_rank.map_or(addr_rank, |name_rank| name_rank.min(addr_rank)),
                    count: t.count,
                    last_date: t.last_date,
                    name: top(&all),
                    addr: t.addr,
                });
            }
            // Matched by name alone: rank it, and show it, by the names that
            // match. A shared sender (a notifications address carrying each
            // actor's name) mustn't outrank a person on its other names' mail.
            let matching: Vec<_> = named.iter().map(|(entry, _)| *entry).collect();
            Some(Hit {
                rank: name_rank?,
                count: matching.iter().map(|(_, count, _)| count).sum(),
                last_date: t.last_date,
                name: top(&matching),
                addr: t.addr,
            })
        })
        .collect();
    let label = |hit: &Hit| {
        if hit.name.is_empty() {
            hit.addr.to_lowercase()
        } else {
            hit.name.to_lowercase()
        }
    };
    let by_addr = |a: &Hit, b: &Hit| a.addr.to_lowercase().cmp(&b.addr.to_lowercase());
    match sort {
        ContactSort::Frequent => hits.sort_by(|a, b| {
            a.rank
                .cmp(&b.rank)
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| by_addr(a, b))
        }),
        ContactSort::Name => {
            hits.sort_by_cached_key(|hit| (label(hit), hit.addr.to_lowercase()));
        }
        ContactSort::Recent => hits.sort_by(|a, b| {
            b.last_date
                .cmp(&a.last_date)
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| by_addr(a, b))
        }),
    }
    hits.truncate(limit as usize);
    Ok(hits
        .into_iter()
        .map(|hit| Contact {
            name: hit.name,
            addr: hit.addr,
        })
        .collect())
}

/// Every account's cached folders, as [`super::resolve_folder_role`] reads them.
pub(super) fn account_folders(conn: &Connection) -> Result<AccountFolders> {
    let mut account_folders: AccountFolders = AccountFolders::new();
    let mut folders = conn.prepare("SELECT account, name, special_use FROM folders")?;
    for row in folders.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    })? {
        let (account, name, special_use) = row?;
        account_folders
            .entry(account)
            .or_default()
            .push(crate::imap::Folder {
                name,
                special_use,
                ..Default::default()
            });
    }
    Ok(account_folders)
}

/// Everyone the user has sent mail to from `account` ('' for every
/// account), lowercased: the To and Cc of each cached message that went
/// out, whatever folder it sits in now. As in
/// [`super::account_message_is_outgoing`], that is mail in a server's Sent
/// folder (by the role the server gives it, or its name), or mail from one of
/// the account's own addresses; never a draft, which has not gone anywhere.
/// A message from our address that carries delivery headers was received,
/// not sent (a shared address used as an alias), where the body cache has
/// told. One pass over the messages, reading only outgoing ones.
///
/// Autocomplete asks on each keystroke, so the set is kept between asks for
/// as long as the cached mail neither grows nor shrinks and the folders and
/// own addresses stay the same; a message moved between folders can leave it
/// a little behind until then.
pub(super) fn written_to(
    conn: &Connection,
    account: &str,
    account_folders: &AccountFolders,
) -> Result<std::sync::Arc<std::collections::HashSet<String>>> {
    type Kept = Option<(String, std::sync::Arc<std::collections::HashSet<String>>)>;
    static KEPT: std::sync::Mutex<Kept> = std::sync::Mutex::new(None);
    // Databases in memory have no path to tell them apart by.
    let path = conn.path().unwrap_or_default();
    if path.is_empty() {
        return Ok(std::sync::Arc::new(read_written_to(
            conn,
            account,
            account_folders,
        )?));
    }
    let (count, last): (i64, i64) = conn.query_row(
        "SELECT count(*), COALESCE(max(id), 0) FROM messages",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let folders: std::collections::BTreeSet<_> = account_folders
        .iter()
        .flat_map(|(account, folders)| {
            folders
                .iter()
                .map(move |folder| (account, &folder.name, &folder.special_use))
        })
        .collect();
    let key = format!(
        "{}\n{account}\n{count}\n{last}\n{:?}\n{folders:?}",
        path,
        own_addresses(conn)?
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
    );
    if let Some((kept, set)) = KEPT.lock().unwrap().as_ref()
        && *kept == key
    {
        return Ok(set.clone());
    }
    let set = std::sync::Arc::new(read_written_to(conn, account, account_folders)?);
    *KEPT.lock().unwrap() = Some((key, set.clone()));
    Ok(set)
}

fn read_written_to(
    conn: &Connection,
    account: &str,
    account_folders: &AccountFolders,
) -> Result<std::collections::HashSet<String>> {
    let mut sent = Vec::new();
    let mut drafts = Vec::new();
    let mut own = Vec::new();
    let mut accounts = std::collections::HashSet::new();
    let mut stmt = conn.prepare(
        "SELECT DISTINCT account, folder FROM messages WHERE uid <> 0 AND (?1 = '' OR account = ?1)",
    )?;
    for row in stmt.query_map([account], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })? {
        let (account, folder) = row?;
        let folders = account_folders
            .get(&account)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let special_use = folders
            .iter()
            .find(|known| known.name == folder)
            .and_then(|known| known.special_use.as_deref());
        match super::resolve_folder_role(&folder, special_use, folders) {
            // A local folder's name is the user's own, not a server's Sent.
            "sent" if !super::is_local_account(&account) => sent.push([account.clone(), folder]),
            "drafts" => drafts.push([account.clone(), folder]),
            _ => {}
        }
        if accounts.insert(account.clone()) {
            for addr in super::self_addrs(conn, &account) {
                own.push([account.clone(), addr]);
            }
        }
    }
    let pairs = |list: &[[String; 2]]| serde_json::to_string(list).unwrap_or_default();
    let mut stmt = conn.prepare(
        "WITH sent AS (SELECT json_extract(value, '$[0]') AS account, json_extract(value, '$[1]') AS folder
                       FROM json_each(?2)),
              drafts AS (SELECT json_extract(value, '$[0]') AS account, json_extract(value, '$[1]') AS folder
                         FROM json_each(?3)),
              own AS (SELECT json_extract(value, '$[0]') AS account, json_extract(value, '$[1]') AS addr
                      FROM json_each(?4))
         SELECT DISTINCT lower(trim(json_extract(e.value, '$.addr')))
         FROM messages m, json_each(m.json) field, json_each(field.value) e
         WHERE m.uid <> 0 AND (?1 = '' OR m.account = ?1)
           AND (m.account, m.folder) NOT IN (SELECT account, folder FROM drafts)
           AND ((m.account, m.folder) IN (SELECT account, folder FROM sent)
                OR ((m.account, lower(trim(COALESCE(m.from_addr, '')))) IN (SELECT account, addr FROM own)
                    AND NOT COALESCE(json_extract(m.json, '$.delivered'), 0)))
           AND field.key IN ('to', 'cc') AND field.type = 'array' AND e.type = 'object'",
    )?;
    let written = stmt
        .query_map(
            params![account, pairs(&sent), pairs(&drafts), pairs(&own)],
            |row| row.get::<_, Option<String>>(0),
        )?
        .filter_map(|addr| addr.transpose())
        .collect::<rusqlite::Result<std::collections::HashSet<String>>>()?;
    // Folded again: SQLite's `lower()` leaves non-ASCII capitals alone.
    Ok(written
        .into_iter()
        .map(|addr| addr.to_lowercase())
        .filter(|addr| !addr.is_empty())
        .collect())
}

/// Every account's address and send-as aliases, lowercased.
pub(super) fn own_addresses(conn: &Connection) -> Result<std::collections::HashSet<String>> {
    let accounts: Vec<(String, String)> = conn
        .prepare("SELECT id, email FROM accounts")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut own = std::collections::HashSet::new();
    for (id, email) in accounts {
        own.insert(email.trim().to_lowercase());
        for alias in super::account_aliases(conn, &id)? {
            own.insert(alias.email.trim().to_lowercase());
        }
    }
    own.remove("");
    Ok(own)
}

/// An address that sends but doesn't read replies: `no-reply@`,
/// `account-security-noreply@`, `comment@noreply.github.com`, bounce handlers
/// and the like. Only the first domain label is checked for no-reply patterns.
pub(super) fn is_automated_address(addr: &str) -> bool {
    let (local, domain) = addr.split_once('@').unwrap_or((addr, ""));
    let local = local.to_lowercase();
    let is_no_reply = |part: &str| {
        let squashed: String = part
            .to_lowercase()
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | '.'))
            .collect();
        squashed.contains("noreply") || squashed.contains("donotreply")
    };
    is_no_reply(&local)
        || is_no_reply(domain.split('.').next().unwrap_or(""))
        || matches!(
            local.as_str(),
            "mailer-daemon"
                | "postmaster"
                | "bounce"
                | "bounces"
                | "notification"
                | "notifications"
        )
}
