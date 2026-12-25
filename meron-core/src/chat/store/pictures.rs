//! What people and conversations look like. A service says so along with other
//! things, or has to be asked, and the picture itself is fetched once a window
//! shows it.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

use super::files::image_extension;
use super::wants::Want;
use super::{ChatEvent, ChatStore};
use crate::chat::adapter::Picture;
use crate::chat::runtime::now_ms;

/// How long an answer holds from a service that doesn't tell of changes.
const ASK_EVERY: i64 = 24 * 60 * 60 * 1000;

#[derive(Default)]
struct Row {
    source: Option<String>,
    /// When, if it had to be. Below zero it counts what the service said since.
    asked: i64,
    file: String,
    file_source: String,
}

fn row(conn: &Connection, name: &str) -> Result<Row> {
    let row = conn
        .prepare_cached("SELECT source, asked, file, file_source FROM pictures WHERE name = ?1")?
        .query_row([name], |row| {
            Ok(Row {
                source: row.get(0)?,
                asked: row.get(1)?,
                file: row.get(2)?,
                file_source: row.get(3)?,
            })
        })
        .optional()?;
    Ok(row.unwrap_or_default())
}

impl Row {
    /// What the service calls the picture to show, unless it has to be asked.
    fn told(self) -> (Option<String>, String) {
        let old = self.asked > 0 && now_ms() - self.asked > ASK_EVERY;
        (self.source.filter(|_| !old), self.file_source)
    }
}

/// The service said which picture somebody has, or that it is another one now.
/// Returns whether that is news, and the conversations that show another one now.
pub(super) fn told(tx: &Connection, name: &str, source: Option<&str>) -> Result<(bool, Vec<i64>)> {
    let known = tx
        .prepare_cached("SELECT 1 FROM pictures WHERE name = ?1")?
        .exists([name])?;
    let changed = tx
        .prepare_cached(
            "INSERT INTO pictures (name, source, asked) VALUES (?1, ?2, -1)
             ON CONFLICT (name) DO UPDATE SET source = excluded.source, asked = min(asked, 0) - 1
             WHERE source IS NOT excluded.source OR asked > 0 OR excluded.source IS NULL",
        )?
        .execute(params![name, source])?;
    if changed == 0 {
        return Ok((false, Vec::new()));
    }
    // Where nothing was known, whoever shows it has asked already. That spares
    // looking for everybody in a new account.
    let mut shown = tx.prepare_cached(
        "SELECT id FROM conversations WHERE remote_id = ?1
         UNION
         SELECT conversation_id FROM messages
         WHERE ?2 AND sender_id = (SELECT id FROM actors WHERE remote_id = ?1)",
    )?;
    let shown = shown.query_map(params![name, known], |row| row.get(0))?;
    Ok((true, shown.collect::<rusqlite::Result<_>>()?))
}

impl ChatStore {
    /// The name of the file with somebody's picture, or a conversation's. If
    /// that isn't here or may be out of date, it is fetched, and `chat` told.
    pub fn show_picture(&self, name: &str, chat: i64, soon: bool) -> Result<Option<String>> {
        let row = row(&self.conn(), name)?;
        let file = Some(row.file.clone()).filter(|file| !file.is_empty());
        let (source, here) = row.told();
        if source != Some(here) {
            self.wants.add(Want::Picture(name.into()), chat, soon);
        }
        Ok(file)
    }

    /// As [`Self::show_picture`], without fetching it.
    pub fn picture_here(&self, name: &str) -> Result<Option<String>> {
        let file = row(&self.conn(), name)?.file;
        Ok(Some(file).filter(|file| !file.is_empty()))
    }

    /// What the service calls somebody's picture, unless it has to be asked,
    /// and what it calls the one that is here.
    pub fn picture_source(&self, name: &str) -> Result<(Option<String>, String)> {
        Ok(row(&self.conn(), name)?.told())
    }

    /// What a picture is called that had to be asked for, if it was.
    pub fn asked_picture(&self, name: &str) -> Result<Option<String>> {
        let row = row(&self.conn(), name)?;
        Ok((row.asked > 0).then_some(row.file_source))
    }

    /// Changes with whatever is found out about somebody's picture.
    pub fn picture_version(&self, name: &str) -> Result<i64> {
        Ok(row(&self.conn(), name)?.asked)
    }

    /// Keep what was fetched for `source`, as of `version`. Returns whether it
    /// looks different.
    pub fn keep_picture(
        &self,
        name: &str,
        source: Option<&str>,
        version: i64,
        found: Picture,
    ) -> Result<bool> {
        let old = row(&self.conn(), name)?;
        let (file, id) = match found {
            Picture::Same => (old.file.clone(), old.file_source),
            Picture::Without => Default::default(),
            // One Meron can't show won't get better by fetching it again.
            Picture::New { id, image } => match image_extension(&image) {
                Some(_) => (self.write_picture("picture", &image)?, id),
                None => (String::new(), id),
            },
        };
        let asked = if source.is_none() { now_ms() } else { 0 };
        // Unless the service said meanwhile that it is yet another.
        self.conn().execute(
            "INSERT INTO pictures (name, source, asked, file, file_source)
             VALUES (?1, ?5, ?3, ?4, ?5)
             ON CONFLICT (name) DO UPDATE SET
               asked = iif(asked = ?2, excluded.asked, asked),
               source = iif(asked = ?2, excluded.source, source),
               file = excluded.file, file_source = excluded.file_source",
            params![name, version, asked, file, id],
        )?;
        let changed = old.file != file;
        if changed && !old.file.is_empty() {
            self.remove_file(&old.file);
        }
        Ok(changed)
    }

    /// The files of all of them. Those that are gone are to be fetched again.
    pub(super) fn picture_files(&self) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut files = conn.prepare("SELECT file FROM pictures WHERE file <> ''")?;
        let files = files.query_map([], |row| row.get(0))?;
        let files = files.collect::<rusqlite::Result<Vec<String>>>()?;
        let dir = self.files_dir();
        let (here, gone): (Vec<_>, Vec<_>) =
            files.into_iter().partition(|file| dir.join(file).is_file());
        for file in gone {
            conn.execute(
                // What the service said by itself still holds.
                "UPDATE pictures SET source = iif(asked > 0, NULL, source),
                   file = '', file_source = '' WHERE file = ?1",
                [file],
            )?;
        }
        Ok(here)
    }

    /// A message somebody wrote: its conversation, and what it is called.
    pub fn message_by(&self, actor: &str) -> Result<Option<(String, String)>> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT c.remote_id, r.ref FROM messages m
                 JOIN conversations c ON c.id = m.conversation_id
                 JOIN message_refs r ON r.message_id = m.id
                 WHERE m.sender_id = (SELECT id FROM actors WHERE remote_id = ?1)
                 ORDER BY m.id DESC LIMIT 1",
            )?
            .query_row([actor], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?)
    }

    /// Have something fetched that a window shows in `chat`.
    pub fn want(&self, want: Want, chat: i64, soon: bool) {
        self.wants.add(want, chat, soon);
    }

    /// Have the windows that show these look again.
    pub fn changed(&self, chats: Vec<i64>) {
        if !chats.is_empty() {
            self.notify(ChatEvent::Changed(chats));
        }
    }
}
