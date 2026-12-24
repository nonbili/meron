//! What the user asked for, kept until the service confirms it.
//!
//! An entry is marked as sending, with the identity it goes out under, before
//! anything reaches the network. After a crash that mark is what tells a send
//! that may have arrived from one that never left.

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};

use super::apply::{
    Touched, apply, carried_out, confirm, content_json, delete_message, is_known, next_id,
    raise_last_date,
};
use super::{ChatEvent, ChatStore};
use crate::chat::adapter::{Delivery, Outcome, Prepared, Receipt};
use crate::chat::model::*;
use crate::chat::text::drop_invalid_entities;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboxState {
    Queued,
    /// Handed to the service, whose answer isn't known.
    Sending,
    /// Arrived; syncing will bring the result.
    Accepted,
    Uncertain,
    Failed,
}

impl OutboxState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Sending => "sending",
            Self::Accepted => "accepted",
            Self::Uncertain => "uncertain",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "queued" => Self::Queued,
            "sending" => Self::Sending,
            "accepted" => Self::Accepted,
            "failed" => Self::Failed,
            _ => Self::Uncertain,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxEntry {
    pub id: i64,
    pub txn: String,
    pub message_id: Option<i64>,
    pub command: Command,
    /// Set once it has been tried.
    pub prepared: Option<Prepared>,
    pub state: OutboxState,
    pub attempts: i64,
    pub error: String,
}

const COLUMNS: &str = "id, txn, message_id, command, prepared, delivery, state, attempts, error";

type RawEntry = (OutboxEntry, String, Option<Vec<u8>>, Option<String>);

fn raw_entry(row: &Row<'_>) -> rusqlite::Result<RawEntry> {
    let entry = OutboxEntry {
        id: row.get(0)?,
        txn: row.get(1)?,
        message_id: row.get(2)?,
        command: Command::MarkRead {
            conversation: String::new(),
            position: 0,
        },
        prepared: None,
        state: OutboxState::parse(&row.get::<_, String>(6)?),
        attempts: row.get(7)?,
        error: row.get(8)?,
    };
    Ok((entry, row.get(3)?, row.get(4)?, row.get(5)?))
}

fn entry((mut entry, command, identity, delivery): RawEntry) -> Result<OutboxEntry> {
    entry.command = serde_json::from_str(&command).context("read an outbox command")?;
    if let (Some(identity), Some(delivery)) = (identity, delivery) {
        entry.prepared = Some(Prepared {
            txn: entry.txn.clone(),
            command: entry.command.clone(),
            delivery: Delivery::parse(&delivery),
            identity,
        });
    }
    Ok(entry)
}

impl ChatStore {
    /// Record what the user asked for. A message shows up in the conversation
    /// at once, marked pending; its id is returned.
    pub fn enqueue(&self, command: Command, now: i64) -> Result<Option<i64>> {
        let ids = self.enqueue_all(vec![command], now)?;
        Ok(ids.into_iter().next().flatten())
    }

    /// Record several at once: all of them or, on an error, none, whose files
    /// are gone then.
    pub fn enqueue_all(&self, mut commands: Vec<Command>, now: i64) -> Result<Vec<Option<i64>>> {
        let queued = self.try_enqueue(&mut commands, now);
        if queued.is_err() {
            for command in &commands {
                if let Command::Send { content, .. } = command {
                    self.drop_outgoing(&content.media);
                }
            }
        }
        let (conversations, messages) = queued?;
        self.sends_changed.notify_one();
        self.notify(ChatEvent::Changed(conversations));
        Ok(messages)
    }

    fn try_enqueue(
        &self,
        commands: &mut [Command],
        now: i64,
    ) -> Result<(Vec<i64>, Vec<Option<i64>>)> {
        let mut queued = (Vec::new(), Vec::new());
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for command in commands {
            let conversation: i64 = tx
                .query_row(
                    "SELECT id FROM conversations WHERE remote_id = ?1",
                    [command.conversation()],
                    |row| row.get(0),
                )
                .optional()?
                .context("no such conversation")?;
            if let Command::Edit { target, .. } | Command::React { target, .. } = &*command
                && !is_known(&tx, target)?
            {
                bail!("the message is gone");
            }
            if let Command::Send { content, .. } | Command::Edit { content, .. } = &mut *command {
                drop_invalid_entities(content);
            }
            let message = match &mut *command {
                Command::Send {
                    content,
                    reply_to,
                    thread,
                    ..
                } => {
                    let id = next_id(&tx)?;
                    self.claim_files(id, content)?;
                    tx.execute(
                        "INSERT INTO messages (id, conversation_id, sender_id, outgoing, position,
                                               date, thread, reply_scope, reply_ref, state, text,
                                               content, synced)
                         VALUES (?1, ?2, (SELECT id FROM actors WHERE is_self = 1), 1,
                                 9223372036854775807, ?3, ?4, ?5, ?6, 'pending', ?7, ?8, 0)",
                        params![
                            id,
                            conversation,
                            now,
                            thread.as_deref().unwrap_or(""),
                            reply_to.as_ref().map(|reply| &reply.scope),
                            reply_to.as_ref().map(|reply| &reply.id),
                            content.text,
                            content_json(content)?,
                        ],
                    )?;
                    raise_last_date(&tx, conversation, now)?;
                    Some(id)
                }
                // Only the furthest position matters.
                Command::MarkRead { .. } => {
                    tx.execute(
                        "DELETE FROM outbox WHERE conversation_id = ?1 AND state = 'queued'
                           AND json_extract(command, '$.mark_read') IS NOT NULL",
                        [conversation],
                    )?;
                    None
                }
                _ => None,
            };
            tx.execute(
                "INSERT INTO outbox (id, txn, conversation_id, message_id, command)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    next_id(&tx)?,
                    uuid::Uuid::new_v4().simple().to_string(),
                    conversation,
                    message,
                    serde_json::to_string(command)?
                ],
            )?;
            if !queued.0.contains(&conversation) {
                queued.0.push(conversation);
            }
            queued.1.push(message);
        }
        tx.commit()?;
        Ok(queued)
    }

    /// The next entry to send. Entries of one conversation go in order: a
    /// later one waits while an earlier one is waiting or on its way.
    pub(crate) fn next_send(&self, now: i64) -> Result<Option<OutboxEntry>> {
        self.conn()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM outbox AS entry
                     WHERE state = 'queued' AND not_before <= ?1 AND NOT EXISTS (
                       SELECT 1 FROM outbox AS earlier
                       WHERE earlier.conversation_id = entry.conversation_id
                         AND earlier.id < entry.id AND earlier.state IN ('queued', 'sending'))
                     ORDER BY id LIMIT 1"
                ),
                [now],
                raw_entry,
            )
            .optional()?
            .map(entry)
            .transpose()
    }

    /// Whether anything is on its way out, or waits only for its turn. What
    /// failed waits for the user.
    pub(crate) fn has_sends(&self) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM outbox WHERE state IN ('queued', 'sending'))",
            [],
            |row| row.get(0),
        )?)
    }

    /// Entries whose try was cut short by a crash or a lost connection.
    pub(crate) fn interrupted_sends(&self) -> Result<Vec<OutboxEntry>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM outbox WHERE state = 'sending' ORDER BY id"
        ))?;
        let rows = stmt.query_map([], raw_entry)?;
        rows.map(|row| entry(row?)).collect()
    }

    /// Note that `prepared` is about to reach the network.
    pub(crate) fn mark_sending(&self, id: i64, prepared: &Prepared) -> Result<()> {
        let changed = self.conn().execute(
            "UPDATE outbox SET state = 'sending', prepared = ?2, delivery = ?3,
                    attempts = attempts + 1
             WHERE id = ?1 AND state = 'queued'",
            params![id, prepared.identity, prepared.delivery.as_str()],
        )?;
        if changed == 0 {
            bail!("the entry was removed or is already being sent");
        }
        Ok(())
    }

    /// Record how a try ended.
    pub(crate) fn finish_send(&self, id: i64, outcome: &Outcome, now: i64) -> Result<()> {
        let mut touched = Touched::default();
        let mut refused = None;
        {
            let mut conn = self.conn();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let entry: Option<(Option<i64>, String, i64)> = tx
                .query_row(
                    "SELECT message_id, command, conversation_id FROM outbox WHERE id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            // Syncing can bring the message, and settle the entry, before the
            // answer to the send gets here.
            let Some((message, command, conversation)) = entry else {
                return Ok(());
            };
            let set = |state: OutboxState, not_before: i64, error: &str| {
                tx.execute(
                    "UPDATE outbox SET state = ?2, not_before = ?3, error = ?4 WHERE id = ?1",
                    params![id, state.as_str(), not_before, error],
                )
            };
            match outcome {
                Outcome::Confirmed(receipt) => {
                    tx.execute("DELETE FROM outbox WHERE id = ?1", [id])?;
                    match message {
                        Some(message) => confirm(&tx, message, receipt, &mut touched)?,
                        None => carried_out(&tx, &serde_json::from_str(&command)?, &mut touched)?,
                    }
                    let synced = message.map(|message| is_synced(&tx, message)).transpose()?;
                    for change in &receipt.changes {
                        apply(&tx, change, &mut touched)?;
                    }
                    // What the receipt says of the message didn't come from
                    // syncing, which may still have older ones to bring.
                    if let Some(message) = message
                        && synced == Some(false)
                    {
                        tx.execute("UPDATE messages SET synced = 0 WHERE id = ?1", [message])?;
                    }
                }
                Outcome::Accepted if message.is_some() => {
                    set(OutboxState::Accepted, 0, "")?;
                }
                Outcome::Accepted => {
                    tx.execute("DELETE FROM outbox WHERE id = ?1", [id])?;
                }
                Outcome::RetryAfter(delay) => {
                    set(OutboxState::Queued, now.saturating_add(*delay), "")?;
                }
                // Nothing on screen stands for it to show the reason or to try
                // again from, so it is said once.
                Outcome::Rejected(reason) if message.is_none() => {
                    tx.execute("DELETE FROM outbox WHERE id = ?1", [id])?;
                    refused = match serde_json::from_str(&command)? {
                        Command::MarkRead { .. } => None,
                        Command::Edit { content, .. } => Some((conversation, content.text)),
                        _ => Some((conversation, String::new())),
                    }
                    .map(|(conversation, text)| ChatEvent::Refused {
                        conversation,
                        text,
                        reason: reason.clone(),
                    });
                }
                Outcome::Rejected(reason) => {
                    set(OutboxState::Failed, 0, reason)?;
                    mark_message(&tx, message, MessageState::Failed, &mut touched)?;
                }
                Outcome::Uncertain => {
                    set(OutboxState::Uncertain, 0, "")?;
                    mark_message(&tx, message, MessageState::Uncertain, &mut touched)?;
                }
            }
            self.step()?;
            tx.commit()?;
        }
        self.tell(touched);
        if let Some(refused) = refused {
            self.notify(refused);
        }
        Ok(())
    }

    /// The user wants a failed or uncertain message sent again. It goes out
    /// under a new identity: the service would drop a repeat of the old one.
    pub fn resend(&self, message: i64) -> Result<()> {
        let mut touched = Touched::default();
        {
            let mut conn = self.conn();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let changed = tx.execute(
                "UPDATE outbox SET state = 'queued', txn = ?2, prepared = NULL, delivery = NULL,
                        attempts = 0, not_before = 0, error = ''
                 WHERE message_id = ?1 AND state IN ('failed', 'uncertain')",
                params![message, uuid::Uuid::new_v4().simple().to_string()],
            )?;
            if changed == 0 {
                bail!("the message isn't waiting to be sent again");
            }
            mark_message(&tx, Some(message), MessageState::Pending, &mut touched)?;
            tx.commit()?;
        }
        self.sends_changed.notify_one();
        self.tell(touched);
        Ok(())
    }

    /// Give up on a message that hasn't been sent, or may not have been.
    pub fn discard(&self, message: i64) -> Result<()> {
        let mut touched = Touched::default();
        {
            let mut conn = self.conn();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let changed = tx.execute(
                "DELETE FROM outbox WHERE message_id = ?1
                   AND state IN ('queued', 'failed', 'uncertain')",
                [message],
            )?;
            if changed == 0 {
                bail!("the message is being sent or has been");
            }
            delete_message(&tx, message, &mut touched)?;
            tx.commit()?;
        }
        self.tell(touched);
        Ok(())
    }

    pub fn outbox(&self) -> Result<Vec<OutboxEntry>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM outbox ORDER BY id"))?;
        let rows = stmt.query_map([], raw_entry)?;
        rows.map(|row| entry(row?)).collect()
    }
}

fn is_synced(tx: &Connection, message: i64) -> Result<bool> {
    let query = "SELECT synced FROM messages WHERE id = ?1";
    let synced = tx
        .query_row(query, [message], |row| row.get(0))
        .optional()?;
    Ok(synced.unwrap_or(false))
}

fn mark_message(
    tx: &Connection,
    message: Option<i64>,
    state: MessageState,
    touched: &mut Touched,
) -> Result<()> {
    let Some(message) = message else {
        return Ok(());
    };
    let conversation: Option<i64> = tx
        .query_row(
            "UPDATE messages SET state = ?2 WHERE id = ?1 RETURNING conversation_id",
            params![message, state.as_str()],
            |row| row.get(0),
        )
        .optional()?;
    touched.conversations.extend(conversation);
    Ok(())
}

/// A confirmation with nothing to say about where the message ended up.
impl From<Vec<RemoteRef>> for Receipt {
    fn from(refs: Vec<RemoteRef>) -> Self {
        Self {
            refs,
            ..Self::default()
        }
    }
}
