//! Storing what adapters report.

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::borrow::Cow;
use std::collections::BTreeSet;

use super::files::{left_over, renamed};
use super::{ChatEvent, ChatStore, PrivateWrite};
use crate::chat::adapter::{ChangeBatch, Receipt};
use crate::chat::model::*;
use crate::chat::runtime::now_ms;
use crate::chat::text::{drop_invalid_entities, link_to_look_up};

/// Edits and reactions kept for messages that haven't arrived. Most never
/// will: they are about history nobody has scrolled to.
const EARLY_CHANGES_KEPT: i64 = 10_000;

/// How old a message may be to still be announced: a first sync, or one after
/// a night offline, brings many that aren't news.
const NEWS_FOR: i64 = 10 * 60 * 1000;
/// The same where it only looks for messages now and then, see
/// [`ChatStore::announce_late`].
const LATE_NEWS_FOR: i64 = 24 * 60 * 60 * 1000;

/// What a transaction did, by the conversations it did it in.
#[derive(Default)]
pub(super) struct Touched {
    pub conversations: BTreeSet<i64>,
    /// Messages that came in unread.
    arrived: Vec<i64>,
    /// Messages from after this are news even when they come late.
    late_since: Option<i64>,
    /// Messages that are gone, and with them their files.
    gone: Vec<i64>,
    /// Files that go by another name now.
    renamed: Vec<(String, String)>,
    /// Files that a message no longer has.
    left_over: Vec<String>,
    /// Whether this account's own picture may be another one now.
    own_picture: bool,
    /// Whether the user is called something else now.
    own_name: bool,
}

impl Touched {
    pub fn insert(&mut self, conversation: i64) {
        self.conversations.insert(conversation);
    }
}

impl ChatStore {
    /// Store a batch from run `generation`, all of it or, on an error, nothing.
    pub(crate) fn commit(&self, generation: i64, batch: ChangeBatch) -> Result<()> {
        let mut touched = Touched {
            late_since: self.late_since.get().copied(),
            ..Touched::default()
        };
        {
            let mut conn = self.conn();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let current: i64 =
                tx.query_row("SELECT generation FROM sync_state", [], |row| row.get(0))?;
            if current != generation {
                bail!("the account was restarted: run {generation} is over, {current} is current");
            }
            for change in &batch.changes {
                self.step()?;
                apply(&tx, change, &mut touched)?;
            }
            self.step()?;
            private(&tx, &batch.private)?;
            for job in &batch.jobs {
                self.step()?;
                tx.execute(
                    "INSERT INTO recovery_jobs (key, payload) VALUES (?1, ?2)
                     ON CONFLICT (key) DO UPDATE SET
                       payload = excluded.payload, attempts = 0, not_before = 0",
                    params![job.key, job.payload],
                )?;
            }
            for key in &batch.finished_jobs {
                tx.execute("DELETE FROM recovery_jobs WHERE key = ?1", [key])?;
            }
            self.step()?;
            if let Some(checkpoint) = &batch.checkpoint {
                tx.execute("UPDATE sync_state SET checkpoint = ?1", [checkpoint])?;
            }
            self.step()?;
            tx.commit()?;
        }
        if !batch.jobs.is_empty() {
            self.jobs_changed.notify_one();
        }
        self.tell(touched);
        Ok(())
    }

    #[cfg(not(test))]
    pub(super) fn step(&self) -> Result<()> {
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn step(&self) -> Result<()> {
        use std::sync::atomic::Ordering;
        if self.fail_after.fetch_sub(1, Ordering::SeqCst) <= 0 {
            bail!("injected failure");
        }
        Ok(())
    }

    /// Remove messages whose time is up.
    pub fn remove_expired(&self, now: i64) -> Result<usize> {
        let mut touched = Touched::default();
        let expired = {
            let mut conn = self.conn();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let ids: Vec<i64> = tx
                .prepare("SELECT id FROM messages WHERE expires_at <= ?1")?
                .query_map([now], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for id in &ids {
                // History fetched later must not bring it back.
                tx.execute(
                    "INSERT OR IGNORE INTO tombstones (scope, ref)
                     SELECT scope, ref FROM message_refs WHERE message_id = ?1",
                    [id],
                )?;
                delete_message(&tx, *id, &mut touched)?;
            }
            tx.commit()?;
            ids.len()
        };
        self.tell(touched);
        Ok(expired)
    }

    /// Keep what `url` in a message leads to, unless the message has another
    /// link by now.
    pub fn keep_preview(&self, message: i64, url: &str, preview: LinkPreview) -> Result<()> {
        let mut touched = Touched::default();
        {
            let mut conn = self.conn();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let text: Option<String> = tx
                .query_row(
                    "SELECT text FROM messages WHERE id = ?1",
                    [message],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(text) = text {
                let content = Content {
                    text,
                    ..content_of(&tx, message)?
                };
                if link_to_look_up(&content).as_deref() == Some(url) {
                    set_preview(&tx, message, preview, &mut touched)?;
                }
            }
            tx.commit()?;
        }
        self.tell(touched);
        Ok(())
    }

    /// Say what a transaction did, once it is committed.
    pub(super) fn tell(&self, touched: Touched) {
        // First, for whoever looks once told.
        self.rename_files(&touched.renamed);
        self.remove_named(&touched.left_over);
        if !touched.gone.is_empty() {
            self.remove_files(&touched.gone);
        }
        if touched.own_picture {
            self.own_picture.notify_one();
        }
        if touched.own_name {
            self.notify(ChatEvent::Status);
        }
        if !touched.conversations.is_empty() {
            self.notify(ChatEvent::Changed(
                touched.conversations.into_iter().collect(),
            ));
        }
        if !touched.arrived.is_empty() {
            self.notify(ChatEvent::Arrived(touched.arrived));
        }
    }
}

pub(super) fn private(tx: &Connection, writes: &[PrivateWrite]) -> Result<()> {
    for PrivateWrite { space, key, value } in writes {
        match value {
            Some(value) => tx
                .prepare_cached(
                    "INSERT INTO adapter_state (space, key, value) VALUES (?1, ?2, ?3)
                     ON CONFLICT (space, key) DO UPDATE SET value = excluded.value",
                )?
                .execute(params![space, key, value])?,
            None => tx.execute(
                "DELETE FROM adapter_state WHERE space = ?1 AND key = ?2",
                [space, key],
            )?,
        };
    }
    Ok(())
}

pub(super) fn apply(tx: &Connection, change: &Change, touched: &mut Touched) -> Result<()> {
    match change {
        Change::Conversation(patch) => {
            touched.conversations.extend(conversation(tx, patch)?);
        }
        Change::ConversationUpdated(patch) => {
            let known: bool = tx
                .prepare_cached("SELECT EXISTS (SELECT 1 FROM conversations WHERE remote_id = ?1)")?
                .query_row([&patch.remote_id], |row| row.get(0))?;
            if known {
                touched.conversations.extend(conversation(tx, patch)?);
            } else if let Some(capabilities) = &patch.capabilities {
                tx.prepare_cached("UPDATE actors SET capabilities = ?2 WHERE remote_id = ?1")?
                    .execute([&patch.remote_id, &serde_json::to_string(capabilities)?])?;
            }
        }
        Change::InvitationEnded(remote_id) => {
            let id: Option<i64> = tx
                .query_row(
                    "UPDATE conversations SET invited_by = '', joined = 0 WHERE remote_id = ?1 RETURNING id",
                    [remote_id],
                    |row| row.get(0),
                )
                .optional()?;
            // Without messages it isn't shown any more.
            if let Some(id) = id {
                touched.insert(id);
            }
        }
        Change::ConversationLeft(remote_id) => {
            let id: Option<i64> = tx
                .query_row(
                    "UPDATE conversations SET invited_by = '', joined = 0, unread = 0, pinned = 0,
                            requested = 0, hidden = 1
                     WHERE remote_id = ?1 RETURNING id",
                    [remote_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(id) = id {
                touched.insert(id);
            }
        }
        Change::Actor(patch) => {
            let id = actor_id(tx, &patch.remote_id)?;
            touched.own_name |= tx
                .prepare_cached(
                    "SELECT 1 FROM actors
                     WHERE id = ?1 AND COALESCE(?2, is_self) = 1 AND name <> COALESCE(?3, name)",
                )?
                .exists(params![id, patch.is_self, patch.name])?;
            tx.prepare_cached(
                "UPDATE actors SET name = COALESCE(?2, name), username = COALESCE(?3, username),
                        is_self = COALESCE(?4, is_self), is_bot = COALESCE(?5, is_bot)
                 WHERE id = ?1",
            )?
            .execute(params![
                id,
                patch.name,
                patch.username,
                patch.is_self,
                patch.is_bot
            ])?;
        }
        Change::Picture { of, source } => {
            let (changed, shown) = super::pictures::told(tx, of, source.as_deref())?;
            touched.conversations.extend(shown);
            touched.own_picture |= changed
                && tx
                    .prepare_cached("SELECT 1 FROM actors WHERE remote_id = ?1 AND is_self = 1")?
                    .exists([of])?;
        }
        Change::Container(container) => {
            let id: i64 = tx.query_row(
                "INSERT INTO containers (remote_id, kind, title) VALUES (?1, ?2, ?3)
                 ON CONFLICT (remote_id) DO UPDATE SET kind = excluded.kind, title = excluded.title
                 RETURNING id",
                params![container.remote_id, container.kind, container.title],
                |row| row.get(0),
            )?;
            empty_container(tx, id, touched)?;
            for (sort, remote_id) in container.conversations.iter().enumerate() {
                let conversation = conversation_id(tx, remote_id)?;
                tx.execute(
                    "INSERT OR IGNORE INTO container_members (container_id, conversation_id, sort)
                     VALUES (?1, ?2, ?3)",
                    params![id, conversation, sort as i64],
                )?;
                touched.insert(conversation);
            }
        }
        Change::ContainerRemoved(remote_id) => {
            let id = tx
                .query_row(
                    "SELECT id FROM containers WHERE remote_id = ?1",
                    [remote_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(id) = id {
                empty_container(tx, id, touched)?;
            }
            tx.execute("DELETE FROM containers WHERE remote_id = ?1", [remote_id])?;
        }
        Change::Message(message) => store_message(tx, message, true, touched)?,
        Change::MessageUpdated(message) => store_message(tx, message, false, touched)?,
        Change::Edited {
            target,
            revision,
            content,
        } => match find(tx, target)? {
            Some(id) => {
                let mut content = content.clone();
                drop_invalid_entities(&mut content);
                let old = content_of(tx, id)?;
                if content.media.is_empty() {
                    // Only the words change.
                    content.media.clone_from(&old.media);
                }
                let changed = tx.execute(
                    "UPDATE messages SET text = ?2, content = ?3, revision = ?4, edited = 1,
                            state = 'ok'
                     WHERE id = ?1 AND revision <= ?4",
                    params![id, content.text, content_json(&content)?, revision],
                )?;
                if changed > 0 {
                    touched.left_over.extend(left_over(id, &old, &content));
                    touch(tx, id, touched)?;
                }
            }
            None => keep_early(tx, target, change)?,
        },
        Change::Deleted(refs) => {
            for target in refs {
                tx.prepare_cached("INSERT OR IGNORE INTO tombstones (scope, ref) VALUES (?1, ?2)")?
                    .execute([&target.scope, &target.id])?;
                tx.prepare_cached("DELETE FROM early_changes WHERE scope = ?1 AND ref = ?2")?
                    .execute([&target.scope, &target.id])?;
                if let Some(id) = find(tx, target)? {
                    delete_message(tx, id, touched)?;
                }
            }
        }
        Change::AlsoNamed { target, name } => match find(tx, target)? {
            Some(id) => {
                add_refs(tx, id, std::slice::from_ref(name))?;
                apply_early(tx, std::slice::from_ref(name), touched)?;
            }
            None => keep_early(tx, target, change)?,
        },
        Change::ReactionSet { target, actor, key } => match find(tx, target)? {
            Some(id) => {
                let actor = actor_id(tx, actor)?;
                tx.execute(
                    "DELETE FROM reactions WHERE message_id = ?1 AND actor_id = ?2",
                    [id, actor],
                )?;
                if let Some(key) = key {
                    tx.execute(
                        "INSERT INTO reactions (message_id, actor_id, key) VALUES (?1, ?2, ?3)",
                        params![id, actor, key],
                    )?;
                }
                touch(tx, id, touched)?;
            }
            None => keep_early(tx, target, change)?,
        },
        Change::Reacted {
            target,
            actor,
            key,
            added,
        } => match find(tx, target)? {
            Some(id) => {
                let actor = actor_id(tx, actor)?;
                let sql = if *added {
                    "INSERT OR IGNORE INTO reactions (message_id, actor_id, key) VALUES (?1, ?2, ?3)"
                } else {
                    "DELETE FROM reactions WHERE message_id = ?1 AND actor_id = ?2 AND key = ?3"
                };
                tx.execute(sql, params![id, actor, key])?;
                touch(tx, id, touched)?;
            }
            None => keep_early(tx, target, change)?,
        },
        Change::ReactionTotals {
            target,
            totals,
            mine_known,
        } => match find(tx, target)? {
            Some(id) => {
                let mine: Vec<String> = if *mine_known {
                    Vec::new()
                } else {
                    tx.prepare_cached(
                        "SELECT key FROM reaction_totals WHERE message_id = ?1 AND mine = 1",
                    )?
                    .query_map([id], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?
                };
                tx.execute("DELETE FROM reaction_totals WHERE message_id = ?1", [id])?;
                for total in totals.iter().filter(|total| total.count > 0) {
                    tx.execute(
                        "INSERT OR REPLACE INTO reaction_totals (message_id, key, count, mine)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![
                            id,
                            total.key,
                            total.count,
                            total.mine || mine.contains(&total.key)
                        ],
                    )?;
                }
                touch(tx, id, touched)?;
            }
            None => keep_early(tx, target, change)?,
        },
        Change::Read {
            conversation,
            reader,
            position,
        } => {
            let id = conversation_id(tx, conversation)?;
            let before = read_marker(tx, id, reader.as_deref().unwrap_or(""))?;
            tx.execute(
                "INSERT INTO read_markers (conversation_id, reader, position) VALUES (?1, ?2, ?3)
                 ON CONFLICT (conversation_id, reader)
                 DO UPDATE SET position = max(position, excluded.position)",
                params![id, reader.as_deref().unwrap_or(""), position],
            )?;
            if reader.is_none() {
                tx.execute(
                    "UPDATE messages SET expires_at = ?3 + expires_after, expires_after = NULL
                     WHERE conversation_id = ?1 AND outgoing = 0 AND position <= ?2
                       AND expires_after IS NOT NULL",
                    params![id, position, now_ms()],
                )?;
            }
            // Nothing new otherwise, and what the service counted may include
            // messages that aren't stored.
            if reader.is_none() && before.is_none_or(|before| before < *position) {
                tx.execute(
                    "UPDATE conversations SET unread = (
                       SELECT count(*) FROM messages
                       WHERE conversation_id = ?1 AND outgoing = 0 AND position > (
                         SELECT position FROM read_markers
                         WHERE conversation_id = ?1 AND reader = ''))
                     WHERE id = ?1",
                    [id],
                )?;
            }
            touched.insert(id);
        }
        Change::Unread {
            conversation,
            count,
            read,
            until,
        } => {
            let id = conversation_id(tx, conversation)?;
            // Read further since, and counted anew then.
            // The same position again brings nothing, and may be from before
            // messages already counted.
            let marker = read_marker(tx, id, "")?;
            if marker > Some(*read) || until.is_none() && marker == Some(*read) {
                return Ok(());
            }
            let change = Change::Read {
                conversation: conversation.clone(),
                reader: None,
                position: *read,
            };
            apply(tx, &change, touched)?;
            tx.execute(
                "UPDATE conversations SET unread = (
                   SELECT CASE WHEN ?3 IS NULL THEN max(?2, count(*)) ELSE ?2 + count(*) END
                   FROM messages
                   WHERE conversation_id = ?1 AND outgoing = 0 AND position > COALESCE(?3, ?4))
                 WHERE id = ?1",
                params![id, count, until, read],
            )?;
        }
        Change::Gap {
            conversation,
            after,
            before,
        } => {
            let id = conversation_id(tx, conversation)?;
            let mut gaps = gaps(tx, id)?;
            gaps.push((after.unwrap_or(i64::MIN), before.unwrap_or(i64::MAX)));
            set_gaps(tx, id, merge_gaps(gaps))?;
            touched.insert(id);
        }
        Change::GapFilled {
            conversation,
            from,
            to,
        } => {
            let id = conversation_id(tx, conversation)?;
            let gaps = gaps(tx, id)?;
            let filled = (from.unwrap_or(i64::MIN), to.unwrap_or(i64::MAX));
            set_gaps(tx, id, fill_gaps(gaps, filled))?;
            touched.insert(id);
        }
    }
    Ok(())
}

/// Returns the conversation if that changed anything.
fn conversation(tx: &Connection, patch: &ConversationPatch) -> Result<Option<i64>> {
    let (id, new) = conversation_row(tx, &patch.remote_id)?;
    let capabilities = patch
        .capabilities
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let columns = "(kind, title, unread, muted_until, pinned, archived, joined, capabilities,
        mentions_only, invited_by, requested, hidden)";
    let values = "(COALESCE(?2, kind), COALESCE(?3, title), COALESCE(?4, unread),
        COALESCE(?5, muted_until), COALESCE(?6, pinned), COALESCE(?7, archived),
        COALESCE(?8, joined), COALESCE(?9, capabilities), COALESCE(?10, mentions_only),
        COALESCE(?11, invited_by), COALESCE(?12, requested),
        CASE WHEN ?8 = 1 OR ?11 <> '' THEN 0 ELSE hidden END)";
    let changed = tx
        .prepare_cached(&format!(
            "UPDATE conversations SET {columns} = {values}
             WHERE id = ?1 AND {columns} IS NOT {values}"
        ))?
        .execute(params![
            id,
            patch.kind.map(ConversationKind::as_str),
            patch.title,
            patch.unread,
            patch.muted_until,
            patch.pinned,
            patch.archived,
            patch.joined,
            capabilities,
            patch.mentions_only,
            patch.invited_by,
            patch.requested,
        ])?;
    Ok((new || changed > 0).then_some(id))
}

/// The conversation's row, created empty when a message gets here before it.
fn conversation_id(tx: &Connection, remote_id: &str) -> Result<i64> {
    Ok(conversation_row(tx, remote_id)?.0)
}

/// The same, and whether it is a new one.
fn conversation_row(tx: &Connection, remote_id: &str) -> Result<(i64, bool)> {
    let (id, new) = get_or_insert(tx, "conversations", remote_id)?;
    if new {
        // One with a person: what is known about writing to them.
        tx.prepare_cached(
            "UPDATE conversations SET capabilities = COALESCE(
               (SELECT capabilities FROM actors WHERE remote_id = ?2), capabilities)
             WHERE id = ?1",
        )?
        .execute(params![id, remote_id])?;
    }
    Ok((id, new))
}

fn actor_id(tx: &Connection, remote_id: &str) -> Result<i64> {
    Ok(get_or_insert(tx, "actors", remote_id)?.0)
}

/// The id for a message or outbox entry, which no other ever had.
pub(super) fn next_id(tx: &Connection) -> Result<i64> {
    Ok(tx
        .prepare_cached("UPDATE sync_state SET last_id = last_id + 1 RETURNING last_id")?
        .query_row([], |row| row.get(0))?)
}

/// The row's id, and whether it is a new one.
fn get_or_insert(tx: &Connection, table: &str, remote_id: &str) -> Result<(i64, bool)> {
    if remote_id.is_empty() {
        bail!("a row in {table} needs a remote id");
    }
    let found = tx
        .prepare_cached(&format!("SELECT id FROM {table} WHERE remote_id = ?1"))?
        .query_row([remote_id], |row| row.get(0))
        .optional()?;
    if let Some(id) = found {
        return Ok((id, false));
    }
    tx.prepare_cached(&format!("INSERT INTO {table} (remote_id) VALUES (?1)"))?
        .execute([remote_id])?;
    Ok((tx.last_insert_rowid(), true))
}

fn find(tx: &Connection, target: &RemoteRef) -> Result<Option<i64>> {
    Ok(tx
        .prepare_cached("SELECT message_id FROM message_refs WHERE scope = ?1 AND ref = ?2")?
        .query_row([&target.scope, &target.id], |row| row.get(0))
        .optional()?)
}

pub(super) fn is_known(tx: &Connection, target: &RemoteRef) -> Result<bool> {
    Ok(find(tx, target)?.is_some())
}

pub(super) fn is_deleted(tx: &Connection, refs: &[RemoteRef]) -> Result<bool> {
    let mut stmt = tx
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM tombstones WHERE scope = ?1 AND ref = ?2)")?;
    for target in refs {
        if stmt.query_row([&target.scope, &target.id], |row| row.get(0))? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn touch(tx: &Connection, message: i64, touched: &mut Touched) -> Result<()> {
    touched.insert(tx.query_row(
        "SELECT conversation_id FROM messages WHERE id = ?1",
        [message],
        |row| row.get(0),
    )?);
    Ok(())
}

pub(super) fn content_json(content: &Content) -> Result<String> {
    // The text has its own column, which search indexes.
    Ok(serde_json::to_string(&Content {
        text: String::new(),
        ..content.clone()
    })?)
}

fn keep_early(tx: &Connection, target: &RemoteRef, change: &Change) -> Result<()> {
    if is_deleted(tx, std::slice::from_ref(target))? {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO early_changes (scope, ref, change) VALUES (?1, ?2, ?3)",
        params![target.scope, target.id, serde_json::to_string(change)?],
    )?;
    tx.execute(
        "DELETE FROM early_changes WHERE id <= ?1",
        [tx.last_insert_rowid() - EARLY_CHANGES_KEPT],
    )?;
    Ok(())
}

fn store_message(
    tx: &Connection,
    message: &RemoteMessage,
    insert: bool,
    touched: &mut Touched,
) -> Result<()> {
    // The copy made when the user sent it, still waiting for its confirmation.
    let sent = match &message.txn {
        Some(txn) => tx
            .query_row(
                "SELECT id, message_id FROM outbox WHERE txn = ?1",
                [txn],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?)),
            )
            .optional()?,
        None => None,
    };
    let local = sent.and_then(|(_, message)| message);
    if let Some((outbox, _)) = sent {
        tx.execute("DELETE FROM outbox WHERE id = ?1", [outbox])?;
    }
    if is_deleted(tx, &message.refs)? {
        if let Some(local) = local {
            delete_message(tx, local, touched)?;
        }
        return Ok(());
    }
    let Some(id) = merge_known(tx, local, &message.refs, touched)? else {
        if insert {
            insert_message(tx, message, touched)?;
        } else if let Some(target) = message.refs.first() {
            // Only its latest version is worth keeping.
            tx.execute(
                "DELETE FROM early_changes WHERE scope = ?1 AND ref = ?2
                   AND json_extract(change, '$.message_updated.revision') <= ?3",
                params![target.scope, target.id, message.revision],
            )?;
            keep_early(tx, target, &Change::MessageUpdated(message.clone()))?;
        }
        return Ok(());
    };
    add_refs(tx, id, &message.refs)?;
    tx.prepare_cached("UPDATE messages SET synced = 1 WHERE id = ?1")?
        .execute([id])?;
    touch(tx, id, touched)?;

    let (revision, state, text): (i64, String, String) = tx.query_row(
        "SELECT revision, state, text FROM messages WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let have_better = message.revision < revision
        || message.undecryptable && MessageState::parse(&state) == MessageState::Ok;
    if have_better {
        return Ok(());
    }
    let old = content_of(tx, id)?;
    // The same message again doesn't say what was found out about its link.
    let mut message = Cow::Borrowed(message);
    let says = |preview: &Option<LinkPreview>| preview.as_ref().is_some_and(|p| !p.pending);
    if says(&old.preview)
        && !says(&message.content.preview)
        && (message.revision, &message.content.text) == (revision, &text)
        // Two edits can be of the same second, and a link be covered or lead
        // elsewhere without its words changing.
        && message.content.entities == old.entities
    {
        message.to_mut().content.preview.clone_from(&old.preview);
    }
    let message = &*message;
    let row = MessageColumns::new(tx, message)?;
    touched.renamed.extend(renamed(id, &old, &message.content));
    touched
        .left_over
        .extend(left_over(id, &old, &message.content));
    tx.prepare_cached(
        "UPDATE messages SET conversation_id = ?2, sender_id = ?3, outgoing = ?4, position = ?5,
                date = ?6, thread = ?7, reply_scope = ?8, reply_ref = ?9, revision = ?10,
                edited = max(edited, ?11), state = ?12, text = ?13, content = ?14,
                expires_at = COALESCE(?15, expires_at),
                expires_after = CASE WHEN ?15 IS NULL AND expires_at IS NULL THEN ?16 END,
                mentions_me = ?17
         WHERE id = ?1",
    )?
    .execute(row.params(id))?;
    raise_last_date(tx, row.conversation, message.date)?;
    Ok(())
}

fn insert_message(tx: &Connection, message: &RemoteMessage, touched: &mut Touched) -> Result<()> {
    let row = MessageColumns::new(tx, message)?;
    // Unless it was just delivered, only a message newer than everything
    // received adds to the unread count. Older ones are history, whose count
    // the service has already given.
    let counts = !message.outgoing
        && tx
            .prepare_cached(
                "SELECT ?2 > max(
                   COALESCE((SELECT max(position) FROM messages
                             WHERE conversation_id = ?1 AND synced AND NOT ?3),
                            -9223372036854775808),
                   COALESCE((SELECT position FROM read_markers
                             WHERE conversation_id = ?1 AND reader = ''), -9223372036854775808))",
            )?
            .query_row(
                params![row.conversation, message.position, message.live],
                |row| row.get(0),
            )?;
    let id = next_id(tx)?;
    tx.prepare_cached(
        "INSERT INTO messages (id, conversation_id, sender_id, outgoing, position, date, thread,
                               reply_scope, reply_ref, revision, edited, state, text, content,
                               expires_at, expires_after, mentions_me)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
    )?
    .execute(row.params(id))?;
    add_refs(tx, id, &message.refs)?;
    raise_last_date(tx, row.conversation, message.date)?;
    if counts {
        tx.execute(
            "UPDATE conversations SET unread = unread + 1 WHERE id = ?1",
            [row.conversation],
        )?;
        let now = now_ms();
        let late = touched.late_since;
        let late = late.is_some_and(|since| message.date > since.max(now - LATE_NEWS_FOR));
        if late || message.date > now - NEWS_FOR {
            touched.arrived.push(id);
        }
    }
    touched.insert(row.conversation);
    apply_early(tx, &message.refs, touched)
}

/// Catch a new message up on what arrived before it.
fn apply_early(tx: &Connection, refs: &[RemoteRef], touched: &mut Touched) -> Result<()> {
    for target in refs {
        let mut early: Vec<(i64, String)> = tx
            .prepare_cached(
                "DELETE FROM early_changes WHERE scope = ?1 AND ref = ?2 RETURNING id, change",
            )?
            .query_map([&target.scope, &target.id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        early.sort_unstable();
        for (_, change) in early {
            apply(tx, &serde_json::from_str(&change)?, touched)?;
        }
    }
    Ok(())
}

struct MessageColumns<'a> {
    conversation: i64,
    sender: Option<i64>,
    message: &'a RemoteMessage,
    state: MessageState,
    text: String,
    content: String,
}

impl<'a> MessageColumns<'a> {
    fn new(tx: &Connection, message: &'a RemoteMessage) -> Result<Self> {
        let mut content = message.content.clone();
        drop_invalid_entities(&mut content);
        Ok(Self {
            conversation: conversation_id(tx, &message.conversation)?,
            sender: message
                .sender
                .as_deref()
                .map(|sender| actor_id(tx, sender))
                .transpose()?,
            message,
            state: if message.undecryptable {
                MessageState::Undecryptable
            } else {
                MessageState::Ok
            },
            content: content_json(&content)?,
            text: content.text,
        })
    }

    fn params(&self, id: i64) -> [Box<dyn rusqlite::ToSql + '_>; 17] {
        let message = self.message;
        let reply = message.reply_to.as_ref();
        [
            Box::new(id),
            Box::new(self.conversation),
            Box::new(self.sender),
            Box::new(message.outgoing),
            Box::new(message.position),
            Box::new(message.date),
            Box::new(message.thread.as_deref().unwrap_or("")),
            Box::new(reply.map(|reply| reply.scope.as_str())),
            Box::new(reply.map(|reply| reply.id.as_str())),
            Box::new(message.revision),
            Box::new(message.edited),
            Box::new(self.state.as_str()),
            Box::new(self.text.as_str()),
            Box::new(self.content.as_str()),
            Box::new(message.expires_at),
            Box::new(message.expires_after),
            Box::new(message.mentions_me),
        ]
    }
}

fn add_refs(tx: &Connection, id: i64, refs: &[RemoteRef]) -> Result<()> {
    let mut stmt = tx.prepare_cached(
        "INSERT OR IGNORE INTO message_refs (scope, ref, message_id) VALUES (?1, ?2, ?3)",
    )?;
    for target in refs {
        stmt.execute(params![target.scope, target.id, id])?;
    }
    Ok(())
}

fn content_of(tx: &Connection, id: i64) -> Result<Content> {
    let content: String = tx
        .prepare_cached("SELECT content FROM messages WHERE id = ?1")?
        .query_row([id], |row| row.get(0))?;
    Ok(serde_json::from_str(&content)?)
}

fn set_preview(
    tx: &Connection,
    id: i64,
    preview: LinkPreview,
    touched: &mut Touched,
) -> Result<()> {
    let old = content_of(tx, id)?;
    let new = Content {
        preview: Some(preview),
        ..old.clone()
    };
    if new != old {
        tx.execute(
            "UPDATE messages SET content = ?2 WHERE id = ?1",
            params![id, content_json(&new)?],
        )?;
        touched.left_over.extend(left_over(id, &old, &new));
        touch(tx, id, touched)?;
    }
    Ok(())
}

/// The one row for a message known as `local` and as each of `refs`. A send
/// can be stored twice, once when the user sent it and once from syncing,
/// before anything ties the two together; then the first row stays, as others
/// may point to it.
fn merge_known(
    tx: &Connection,
    local: Option<i64>,
    refs: &[RemoteRef],
    touched: &mut Touched,
) -> Result<Option<i64>> {
    let mut rows = BTreeSet::new();
    for target in refs {
        rows.extend(find(tx, target)?);
    }
    let Some(keep) = local.or_else(|| rows.first().copied()) else {
        return Ok(None);
    };
    rows.remove(&keep);
    for extra in rows {
        let names = renamed(keep, &content_of(tx, keep)?, &content_of(tx, extra)?);
        touched.renamed.extend(names);
        touched.gone.push(extra);
        tx.execute(
            "UPDATE messages SET
               (conversation_id, sender_id, outgoing, position, date, thread, reply_scope,
                reply_ref, revision, edited, state, text, content, expires_at, expires_after,
                synced, mentions_me) =
               (SELECT conversation_id, sender_id, outgoing, position, date, thread, reply_scope,
                       reply_ref, revision, edited, state, text, content, expires_at, expires_after,
                       synced, mentions_me
                FROM messages WHERE id = ?2)
             WHERE id = ?1",
            [keep, extra],
        )?;
        for table in ["message_refs", "reactions", "reaction_totals"] {
            tx.execute(
                &format!("UPDATE OR IGNORE {table} SET message_id = ?1 WHERE message_id = ?2"),
                [keep, extra],
            )?;
        }
        tx.execute("DELETE FROM messages WHERE id = ?1", [extra])?;
    }
    Ok(Some(keep))
}

fn read_marker(tx: &Connection, conversation: i64, reader: &str) -> Result<Option<i64>> {
    let query = "SELECT position FROM read_markers WHERE conversation_id = ?1 AND reader = ?2";
    let marker = tx.query_row(query, params![conversation, reader], |row| row.get(0));
    Ok(marker.optional()?)
}

/// The service carried out a command that it won't report back in full: some
/// tell only the account's other devices.
pub(super) fn carried_out(tx: &Connection, command: &Command, touched: &mut Touched) -> Result<()> {
    match command {
        Command::Delete { targets, .. } => apply(tx, &Change::Deleted(targets.clone()), touched),
        Command::MarkRead {
            conversation,
            position,
        } => {
            let change = Change::Read {
                conversation: conversation.clone(),
                reader: None,
                position: *position,
            };
            apply(tx, &change, touched)
        }
        Command::Send { .. } | Command::Edit { .. } | Command::React { .. } => Ok(()),
    }
}

/// The service confirmed the send stored as `local`: give it its names and
/// place there.
pub(super) fn confirm(
    tx: &Connection,
    local: i64,
    receipt: &Receipt,
    touched: &mut Touched,
) -> Result<()> {
    if is_deleted(tx, &receipt.refs)? {
        return delete_message(tx, local, touched);
    }
    merge_known(tx, Some(local), &receipt.refs, touched)?;
    add_refs(tx, local, &receipt.refs)?;
    // Without a position from the service, it goes after what is there now.
    tx.execute(
        "UPDATE messages SET state = 'ok', date = COALESCE(?3, date),
                expires_at = COALESCE(?4, expires_at),
                position = CASE WHEN position < 9223372036854775807 THEN position
                  ELSE COALESCE(?2, (SELECT COALESCE(max(position), 0) + 1 FROM messages AS other
                    WHERE other.conversation_id = messages.conversation_id
                      AND other.position < 9223372036854775807)) END
         WHERE id = ?1",
        params![local, receipt.position, receipt.date, receipt.expires_at],
    )?;
    touch(tx, local, touched)?;
    apply_early(tx, &receipt.refs, touched)
}

pub(super) fn raise_last_date(tx: &Connection, conversation: i64, date: i64) -> Result<()> {
    tx.prepare_cached("UPDATE conversations SET last_date = max(last_date, ?2) WHERE id = ?1")?
        .execute([conversation, date])?;
    Ok(())
}

pub(super) fn delete_message(tx: &Connection, id: i64, touched: &mut Touched) -> Result<()> {
    let row: Option<(i64, bool, i64)> = tx
        .query_row(
            "DELETE FROM messages WHERE id = ?1 RETURNING conversation_id, outgoing, position",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((conversation, outgoing, position)) = row else {
        return Ok(());
    };
    tx.execute(
        "UPDATE conversations SET
           last_date = COALESCE((SELECT max(date) FROM messages WHERE conversation_id = ?1),
                                last_date),
           unread = max(0, unread - (?2 = 0 AND ?3 > COALESCE(
             (SELECT position FROM read_markers WHERE conversation_id = ?1 AND reader = ''),
             -9223372036854775808)))
         WHERE id = ?1",
        params![conversation, outgoing, position],
    )?;
    touched.insert(conversation);
    touched.gone.push(id);
    Ok(())
}

pub(super) fn gaps(tx: &Connection, conversation: i64) -> Result<Vec<(i64, i64)>> {
    Ok(tx
        .prepare_cached(
            "SELECT after, before FROM gaps WHERE conversation_id = ?1 ORDER BY after, before",
        )?
        .query_map([conversation], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

fn set_gaps(tx: &Connection, conversation: i64, gaps: Vec<(i64, i64)>) -> Result<()> {
    tx.execute(
        "DELETE FROM gaps WHERE conversation_id = ?1",
        [conversation],
    )?;
    for (after, before) in gaps {
        tx.execute(
            "INSERT INTO gaps (conversation_id, after, before) VALUES (?1, ?2, ?3)",
            [conversation, after, before],
        )?;
    }
    Ok(())
}

/// Whether any position lies strictly between the two.
fn has_room(after: i64, before: i64) -> bool {
    after.checked_add(1).is_some_and(|next| next < before)
}

fn merge_gaps(mut gaps: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    gaps.retain(|(after, before)| has_room(*after, *before));
    gaps.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (after, before) in gaps {
        match merged.last_mut() {
            // The bounds themselves are not missing, so gaps that only share
            // one stay apart.
            Some(last) if after < last.1 => last.1 = last.1.max(before),
            _ => merged.push((after, before)),
        }
    }
    merged
}

fn fill_gaps(gaps: Vec<(i64, i64)>, (from, to): (i64, i64)) -> Vec<(i64, i64)> {
    let mut left = Vec::new();
    for (after, before) in gaps {
        if from > to || from >= before || to <= after {
            left.push((after, before));
            continue;
        }
        left.extend(
            [(after, from), (to, before)]
                .into_iter()
                .filter(|(after, before)| has_room(*after, *before)),
        );
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = i64::MIN;
    const NEWEST: i64 = i64::MAX;

    #[test]
    fn filling_splits_and_closes_gaps() {
        assert_eq!(fill_gaps(vec![(0, 100)], (40, 60)), [(0, 40), (60, 100)]);
        assert_eq!(fill_gaps(vec![(0, 100)], (1, 99)), []);
        assert_eq!(fill_gaps(vec![(0, 100)], (0, 50)), [(50, 100)]);
        assert_eq!(fill_gaps(vec![(0, 100)], (100, 200)), [(0, 100)]);
        assert_eq!(fill_gaps(vec![(START, 100)], (START, 99)), []);
        assert_eq!(fill_gaps(vec![(START, 100)], (50, 99)), [(START, 50)]);
        assert_eq!(fill_gaps(vec![(5, NEWEST)], (6, NEWEST)), []);
        // A range the wrong way round fills nothing.
        assert_eq!(fill_gaps(vec![(0, 100)], (60, 40)), [(0, 100)]);
    }

    #[test]
    fn merging_joins_only_overlapping_gaps() {
        assert_eq!(merge_gaps(vec![(4, 9), (0, 5)]), [(0, 9)]);
        assert_eq!(merge_gaps(vec![(0, 5), (5, 9)]), [(0, 5), (5, 9)]);
        assert_eq!(merge_gaps(vec![(3, 4), (7, 7), (9, 2)]), []);
        assert_eq!(merge_gaps(vec![(START, NEWEST), (0, 5)]), [(START, NEWEST)]);
        assert_eq!(merge_gaps(vec![(NEWEST, START)]), []);
    }
}

/// Take every conversation out of a container.
fn empty_container(tx: &Connection, id: i64, touched: &mut Touched) -> Result<()> {
    let mut members = tx.prepare_cached(
        "DELETE FROM container_members WHERE container_id = ?1 RETURNING conversation_id",
    )?;
    for conversation in members.query_map([id], |row| row.get(0))? {
        touched.insert(conversation?);
    }
    Ok(())
}
