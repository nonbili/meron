//! What was written in a chat and not sent yet.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::ChatStore;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub text: String,
    /// JSON, which only those who write and show it read.
    pub mentions: String,
    /// The message it answers.
    pub reply_to: Option<i64>,
}

impl ChatStore {
    pub fn draft(&self, conversation: i64, thread: &str) -> Result<Option<Draft>> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT text, mentions, reply_to FROM drafts
                 WHERE conversation_id = ?1 AND thread = ?2",
            )?
            .query_row(params![conversation, thread], |row| {
                Ok(Draft {
                    text: row.get(0)?,
                    mentions: row.get(1)?,
                    reply_to: row.get(2)?,
                })
            })
            .optional()?)
    }

    /// Keep a draft in place of the one before. One that says nothing is none.
    /// What it answers may be gone by now, as may the chat.
    pub fn save_draft(&self, conversation: i64, thread: &str, draft: &Draft) -> Result<()> {
        let conn = self.conn();
        if draft.text.is_empty() && draft.reply_to.is_none() {
            conn.prepare_cached("DELETE FROM drafts WHERE conversation_id = ?1 AND thread = ?2")?
                .execute(params![conversation, thread])?;
            return Ok(());
        }
        conn.prepare_cached(
            "INSERT INTO drafts (conversation_id, thread, text, mentions, reply_to)
             SELECT id, ?2, ?3, ?4,
                    (SELECT m.id FROM messages m WHERE m.id = ?5 AND m.conversation_id = ?1)
             FROM conversations WHERE id = ?1
             ON CONFLICT (conversation_id, thread) DO UPDATE SET
               text = excluded.text, mentions = excluded.mentions, reply_to = excluded.reply_to",
        )?
        .execute(params![
            conversation,
            thread,
            draft.text,
            draft.mentions,
            draft.reply_to
        ])?;
        Ok(())
    }
}
