//! Tags on cached mail.
//!
//! `message_tags` is the source of truth, so a tag works on every account,
//! online or not. On a server that stores keywords it is mirrored there, which
//! carries it to other devices and clients.
//!
//! A tag belongs to the message rather than to one mailbox copy: rows are keyed
//! by [`TAG_KEY_SQL`], which survives a move. Each copy's `server_tags` records
//! what that copy last showed, so sync merges the *change*: a copy that simply
//! never had a keyword (a fresh COPY, a folder without keyword support) says
//! nothing, and only a keyword that was there and went away removes a tag.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::tags::{FORWARDED, is_user_tag};

use super::{now_unix, split_thread_key, thread_uids_by_folder};

const SYNCED: i64 = 0;
/// Added here, not yet on every copy on the server.
const PENDING_ADD: i64 = 1;
/// Removed here, possibly still on the server. Hidden from every read.
const PENDING_REMOVE: i64 = 2;
/// Removed everywhere a moment ago. Kept for [`STALE_ECHO_SECS`], hidden like a
/// pending removal, so a sync already on the wire cannot bring the tag back.
const REMOVED: i64 = 3;
/// SQL for the states a reader sees.
pub(super) const LIVE_STATES: &str = "(0, 1)";

/// A sync that was on the wire when a tag changed here reports the state from
/// before the change. For this long after a local change, a keyword going
/// missing may be that echo, and the local change wins: it is pushed again. If
/// it really was another client removing it just then, the two still converge,
/// which waiting for a later look would not promise: CONDSTORE reports a change
/// once.
const STALE_ECHO_SECS: i64 = 120;

/// A message's tag key: its normalized Message-ID, or its location when it has
/// none. Must match the expression of `messages_tag_key_idx` exactly, or
/// SQLite won't use the index. That index (migration 0022) and the rule
/// triggers of migration 0028 hold a frozen copy of this expression: change
/// it only together with a new migration that recreates them.
pub(super) const TAG_KEY_SQL: &str = "COALESCE(NULLIF(lower(trim(COALESCE(json_extract(json, '$.message_id'), ''), ' <>')), ''), 'uid:' || folder || ':' || uid)";

fn parse_server_tags(text: Option<&str>) -> BTreeSet<String> {
    text.unwrap_or_default()
        .split(' ')
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .collect()
}

fn format_server_tags(tags: &BTreeSet<String>) -> String {
    tags.iter().cloned().collect::<Vec<_>>().join(" ")
}

fn set_server_tags(
    conn: &Connection,
    account: &str,
    folder: &str,
    uid: u32,
    tags: &BTreeSet<String>,
) -> Result<()> {
    conn.prepare_cached(
        "UPDATE messages SET server_tags = ?4 WHERE account = ?1 AND folder = ?2 AND uid = ?3",
    )?
    .execute(params![account, folder, uid, format_server_tags(tags)])?;
    Ok(())
}

/// The tag keys of the given mailbox copies.
pub fn message_tag_keys(
    conn: &Connection,
    account: &str,
    targets: &BTreeMap<String, Vec<u32>>,
) -> Result<Vec<String>> {
    let mut keys = BTreeSet::new();
    for (folder, uids) in targets {
        keys.extend(
            message_tag_keys_in_folder(conn, account, folder, uids)?
                .into_iter()
                .flatten(),
        );
    }
    Ok(keys.into_iter().collect())
}

/// The tag key for each UID, in input order, including empty slots for absent mail.
pub fn message_tag_keys_in_folder(
    conn: &Connection,
    account: &str,
    folder: &str,
    uids: &[u32],
) -> Result<Vec<Option<String>>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {TAG_KEY_SQL} FROM messages WHERE account = ?1 AND folder = ?2 AND uid = ?3"
    ))?;
    Ok(uids
        .iter()
        .map(|uid| {
            stmt.query_row(params![account, folder, uid], |row| row.get(0))
                .optional()
        })
        .collect::<rusqlite::Result<_>>()?)
}

/// Add and remove tags on messages. With `mirrored`, the change also waits to
/// be pushed to the server; the local account has no server to wait for.
pub fn change_tags(
    conn: &Connection,
    account: &str,
    keys: &[String],
    add: &[String],
    remove: &[String],
    mirrored: bool,
) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    write_tag_changes(&tx, account, keys, add, remove, mirrored)?;
    tx.commit()?;
    Ok(())
}

/// [`change_tags`], inside the caller's transaction.
pub(super) fn write_tag_changes(
    tx: &Connection,
    account: &str,
    keys: &[String],
    add: &[String],
    remove: &[String],
    mirrored: bool,
) -> Result<()> {
    let now = now_unix();
    for key in keys {
        for tag in add {
            let state = if mirrored { PENDING_ADD } else { SYNCED };
            tx.execute(
                "INSERT INTO message_tags(account, tag_key, tag, state, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(account, tag_key, tag) DO UPDATE SET
                   state = CASE WHEN state IN (?6, ?7) THEN ?4 ELSE state END,
                   updated_at = ?5",
                params![account, key, tag, state, now, PENDING_REMOVE, REMOVED],
            )?;
        }
        // Asked to do both, the tag stays.
        for tag in remove.iter().filter(|tag| !add.contains(tag)) {
            if mirrored {
                tx.execute(
                    "UPDATE message_tags SET state = ?4, updated_at = ?5
                     WHERE account = ?1 AND tag_key = ?2 AND tag = ?3 AND state <> ?6",
                    params![account, key, tag, PENDING_REMOVE, now, REMOVED],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM message_tags WHERE account = ?1 AND tag_key = ?2 AND tag = ?3",
                    params![account, key, tag],
                )?;
            }
        }
    }
    Ok(())
}

/// Which copies a tag change applies to: the given messages, or a whole thread
/// in every folder it spans. Tags read as a property of the conversation, so it
/// takes all of it, Sent replies included.
pub fn tag_targets(
    conn: &Connection,
    account: &str,
    folder: &str,
    thread_key: &str,
    uids: &[u32],
) -> Result<BTreeMap<String, Vec<u32>>> {
    if !uids.is_empty() {
        return Ok(BTreeMap::from([(folder.to_string(), uids.to_vec())]));
    }
    let (root, subject) = split_thread_key(thread_key);
    // A `uid:` key names one message, even after a resync gave its row a real
    // thread key that the lookup below would no longer find it by.
    if let Some(uid) = root.strip_prefix("uid:").and_then(|uid| uid.parse().ok()) {
        return Ok(BTreeMap::from([(folder.to_string(), vec![uid])]));
    }
    thread_uids_by_folder(conn, account, folder, &root, subject.as_deref(), false)
}

/// Apply a tag change to the given copies, and return the tags they now carry.
/// See [`change_tags`].
pub fn retag(
    conn: &Connection,
    account: &str,
    targets: &BTreeMap<String, Vec<u32>>,
    add: &[String],
    remove: &[String],
    mirrored: bool,
) -> Result<Vec<String>> {
    let keys = message_tag_keys(conn, account, targets)?;
    change_tags(conn, account, &keys, add, remove, mirrored)?;
    let tags: BTreeSet<String> = tags_by_key(conn, account, &keys)?
        .into_values()
        .flatten()
        .filter(|tag| is_user_tag(tag))
        .collect();
    Ok(tags.into_iter().collect())
}

/// The tags of the given copies, to carry to another account or store with
/// [`apply_carried_tags`]. Two steps, so a caller moving between stores never
/// holds one store's lock while waiting for the other's. A location key means
/// nothing elsewhere, so a message without a Message-ID leaves its tags behind.
pub fn carried_tags(
    conn: &Connection,
    account: &str,
    copies: &BTreeMap<String, Vec<u32>>,
) -> Result<HashMap<String, Vec<String>>> {
    let keys = message_tag_keys(conn, account, copies)?;
    let mut tags = tags_by_key(conn, account, &keys)?;
    tags.retain(|key, _| !key.starts_with("uid:"));
    Ok(tags)
}

/// See [`carried_tags`].
pub fn apply_carried_tags(
    conn: &Connection,
    account: &str,
    carried: HashMap<String, Vec<String>>,
    mirrored: bool,
) -> Result<()> {
    for (key, tags) in carried {
        change_tags(conn, account, &[key], &tags, &[], mirrored)?;
    }
    Ok(())
}

/// Restore a backed-up tag. Never over a row already here: an edit made since
/// the export is kept. It starts pending, as the server may not have it.
pub fn restore_tag(conn: &Connection, account: &str, key: &str, tag: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO message_tags(account, tag_key, tag, state, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![account, key, tag, PENDING_ADD, now_unix()],
    )?;
    Ok(())
}

/// Merge what the server shows on one mailbox copy. See the module docs.
pub fn observe_server_tags(
    conn: &Connection,
    account: &str,
    folder: &str,
    uid: u32,
    observed: &[String],
) -> Result<()> {
    let row = conn
        .prepare_cached(&format!(
            "SELECT server_tags, {TAG_KEY_SQL} FROM messages
             WHERE account = ?1 AND folder = ?2 AND uid = ?3"
        ))?
        .query_row(params![account, folder, uid], |row| {
            Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?))
        })
        .optional()?;
    let Some((previous, key)) = row else {
        return Ok(());
    };
    let observed: BTreeSet<String> = observed.iter().cloned().collect();
    let first_look = previous.is_none();
    let previous = parse_server_tags(previous.as_deref());
    if !first_look && previous == observed {
        return Ok(());
    }
    let now = now_unix();
    for tag in observed.difference(&previous) {
        let row: Option<(i64, i64)> = tag_row(conn, account, &key, tag)?;
        match row {
            // Just removed here. As with an add, the local change wins, and
            // pushing it again settles a real re-add elsewhere just the same.
            Some((REMOVED, updated_at)) if now - updated_at < STALE_ECHO_SECS => {
                set_tag_state(conn, account, &key, tag, PENDING_REMOVE)?;
            }
            Some((REMOVED, _)) => set_tag_state(conn, account, &key, tag, SYNCED)?,
            Some(_) => {}
            // `updated_at` dates local changes; this is not one. Copies still
            // without it are for the push to bring level.
            None => {
                let state = if other_copy_lacks_tag(conn, account, &key, folder, uid, tag)? {
                    PENDING_ADD
                } else {
                    SYNCED
                };
                conn.prepare_cached(
                    "INSERT INTO message_tags(account, tag_key, tag, state, updated_at)
                     VALUES (?1, ?2, ?3, ?4, 0)",
                )?
                .execute(params![account, key, tag, state])?;
            }
        }
    }
    for tag in previous.difference(&observed) {
        let row = tag_row(conn, account, &key, tag)?;
        match row {
            Some((SYNCED, updated_at)) if now - updated_at < STALE_ECHO_SECS => {
                set_tag_state(conn, account, &key, tag, PENDING_ADD)?;
            }
            Some((SYNCED, _)) => {
                if other_copy_has_tag(conn, account, &key, folder, uid, tag)? {
                    // Removed elsewhere: follow through on the remaining copies.
                    set_tag_state(conn, account, &key, tag, PENDING_REMOVE)?;
                } else {
                    conn.prepare_cached(
                        "DELETE FROM message_tags
                         WHERE account = ?1 AND tag_key = ?2 AND tag = ?3",
                    )?
                    .execute(params![account, key, tag])?;
                }
            }
            _ => {}
        }
    }
    // A copy seen for the first time and missing a tag is not a removal, but
    // other clients reading this copy should still find the tag on it.
    if first_look {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT tag FROM message_tags
             WHERE account = ?1 AND tag_key = ?2 AND state = {SYNCED}"
        ))?;
        let carried = stmt
            .query_map(params![account, key], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for tag in carried.iter().filter(|tag| !observed.contains(*tag)) {
            set_tag_state(conn, account, &key, tag, PENDING_ADD)?;
        }
    }
    set_server_tags(conn, account, folder, uid, &observed)
}

fn tag_row(conn: &Connection, account: &str, key: &str, tag: &str) -> Result<Option<(i64, i64)>> {
    Ok(conn
        .prepare_cached(
            "SELECT state, updated_at FROM message_tags
             WHERE account = ?1 AND tag_key = ?2 AND tag = ?3",
        )?
        .query_row(params![account, key, tag], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()?)
}

fn set_tag_state(conn: &Connection, account: &str, key: &str, tag: &str, state: i64) -> Result<()> {
    conn.prepare_cached(
        "UPDATE message_tags SET state = ?4, updated_at = ?5
         WHERE account = ?1 AND tag_key = ?2 AND tag = ?3",
    )?
    .execute(params![account, key, tag, state, now_unix()])?;
    Ok(())
}

fn other_copy_has_tag(
    conn: &Connection,
    account: &str,
    key: &str,
    folder: &str,
    uid: u32,
    tag: &str,
) -> Result<bool> {
    Ok(other_copies(conn, account, key, folder, uid)?
        .iter()
        .any(|server_tags| parse_server_tags(server_tags.as_deref()).contains(tag)))
}

fn other_copy_lacks_tag(
    conn: &Connection,
    account: &str,
    key: &str,
    folder: &str,
    uid: u32,
    tag: &str,
) -> Result<bool> {
    Ok(other_copies(conn, account, key, folder, uid)?
        .iter()
        .any(|server_tags| !parse_server_tags(server_tags.as_deref()).contains(tag)))
}

/// What the message's other mailbox copies last showed.
fn other_copies(
    conn: &Connection,
    account: &str,
    key: &str,
    folder: &str,
    uid: u32,
) -> Result<Vec<Option<String>>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT server_tags FROM messages
         WHERE account = ?1 AND uid <> 0 AND {TAG_KEY_SQL} = ?2
           AND NOT (folder = ?3 AND uid = ?4)"
    ))?;
    let rows = stmt.query_map(params![account, key, folder, uid], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Whether a mailbox holds mail whose keywords were never read, as all of it
/// was when tags arrived, or were read before the forwarded mark was looked
/// for (`folder_state.reread_keywords`, set by migration 0045).
pub fn needs_tag_baseline(conn: &Connection, account: &str, folder: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages
                       WHERE account = ?1 AND folder = ?2 AND uid <> 0 AND server_tags IS NULL)
             OR EXISTS(SELECT 1 FROM folder_state
                       WHERE account = ?1 AND folder = ?2 AND reread_keywords <> 0)",
        params![account, folder],
        |row| row.get(0),
    )?)
}

/// A full read of the mailbox is done. Rows it did not cover are gone from the
/// server, and must not ask for another one on every sync.
pub fn mark_tag_baseline(conn: &Connection, account: &str, folder: &str) -> Result<()> {
    conn.execute(
        "UPDATE messages SET server_tags = ''
         WHERE account = ?1 AND folder = ?2 AND uid <> 0 AND server_tags IS NULL",
        params![account, folder],
    )?;
    conn.execute(
        "UPDATE folder_state SET reread_keywords = 0 WHERE account = ?1 AND folder = ?2",
        params![account, folder],
    )?;
    Ok(())
}

/// Forget tags keyed by location in a mailbox whose UIDs were reset: those UIDs
/// now name different messages.
pub fn clear_location_tags(conn: &Connection, account: &str, folder: &str) -> Result<()> {
    let prefix = format!("uid:{folder}:");
    conn.execute(
        "DELETE FROM message_tags
         WHERE account = ?1 AND substr(tag_key, 1, length(?2)) = ?2",
        params![account, prefix],
    )?;
    Ok(())
}

/// Whether the account has any tag at all, which most never will: the card
/// pages can then skip reading them. Marks don't count; every character of a
/// tag sorts after their `$`.
pub(super) fn has_tags(conn: &Connection, account: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM message_tags WHERE account = ?1 AND tag >= '%')",
        params![account],
        |row| row.get(0),
    )?)
}

/// Whether anything is waiting to reach the server.
pub fn has_pending_tags(conn: &Connection, account: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM message_tags WHERE account = ?1 AND state IN (1, 2))",
        params![account],
        |row| row.get(0),
    )?)
}

/// One keyword write the server still needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagPush {
    pub folder: String,
    pub tag: String,
    pub add: bool,
    pub uids: Vec<u32>,
}

/// A pending tag and the mailbox copies its message has.
struct PendingTag {
    key: String,
    tag: String,
    state: i64,
    copies: Vec<(String, u32, Option<String>)>,
}

fn pending_tags(conn: &Connection, account: &str) -> Result<Vec<PendingTag>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT t.tag_key, t.tag, t.state, m.folder, m.uid, m.server_tags
         FROM message_tags t
         LEFT JOIN messages m ON m.account = t.account AND m.uid <> 0
              AND {} = t.tag_key
         WHERE t.account = ?1 AND t.state IN ({PENDING_ADD}, {PENDING_REMOVE})
         ORDER BY t.tag_key, t.tag",
        qualified_tag_key("m"),
    ))?;
    let rows = stmt.query_map(params![account], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<u32>>(4)?,
            row.get::<_, Option<String>>(5)?,
        ))
    })?;
    let mut pending: Vec<PendingTag> = Vec::new();
    for row in rows {
        let (key, tag, state, folder, uid, server_tags) = row?;
        if pending
            .last()
            .is_none_or(|last| last.key != key || last.tag != tag)
        {
            pending.push(PendingTag {
                key,
                tag,
                state,
                copies: Vec::new(),
            });
        }
        if let (Some(folder), Some(uid), Some(entry)) = (folder, uid, pending.last_mut()) {
            entry.copies.push((folder, uid, server_tags));
        }
    }
    Ok(pending)
}

/// [`TAG_KEY_SQL`] with its columns qualified, for joins.
pub(super) fn qualified_tag_key(alias: &str) -> String {
    TAG_KEY_SQL
        .replace("json_extract(json", &format!("json_extract({alias}.json"))
        .replace("|| folder ||", &format!("|| {alias}.folder ||"))
        .replace("|| uid)", &format!("|| {alias}.uid)"))
}

/// Whether a copy still needs a write for this pending tag. A copy never looked
/// at might hold a keyword being removed, so it is written to rather than
/// assumed clean.
fn copy_needs_push(state: i64, tag: &str, server_tags: Option<&str>) -> bool {
    let has = parse_server_tags(server_tags).contains(tag);
    if state == PENDING_ADD {
        !has
    } else {
        has || server_tags.is_none()
    }
}

/// The keyword writes that would bring the server up to date, per mailbox.
pub fn pending_tag_pushes(conn: &Connection, account: &str) -> Result<Vec<TagPush>> {
    let mut grouped: BTreeMap<(String, String, bool), BTreeSet<u32>> = BTreeMap::new();
    for pending in pending_tags(conn, account)? {
        for (folder, uid, server_tags) in pending.copies {
            if copy_needs_push(pending.state, &pending.tag, server_tags.as_deref()) {
                grouped
                    .entry((folder, pending.tag.clone(), pending.state == PENDING_ADD))
                    .or_default()
                    .insert(uid);
            }
        }
    }
    Ok(grouped
        .into_iter()
        .map(|((folder, tag, add), uids)| TagPush {
            folder,
            tag,
            add,
            uids: uids.into_iter().collect(),
        })
        .collect())
}

/// Record a keyword write the server accepted on `push`'s copies.
pub fn record_tag_push(conn: &Connection, account: &str, push: &TagPush) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    for uid in &push.uids {
        let current: Option<Option<String>> = tx
            .prepare_cached(
                "SELECT server_tags FROM messages
                 WHERE account = ?1 AND folder = ?2 AND uid = ?3",
            )?
            .query_row(params![account, push.folder, uid], |row| row.get(0))
            .optional()?;
        let Some(current) = current else { continue };
        let mut tags = parse_server_tags(current.as_deref());
        if push.add {
            tags.insert(push.tag.clone());
        } else {
            tags.remove(&push.tag);
        }
        set_server_tags(&tx, account, &push.folder, *uid, &tags)?;
    }
    tx.commit()?;
    Ok(())
}

/// Close out pending tags whose every copy now agrees. `refused` lists the
/// (mailbox, tag) pairs that turned a keyword down: those copies have no say in
/// an add, which stays pending while they are all that is left of it, in case
/// the mailbox learns keywords.
pub fn settle_pending_tags(
    conn: &Connection,
    account: &str,
    refused: &HashSet<(String, String)>,
) -> Result<()> {
    for pending in pending_tags(conn, account)? {
        let adding = pending.state == PENDING_ADD;
        let copies: Vec<_> = pending
            .copies
            .iter()
            .filter(|(folder, _, _)| {
                !(adding && refused.contains(&(folder.clone(), pending.tag.clone())))
            })
            .collect();
        let outstanding = copies.iter().any(|(_, _, server_tags)| {
            copy_needs_push(pending.state, &pending.tag, server_tags.as_deref())
        });
        if outstanding || copies.is_empty() {
            continue;
        }
        let settled = if adding { SYNCED } else { REMOVED };
        set_tag_state(conn, account, &pending.key, &pending.tag, settled)?;
    }
    conn.execute(
        "DELETE FROM message_tags WHERE account = ?1 AND state = ?2 AND updated_at < ?3",
        params![account, REMOVED, now_unix() - STALE_ECHO_SECS],
    )?;
    Ok(())
}

/// How many messages carry each tag on this account, by tag.
pub fn tag_counts(conn: &Connection, account: Option<&str>) -> Result<BTreeMap<String, u32>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT tag, COUNT(*) FROM message_tags
         WHERE state IN {LIVE_STATES} AND (?1 IS NULL OR account = ?1) AND tag NOT LIKE '$%'
         GROUP BY tag"
    ))?;
    let rows = stmt.query_map(params![account], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// A tag in use, and on how many messages.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TagCount {
    pub tag: String,
    pub count: u32,
}

/// Every tag in use, by tag: the `mail.tagList` answer.
#[derive(Debug, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TagCounts {
    pub tags: Vec<TagCount>,
}

impl From<BTreeMap<String, u32>> for TagCounts {
    fn from(counts: BTreeMap<String, u32>) -> Self {
        let tags = counts
            .into_iter()
            .map(|(tag, count)| TagCount { tag, count })
            .collect();
        Self { tags }
    }
}

/// [`tag_counts`] as the `mail.tagList` answer.
pub fn tag_counts_json(counts: BTreeMap<String, u32>) -> serde_json::Value {
    serde_json::json!(TagCounts::from(counts))
}

/// The tags a thread's messages carry after a tag change: the `mail.setTags`
/// answer.
#[derive(Debug, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TagsSet {
    pub ok: bool,
    pub tags: Vec<String>,
}

impl TagsSet {
    pub fn new(tags: Vec<String>) -> Self {
        Self { ok: true, tags }
    }
}

/// A tag renamed or deleted everywhere: the `mail.replaceTag` answer.
#[derive(Debug, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TagReplacement {
    pub ok: bool,
    /// The tag's new name, or null when it was deleted.
    pub tag: Option<String>,
    /// Every rule as it reads now, the tag replaced in each.
    pub rules: Vec<super::Rule>,
    /// Each saved search the request named, as it reads now, in its order.
    pub queries: Vec<String>,
}

/// Rename `tag` on every message of this store, or take it off with no `to`, and
/// answer with the accounts that changed. A message already carrying `to` just
/// loses `tag`. Only mail cached here can change: a keyword on mail not yet
/// downloaded reads as the old tag when it arrives.
pub fn replace_tag(
    conn: &Connection,
    tag: &str,
    to: Option<&str>,
    mirrored: bool,
) -> Result<Vec<String>> {
    let tx = conn.unchecked_transaction()?;
    let accounts = replace_message_tag(&tx, tag, to, mirrored)?;
    tx.commit()?;
    Ok(accounts)
}

/// [`replace_tag`] and [`super::replace_rule_tag`] as one step, for a store whose
/// rules sync applies. A write transaction from the start, as
/// [`super::apply_rules`] holds one: rules it read can't then land after this sweep and bring the tag back.
pub fn replace_tag_and_rules(
    conn: &Connection,
    tag: &str,
    to: Option<&str>,
) -> Result<(Vec<String>, Vec<super::Rule>)> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let rules = super::replace_rule_tag(&tx, tag, to)?;
    let accounts = replace_message_tag(&tx, tag, to, true)?;
    tx.commit()?;
    Ok((accounts, rules))
}

fn replace_message_tag(
    conn: &Connection,
    tag: &str,
    to: Option<&str>,
    mirrored: bool,
) -> Result<Vec<String>> {
    if to == Some(tag) {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(&format!(
        "SELECT account, tag_key FROM message_tags
         WHERE tag = ?1 AND state IN {LIVE_STATES}"
    ))?;
    let mut keys: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in stmt.query_map(params![tag], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })? {
        let (account, key) = row?;
        keys.entry(account).or_default().push(key);
    }
    let add: Vec<String> = to.iter().map(|to| to.to_string()).collect();
    let remove = [tag.to_string()];
    for (account, keys) in &keys {
        write_tag_changes(conn, account, keys, &add, &remove, mirrored)?;
    }
    Ok(keys.into_keys().collect())
}

/// Mark the message `message_id` as forwarded in `account`, or, when this
/// store has no such account, in the one it was forwarded from if that holds
/// it, else in every one that does. Answers with the accounts marked; none
/// when the message isn't there.
pub fn mark_forwarded(
    conn: &Connection,
    message_id: &str,
    account: &str,
    sent_from: &str,
    mirrored: bool,
) -> Result<Vec<String>> {
    // As TAG_KEY_SQL spells it.
    let key = message_id
        .trim_matches([' ', '<', '>'])
        .to_ascii_lowercase();
    if key.is_empty() {
        return Ok(Vec::new());
    }
    // The local folders' own store lists no accounts.
    let mut stmt = conn.prepare(&format!(
        "SELECT owner.id FROM (SELECT id FROM accounts UNION SELECT ?2) owner
         WHERE EXISTS(SELECT 1 FROM messages
                       WHERE account = owner.id AND uid <> 0
                         AND {TAG_KEY_SQL} = ?1)"
    ))?;
    let mut holders = stmt
        .query_map(params![key, super::LOCAL_ACCOUNT_ID], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // An account this store doesn't know (a draft from another device may name
    // one) says nothing; one it knows, but which no longer has the message,
    // must not leave the mark on someone else's copy.
    let named: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM accounts WHERE id = ?1)",
        params![account],
        |row| row.get(0),
    )?;
    if named {
        holders.retain(|holder| holder == account);
    } else if holders.iter().any(|holder| holder == sent_from) {
        holders.retain(|holder| holder == sent_from);
    }
    for holder in &holders {
        change_tags(
            conn,
            holder,
            std::slice::from_ref(&key),
            &[FORWARDED.to_string()],
            &[],
            mirrored,
        )?;
    }
    Ok(holders)
}

/// The user's tags on one mailbox copy's message, and whether it is marked as
/// forwarded.
pub fn message_tags(
    conn: &Connection,
    account: &str,
    folder: &str,
    uid: u32,
) -> Result<(Vec<String>, bool)> {
    let targets = BTreeMap::from([(folder.to_string(), vec![uid])]);
    let keys = message_tag_keys(conn, account, &targets)?;
    let mut tags = tags_by_key(conn, account, &keys)?
        .into_values()
        .next()
        .unwrap_or_default();
    let forwarded = tags.iter().any(|tag| tag == FORWARDED);
    tags.retain(|tag| is_user_tag(tag));
    Ok((tags, forwarded))
}

/// The tags of each tag key among `keys`, marks included.
pub fn tags_by_key(
    conn: &Connection,
    account: &str,
    keys: &[String],
) -> Result<HashMap<String, Vec<String>>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT tag FROM message_tags
         WHERE account = ?1 AND tag_key = ?2 AND state IN {LIVE_STATES}
         ORDER BY tag"
    ))?;
    let mut out = HashMap::new();
    for key in keys {
        let tags = stmt
            .query_map(params![account, key], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if !tags.is_empty() {
            out.insert(key.clone(), tags);
        }
    }
    Ok(out)
}

/// The tags on a thread card's messages, keyed by card key, scoped and folded
/// like [`card_message_counts`](super::card_message_counts).
pub(super) fn tags_of_cards(
    conn: &Connection,
    account: &str,
    keys_by_card: HashMap<String, Vec<String>>,
) -> Result<HashMap<String, Vec<String>>> {
    let all: Vec<String> = keys_by_card.values().flatten().cloned().collect();
    let tags = tags_by_key(conn, account, &all)?;
    Ok(keys_by_card
        .into_iter()
        .filter_map(|(card, keys)| {
            let merged: BTreeSet<&String> = keys
                .iter()
                .filter_map(|key| tags.get(key))
                .flatten()
                .filter(|tag| is_user_tag(tag))
                .collect();
            (!merged.is_empty()).then(|| (card, merged.into_iter().cloned().collect()))
        })
        .collect())
}

/// Every live tag of an account as `(tag_key, tag)`, for backup. Not the ones
/// keyed by location: a UID proves nothing once the mailbox may have been reset.
pub fn account_tags(conn: &Connection, account: &str) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT tag_key, tag FROM message_tags
         WHERE account = ?1 AND state IN {LIVE_STATES} AND tag_key NOT LIKE 'uid:%'
         ORDER BY tag_key, tag"
    ))?;
    let rows = stmt.query_map(params![account], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests;
