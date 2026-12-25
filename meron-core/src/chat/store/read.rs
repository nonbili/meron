//! What the chat list, a conversation and search show.

use std::collections::BTreeMap;

use anyhow::Result;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use serde::Serialize;

use super::ChatStore;
use super::apply::gaps;
use crate::chat::model::*;
use crate::chat::text::masked;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConversationRow {
    pub id: i64,
    pub remote_id: String,
    pub kind: ConversationKind,
    pub title: String,
    pub unread: i64,
    pub muted_until: i64,
    pub pinned: bool,
    pub archived: bool,
    pub joined: bool,
    pub capabilities: Capabilities,
    pub last_date: i64,
    pub mentions_only: bool,
    /// How many of the unread messages mention this account.
    pub unread_mentions: i64,
    /// The name of who invited this account, or what the service calls them,
    /// while it hasn't answered.
    pub invited_by: Option<String>,
    /// Whether a stranger began it, and the user hasn't answered them yet.
    pub requested: bool,
    /// Whether it is this account's chat with itself.
    pub to_self: bool,
    /// The beginning of what was written in it and not sent, or empty.
    pub draft: String,
}

/// A space or folder, with the conversations in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContainerRow {
    pub id: i64,
    pub title: String,
    pub conversations: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MessageRow {
    pub id: i64,
    pub conversation_id: i64,
    pub sender: Option<String>,
    pub sender_name: String,
    pub outgoing: bool,
    pub position: i64,
    pub date: i64,
    pub thread: String,
    pub reply_to: Option<RemoteRef>,
    pub edited: bool,
    pub state: MessageState,
    pub content: Content,
    pub refs: Vec<RemoteRef>,
    pub reactions: Vec<ReactionTotal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchRow {
    pub message_id: i64,
    pub conversation_id: i64,
    pub conversation_title: String,
    pub to_self: bool,
    pub sender_name: String,
    pub date: i64,
    /// Without what spoilers hide, though they are searched too.
    pub text: String,
}

/// Where a page of messages ended: the next one holds older messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TimelineCursor {
    pub position: i64,
    pub id: i64,
}

/// Where a message is, for an adapter that only knows what the service calls it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePlace {
    pub conversation: String,
    pub position: i64,
    pub reply_to: Option<RemoteRef>,
    pub sender: Option<String>,
    pub thread: Option<String>,
    /// Whether syncing brought it, and not only the answer to sending it.
    pub synced: bool,
    pub content: Content,
}

const CONVERSATION_COLUMNS: &str = "id, remote_id, kind,
    COALESCE(NULLIF(title, ''),
             (SELECT name FROM actors WHERE remote_id = conversations.remote_id), ''),
    unread, muted_until, pinned, archived, joined, capabilities, last_date, mentions_only,
    (SELECT count(*) FROM messages WHERE conversation_id = conversations.id AND mentions_me = 1
       AND outgoing = 0 AND position > COALESCE(
         (SELECT position FROM read_markers
          WHERE conversation_id = conversations.id AND reader = ''), -9223372036854775808)),
    CASE WHEN invited_by <> '' THEN COALESCE(
      (SELECT NULLIF(name, '') FROM actors WHERE remote_id = invited_by), invited_by) END,
    requested,
    kind = 'direct' AND COALESCE((SELECT is_self FROM actors
      WHERE remote_id = conversations.remote_id), 0),
    COALESCE((SELECT substr(text, 1, 200) FROM drafts
      WHERE conversation_id = conversations.id AND thread = ''), '')";

fn conversation_row(row: &Row<'_>) -> rusqlite::Result<ConversationRow> {
    Ok(ConversationRow {
        id: row.get(0)?,
        remote_id: row.get(1)?,
        kind: ConversationKind::parse(&row.get::<_, String>(2)?),
        title: row.get(3)?,
        unread: row.get(4)?,
        muted_until: row.get(5)?,
        pinned: row.get(6)?,
        archived: row.get(7)?,
        joined: row.get(8)?,
        capabilities: serde_json::from_str(&row.get::<_, String>(9)?).unwrap_or_default(),
        last_date: row.get(10)?,
        mentions_only: row.get(11)?,
        unread_mentions: row.get(12)?,
        invited_by: row.get(13)?,
        requested: row.get(14)?,
        to_self: row.get(15)?,
        draft: row.get(16)?,
    })
}

const MESSAGE_COLUMNS: &str = "m.id, m.conversation_id, a.remote_id, COALESCE(a.name, ''), \
     m.outgoing, m.position, m.date, m.thread, m.reply_scope, m.reply_ref, m.edited, m.state, \
     m.text, m.content";

fn message_row(row: &Row<'_>) -> rusqlite::Result<MessageRow> {
    let content: String = row.get(13)?;
    Ok(MessageRow {
        id: row.get(0)?,
        conversation_id: row.get(1)?,
        sender: row.get(2)?,
        sender_name: row.get(3)?,
        outgoing: row.get(4)?,
        position: row.get(5)?,
        date: row.get(6)?,
        thread: row.get(7)?,
        reply_to: match (row.get(8)?, row.get(9)?) {
            (Some(scope), Some(id)) => Some(RemoteRef { scope, id }),
            _ => None,
        },
        edited: row.get(10)?,
        state: MessageState::parse(&row.get::<_, String>(11)?),
        content: Content {
            text: row.get(12)?,
            // Content a newer Meron wrote still shows its text.
            ..serde_json::from_str(&content).unwrap_or_default()
        },
        refs: Vec::new(),
        reactions: Vec::new(),
    })
}

fn add_details(conn: &Connection, row: &mut MessageRow) -> Result<()> {
    row.refs = conn
        .prepare_cached("SELECT scope, ref FROM message_refs WHERE message_id = ?1")?
        .query_map([row.id], |row| {
            Ok(RemoteRef {
                scope: row.get(0)?,
                id: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    // Counts from the service cover people Meron knows nothing about, so they
    // win over counting the reactions it has.
    row.reactions = conn
        .prepare_cached(
            "SELECT key, count, mine FROM reaction_totals WHERE message_id = ?1
             UNION ALL
             SELECT key, count(*), max(is_self) FROM reactions
             JOIN actors ON actors.id = actor_id
             WHERE message_id = ?1
               AND NOT EXISTS (SELECT 1 FROM reaction_totals WHERE message_id = ?1)
             GROUP BY key
             ORDER BY 2 DESC, 1",
        )?
        .query_map([row.id], |row| {
            Ok(ReactionTotal {
                key: row.get(0)?,
                count: row.get(1)?,
                mine: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(())
}

/// All but those that were left, and invitations that were turned down or taken
/// back. Those stay, so that no other chat gets their id while a window still
/// has it.
const SHOWN: &str = "hidden = 0 AND (joined = 1 OR invited_by <> ''
    OR EXISTS (SELECT 1 FROM messages WHERE conversation_id = conversations.id))";

impl ChatStore {
    /// The chat list: pinned first, then by newest message.
    pub fn conversations(&self, archived: bool) -> Result<Vec<ConversationRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {CONVERSATION_COLUMNS} FROM conversations WHERE archived = ?1 AND {SHOWN}
             ORDER BY pinned DESC, last_date DESC, id DESC"
        ))?;
        let rows = stmt.query_map([archived], conversation_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn conversation(&self, id: i64) -> Result<Option<ConversationRow>> {
        Ok(self
            .conn()
            .prepare_cached(&format!(
                "SELECT {CONVERSATION_COLUMNS} FROM conversations WHERE id = ?1 AND {SHOWN}"
            ))?
            .query_row([id], conversation_row)
            .optional()?)
    }

    /// Whether a message was deleted, even one that was never here.
    pub fn is_deleted(&self, target: &RemoteRef) -> Result<bool> {
        super::apply::is_deleted(&self.conn(), std::slice::from_ref(target))
    }

    /// Meron's id for what the service calls `remote_id`.
    pub fn conversation_id(&self, remote_id: &str) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT id FROM conversations WHERE remote_id = ?1")?
            .query_row([remote_id], |row| row.get(0))
            .optional()?)
    }

    /// Whether a conversation waits for the user to answer a stranger. `None`
    /// when it isn't there, or was left.
    pub fn is_request(&self, remote_id: &str) -> Result<Option<bool>> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT requested FROM conversations WHERE remote_id = ?1 AND hidden = 0",
            )?
            .query_row([remote_id], |row| row.get(0))
            .optional()?)
    }

    /// Who wrote in a conversation, by how lately, with their names.
    pub fn senders(&self, conversation: i64) -> Result<Vec<(String, String)>> {
        let conn = self.conn();
        // Of the last few hundred messages: this is asked while typing.
        let mut rows = conn.prepare_cached(
            "SELECT a.remote_id, a.name FROM
               (SELECT sender_id, position FROM messages
                WHERE conversation_id = ?1 AND sender_id IS NOT NULL
                ORDER BY position DESC LIMIT 500) m
             JOIN actors a ON a.id = m.sender_id
             WHERE a.name <> '' GROUP BY a.id ORDER BY MAX(m.position) DESC",
        )?;
        let rows = rows.query_map([conversation], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every space and folder, by name.
    pub fn containers(&self) -> Result<Vec<ContainerRow>> {
        let conn = self.conn();
        let mut rows = conn
            .prepare_cached("SELECT id, title FROM containers ORDER BY title COLLATE NOCASE, id")?
            .query_map([], |row| {
                Ok(ContainerRow {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    conversations: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for row in &mut rows {
            row.conversations = conn
                .prepare_cached(
                    "SELECT conversation_id FROM container_members WHERE container_id = ?1
                     ORDER BY sort",
                )?
                .query_map([row.id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(rows)
    }

    /// How many unread messages the user would want to hear of, leaving out
    /// muted and archived chats. Where only mentions count, it is how many of
    /// those there are. An invitation counts as one.
    pub fn unread_messages(&self) -> Result<i64> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT COALESCE(sum(CASE
                   WHEN invited_by <> '' THEN 1
                   WHEN unread <= 0 OR muted_until > ?1 THEN 0
                   WHEN mentions_only = 0 THEN unread
                   ELSE min(unread, (
                     SELECT count(*) FROM messages WHERE conversation_id = conversations.id
                       AND mentions_me = 1 AND outgoing = 0 AND position > COALESCE(
                         (SELECT position FROM read_markers
                          WHERE conversation_id = conversations.id AND reader = ''),
                         -9223372036854775808))) END), 0)
                 FROM conversations WHERE archived = 0 AND hidden = 0",
            )?
            .query_row([crate::chat::runtime::now_ms()], |row| row.get(0))?)
    }

    /// Whether the user would want to hear of a message: it is unread, also
    /// counting what the service is yet to be told, in a chat that is neither
    /// muted nor archived. Where only mentions count, it has to be one.
    pub fn is_news(&self, message: i64) -> Result<bool> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT EXISTS (
                   SELECT 1 FROM messages m JOIN conversations c ON c.id = m.conversation_id
                   WHERE m.id = ?1 AND NOT m.outgoing
                     AND c.unread > 0 AND c.archived = 0 AND c.hidden = 0 AND c.muted_until <= ?2
                     AND (c.mentions_only = 0 OR m.mentions_me = 1)
                     AND m.position > max(
                       COALESCE((SELECT position FROM read_markers
                                 WHERE conversation_id = c.id AND reader = ''),
                                -9223372036854775808),
                       COALESCE((SELECT max(json_extract(command, '$.mark_read.position'))
                                 FROM outbox WHERE conversation_id = c.id),
                                -9223372036854775808)))",
            )?
            .query_row([message, crate::chat::runtime::now_ms()], |row| row.get(0))?)
    }

    /// By chat, the newest message the user would want to hear of.
    pub fn newest_news(&self) -> Result<BTreeMap<i64, i64>> {
        let newest: Vec<(i64, i64)> = self
            .conn()
            .prepare_cached(
                "SELECT c.id, (SELECT m.id FROM messages m
                               WHERE m.conversation_id = c.id AND NOT m.outgoing
                                 AND (c.mentions_only = 0 OR m.mentions_me = 1)
                               ORDER BY m.position DESC, m.id DESC LIMIT 1) AS newest
                 FROM conversations c WHERE c.unread > 0 AND newest IS NOT NULL",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut news = BTreeMap::new();
        for (chat, id) in newest {
            if self.is_news(id)? {
                news.insert(chat, id);
            }
        }
        Ok(news)
    }

    pub fn message(&self, id: i64) -> Result<Option<MessageRow>> {
        let conn = self.conn();
        let row = conn
            .prepare_cached(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages m LEFT JOIN actors a ON a.id = m.sender_id
                 WHERE m.id = ?1"
            ))?
            .query_row([id], message_row)
            .optional()?;
        row.map(|mut row| {
            add_details(&conn, &mut row)?;
            Ok(row)
        })
        .transpose()
    }

    /// What this account reacted to a message with.
    pub fn my_reactions(&self, target: &RemoteRef) -> Result<Vec<String>> {
        let Some(id) = self.message_id(target)? else {
            return Ok(Vec::new());
        };
        let reactions = self.message(id)?.map(|row| row.reactions);
        Ok(reactions
            .into_iter()
            .flatten()
            .filter(|reaction| reaction.mine)
            .map(|reaction| reaction.key)
            .collect())
    }

    /// Meron's id for a message the service names.
    pub fn message_id(&self, target: &RemoteRef) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT message_id FROM message_refs WHERE scope = ?1 AND ref = ?2")?
            .query_row(params![target.scope, target.id], |row| row.get(0))
            .optional()?)
    }

    /// Why sending a message failed.
    pub fn send_error(&self, message: i64) -> Result<Option<String>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT error FROM outbox WHERE message_id = ?1")?
            .query_row([message], |row| row.get(0))
            .optional()?)
    }

    /// How far anybody but this account has read.
    pub fn read_by_others(&self, conversation: i64) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT max(position) FROM read_markers
                 WHERE conversation_id = ?1 AND reader <> ''",
            )?
            .query_row([conversation], |row| row.get(0))?)
    }

    /// Up to `limit` messages older than `before`, newest first.
    pub fn timeline(
        &self,
        conversation: i64,
        before: Option<TimelineCursor>,
        limit: u32,
    ) -> Result<Vec<MessageRow>> {
        self.timeline_of(conversation, "", before, limit)
    }

    /// The same for one thread, with the message it began with. Without a
    /// `thread`, for all of them.
    pub fn timeline_of(
        &self,
        conversation: i64,
        thread: &str,
        before: Option<TimelineCursor>,
        limit: u32,
    ) -> Result<Vec<MessageRow>> {
        let mut rows = self.rows(conversation, thread, before, limit)?;
        let conn = self.conn();
        for row in &mut rows {
            add_details(&conn, row)?;
        }
        Ok(rows)
    }

    /// The same without their refs and reactions.
    pub(crate) fn timeline_rows(
        &self,
        conversation: i64,
        before: Option<TimelineCursor>,
        limit: u32,
    ) -> Result<Vec<MessageRow>> {
        self.rows(conversation, "", before, limit)
    }

    /// How many answers a thread has, by its name.
    pub fn thread_size(&self, conversation: i64, thread: &str) -> Result<i64> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT count(*) FROM messages
                 WHERE conversation_id = ?1 AND thread = ?2 AND thread <> ''",
            )?
            .query_row(params![conversation, thread], |row| row.get(0))?)
    }

    fn rows(
        &self,
        conversation: i64,
        thread: &str,
        before: Option<TimelineCursor>,
        limit: u32,
    ) -> Result<Vec<MessageRow>> {
        let conn = self.conn();
        // Messages waiting to be sent share the last position, so the first
        // page has no bound rather than a largest one.
        let bound = if before.is_some() {
            "AND (m.position, m.id) < (?3, ?4)"
        } else {
            "AND ?3 IS NULL AND ?4 IS NULL"
        };
        let within = if thread.is_empty() {
            "AND ?5 = ''"
        } else {
            "AND m.id IN (SELECT id FROM messages
                          WHERE conversation_id = ?1 AND thread = ?5 AND thread <> ''
                          UNION ALL
                          SELECT message_id FROM message_refs WHERE ref = ?5
                            AND scope IN ('', (SELECT remote_id FROM conversations WHERE id = ?1)))"
        };
        let rows = conn
            .prepare_cached(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages m LEFT JOIN actors a ON a.id = m.sender_id
                 WHERE m.conversation_id = ?1 {bound} {within}
                 ORDER BY m.position DESC, m.id DESC LIMIT ?2"
            ))?
            .query_map(
                params![
                    conversation,
                    limit,
                    before.map(|cursor| cursor.position),
                    before.map(|cursor| cursor.id),
                    thread
                ],
                message_row,
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Up to where syncing brought messages. Newer ones may be stored, sent
    /// from here, with others before them that haven't been received.
    pub fn synced_position(&self, conversation: &str) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT max(position) FROM messages
                 WHERE conversation_id = (SELECT id FROM conversations WHERE remote_id = ?1)
                   AND synced",
            )?
            .query_row([conversation], |row| row.get(0))?)
    }

    /// The position of the newest message the service has.
    pub fn newest_position(&self, conversation: &str) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT max(position) FROM messages
                 WHERE conversation_id = (SELECT id FROM conversations WHERE remote_id = ?1)
                   AND position < 9223372036854775807",
            )?
            .query_row([conversation], |row| row.get(0))?)
    }

    /// The message the service calls `target`.
    pub fn find_message(&self, target: &RemoteRef) -> Result<Option<MessagePlace>> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT c.remote_id, m.position, m.text, m.reply_scope, m.reply_ref, m.content,
                        a.remote_id, NULLIF(m.thread, ''), m.synced
                 FROM message_refs r JOIN messages m ON m.id = r.message_id
                 JOIN conversations c ON c.id = m.conversation_id
                 LEFT JOIN actors a ON a.id = m.sender_id
                 WHERE r.scope = ?1 AND r.ref = ?2",
            )?
            .query_row([&target.scope, &target.id], |row| {
                Ok(MessagePlace {
                    conversation: row.get(0)?,
                    position: row.get(1)?,
                    reply_to: match (row.get(3)?, row.get(4)?) {
                        (Some(scope), Some(id)) => Some(RemoteRef { scope, id }),
                        _ => None,
                    },
                    sender: row.get(6)?,
                    thread: row.get(7)?,
                    synced: row.get(8)?,
                    content: Content {
                        text: row.get(2)?,
                        ..serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default()
                    },
                })
            })
            .optional()?)
    }

    /// How far `reader` has read, by the actor's name on the service.
    pub fn read_marker(&self, conversation: i64, reader: &str) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT position FROM read_markers WHERE conversation_id = ?1 AND reader = ?2",
            )?
            .query_row(params![conversation, reader], |row| row.get(0))
            .optional()?)
    }

    /// An actor's name, if it is known.
    pub fn actor_name(&self, actor: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT name FROM actors WHERE remote_id = ?1 AND name <> ''")?
            .query_row([actor], |row| row.get(0))
            .optional()?)
    }

    /// What a person or conversation is called, if that is known.
    pub fn name_of(&self, remote_id: &str) -> Result<Option<String>> {
        if let Some(name) = self.actor_name(remote_id)? {
            return Ok(Some(name));
        }
        let query = "SELECT title FROM conversations WHERE remote_id = ?1 AND title <> ''";
        Ok(self
            .conn()
            .prepare_cached(query)?
            .query_row([remote_id], |row| row.get(0))
            .optional()?)
    }

    /// What the service calls the messages up to `position`: all of them, or
    /// those from others that this account hasn't read.
    pub fn refs_until(
        &self,
        conversation: &str,
        position: i64,
        unread: bool,
    ) -> Result<Vec<RemoteRef>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT r.scope, r.ref FROM messages m JOIN message_refs r ON r.message_id = m.id
             JOIN conversations c ON c.id = m.conversation_id
             WHERE c.remote_id = ?1 AND m.position <= ?2 AND (?3 = 0 OR m.outgoing = 0
               AND m.position > COALESCE((SELECT position FROM read_markers
                 WHERE conversation_id = c.id AND reader = ''), -9223372036854775808))
             ORDER BY m.position, r.ref",
        )?;
        let rows = stmt.query_map(params![conversation, position, unread], |row| {
            Ok(RemoteRef {
                scope: row.get(0)?,
                id: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many messages of others are stored between two positions.
    pub fn count_incoming(&self, conversation: &str, after: i64, before: i64) -> Result<i64> {
        Ok(self.conn().query_row(
            "SELECT count(*) FROM messages m JOIN conversations c ON c.id = m.conversation_id
             WHERE c.remote_id = ?1 AND m.outgoing = 0 AND m.position > ?2 AND m.position < ?3",
            params![conversation, after, before],
            |row| row.get(0),
        )?)
    }

    /// Where a conversation's stored history has holes: messages strictly
    /// between the positions are missing.
    pub fn gaps(&self, conversation: i64) -> Result<Vec<(i64, i64)>> {
        gaps(&self.conn(), conversation)
    }

    /// Messages containing every word of `query`, newest first. `before` is
    /// a date and the message id to stop short of on that date.
    pub fn search(
        &self,
        query: &str,
        before: Option<(i64, i64)>,
        limit: u32,
    ) -> Result<Vec<SearchRow>> {
        self.find(None, query, before, limit)
    }

    /// The same in one conversation, from its newest message on.
    pub fn search_in(&self, conversation: i64, query: &str, limit: u32) -> Result<Vec<SearchRow>> {
        self.find(Some(conversation), query, None, limit)
    }

    fn find(
        &self,
        conversation: Option<i64>,
        query: &str,
        before: Option<(i64, i64)>,
        limit: u32,
    ) -> Result<Vec<SearchRow>> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let (date, id) = before.unwrap_or((i64::MAX, i64::MAX));
        let mut args: Vec<Value> = vec![date.into(), id.into()];
        // The index finds three characters or more; shorter words, common in
        // Chinese and Japanese, are looked for in each candidate.
        let (indexed, scanned): (Vec<_>, Vec<_>) =
            words.iter().partition(|word| word.chars().count() >= 3);
        let mut filter = String::new();
        if !indexed.is_empty() {
            filter.push_str(
                " AND m.id IN (SELECT rowid FROM messages_fts WHERE messages_fts MATCH ?3)",
            );
            // Quoted, so a word can't be read as FTS syntax.
            let phrases: Vec<String> = indexed
                .iter()
                .map(|word| format!("\"{}\"", word.replace('"', "\"\"")))
                .collect();
            args.push(phrases.join(" AND ").into());
        }
        if let Some(conversation) = conversation {
            args.push(conversation.into());
            filter.push_str(&format!(" AND m.conversation_id = ?{}", args.len()));
        }
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT m.id, m.conversation_id,
                    COALESCE(NULLIF(c.title, ''),
                             (SELECT name FROM actors WHERE remote_id = c.remote_id), ''),
                    COALESCE(a.name, ''), m.date, m.text, m.content,
                    c.kind = 'direct' AND COALESCE(
                      (SELECT is_self FROM actors WHERE remote_id = c.remote_id), 0)
             FROM messages m JOIN conversations c ON c.id = m.conversation_id
             LEFT JOIN actors a ON a.id = m.sender_id
             WHERE c.hidden = 0 AND (m.date, m.id) < (?1, ?2) AND m.text <> ''{filter}
             ORDER BY m.date DESC, m.id DESC"
        ))?;
        let mut rows = stmt.query(params_from_iter(args))?;
        let mut hits = Vec::new();
        while hits.len() < limit as usize
            && let Some(row) = rows.next()?
        {
            let text: String = row.get(5)?;
            if !scanned.is_empty() {
                let lower = text.to_lowercase();
                if !scanned.iter().all(|word| lower.contains(word.as_str())) {
                    continue;
                }
            }
            let content: String = row.get(6)?;
            let content = Content {
                text,
                ..serde_json::from_str(&content).unwrap_or_default()
            };
            hits.push(SearchRow {
                message_id: row.get(0)?,
                conversation_id: row.get(1)?,
                conversation_title: row.get(2)?,
                to_self: row.get(7)?,
                sender_name: row.get(3)?,
                date: row.get(4)?,
                text: masked(&content),
            });
        }
        Ok(hits)
    }
}
