//! One chat account's encrypted database.
//!
//! [`ChatStore::commit`] is the only way the shared tables learn what a
//! service sent. It stores a batch and the checkpoint after it in one
//! transaction: a crash leaves both or neither, and the service replays what
//! is missing.
//!
//! The rules in `store::db::migrations` apply to the migrations here too.

mod apply;
mod drafts;
mod files;
mod outbox;
mod pictures;
mod read;
#[cfg(test)]
mod tests;
mod wants;

pub use drafts::Draft;
pub use files::{file_name, name_of, source_id};
pub use outbox::{OutboxEntry, OutboxState};
pub use read::{
    ContainerRow, ConversationRow, MessagePlace, MessageRow, SearchRow, TimelineCursor,
};
pub use wants::{Want, Wants};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tokio::sync::{Notify, broadcast};

use super::adapter::{Ephemeral, RecoveryJob};
use crate::store::{Migration, Step};

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "0001_initial",
        step: Step::Sql(include_str!("migrations/0001_initial.sql")),
        source: include_str!("migrations/0001_initial.sql"),
    },
    Migration {
        version: 2,
        name: "0002_pictures",
        step: Step::Sql(include_str!("migrations/0002_pictures.sql")),
        source: include_str!("migrations/0002_pictures.sql"),
    },
    Migration {
        version: 3,
        name: "0003_requests",
        step: Step::Sql(include_str!("migrations/0003_requests.sql")),
        source: include_str!("migrations/0003_requests.sql"),
    },
    Migration {
        version: 4,
        name: "0004_drafts",
        step: Step::Sql(include_str!("migrations/0004_drafts.sql")),
        source: include_str!("migrations/0004_drafts.sql"),
    },
];

/// The adapter's own state, read and written outside of batches only while
/// nothing depends on their order (signing in, new connection keys).
#[derive(Clone, PartialEq, Eq)]
pub struct PrivateWrite {
    pub space: String,
    pub key: String,
    /// `None` removes it.
    pub value: Option<Vec<u8>>,
}

/// Names what is written, never the value: it may be a login key.
impl std::fmt::Debug for PrivateWrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PrivateWrite({}/{})", self.space, self.key)
    }
}

/// Which sign-in the account's session came from, if not its first.
const SESSION: &str = "session";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatEvent {
    /// These conversations changed, or their messages did.
    Changed(Vec<i64>),
    /// These messages just came in, unread.
    Arrived(Vec<i64>),
    /// The account began or stopped having a problem.
    Status,
    /// The service refused a change to a message, for this reason.
    Refused {
        conversation: i64,
        /// What an edit would have made of the message.
        text: String,
        reason: String,
    },
    Ephemeral(Ephemeral),
}

pub struct ChatStore {
    conn: Mutex<Connection>,
    path: PathBuf,
    events: broadcast::Sender<ChatEvent>,
    /// Wake the runtime for a new recovery job, or a new send.
    pub(crate) jobs_changed: Arc<Notify>,
    pub(crate) sends_changed: Arc<Notify>,
    /// The account may have another picture now.
    pub(crate) own_picture: Arc<Notify>,
    /// What windows show and isn't here yet.
    pub(crate) wants: Wants,
    /// See [`Self::announce_late`].
    late_since: OnceLock<i64>,
    /// Held by an adapter while it changes private state it has read, so that
    /// a run on its way out can't undo what the next one writes.
    pub(crate) private_turn: Arc<tokio::sync::Mutex<()>>,
    /// Fails a commit after this many steps, to test that nothing of it stays.
    #[cfg(test)]
    pub(crate) fail_after: std::sync::atomic::AtomicI64,
}

const LATE_SINCE: &str = "late_since";

impl ChatStore {
    /// Open or create the database at `path`. There is no unencrypted form: it
    /// holds login keys that are as good as the account.
    pub fn open(path: &Path, key: &str) -> Result<Self> {
        let conn = crate::store::open_encrypted_at(path, key, MIGRATIONS)
            .with_context(|| format!("open chat database {}", path.display()))?;
        // A confirmed send or a saved checkpoint must survive a power cut.
        conn.execute_batch("PRAGMA synchronous = FULL;")?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: path.to_path_buf(),
            events: broadcast::channel(256).0,
            jobs_changed: Arc::default(),
            sends_changed: Arc::default(),
            own_picture: Arc::default(),
            wants: Wants::default(),
            late_since: OnceLock::new(),
            private_turn: Arc::default(),
            #[cfg(test)]
            fail_after: std::sync::atomic::AtomicI64::new(i64::MAX),
        })
    }

    /// Count messages as news that come hours late, as they do where nothing
    /// stays connected. Not those from before this was first asked for: they
    /// are what the account already had when it was added.
    pub fn announce_late(&self) -> Result<()> {
        let since = match self.meta(LATE_SINCE)? {
            Some(since) => since.parse()?,
            None => {
                let now = crate::chat::runtime::now_ms();
                self.set_meta(LATE_SINCE, &now.to_string())?;
                now
            }
        };
        let _ = self.late_since.set(since);
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ChatEvent> {
        self.events.subscribe()
    }

    pub(crate) fn notify(&self, event: ChatEvent) {
        // Nobody listening is fine.
        let _ = self.events.send(event);
    }

    /// A panic while holding the lock rolled its transaction back, so the
    /// connection is still good.
    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Start a run of the account, ending every earlier one's right to commit.
    pub(crate) fn begin_run(&self) -> Result<i64> {
        Ok(self.conn().query_row(
            "UPDATE sync_state SET generation = generation + 1 RETURNING generation",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn checkpoint(&self) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn()
            .query_row("SELECT checkpoint FROM sync_state", [], |row| row.get(0))?)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn private(&self, space: &str, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM adapter_state WHERE space = ?1 AND key = ?2",
                [space, key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn private_all(&self, space: &str) -> Result<Vec<(String, Vec<u8>)>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare_cached("SELECT key, value FROM adapter_state WHERE space = ?1")?;
        let rows = stmt.query_map([space], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Those whose key starts with `prefix`, in order.
    pub fn private_under(&self, space: &str, prefix: &str) -> Result<Vec<(String, Vec<u8>)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT key, value FROM adapter_state
             WHERE space = ?1 AND key >= ?2 AND key < ?2 || char(1114111) ORDER BY key",
        )?;
        let rows = stmt.query_map([space, prefix], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn write_private(&self, writes: &[PrivateWrite]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        apply::private(&tx, writes)?;
        tx.commit()?;
        Ok(())
    }

    /// Take over the session that `from` signed in to, for an account whose own
    /// has ended. Doing so twice changes nothing: `name` tells sessions apart.
    pub(crate) fn adopt_session(
        &self,
        from: &ChatStore,
        name: &str,
        is_session: impl Fn(&str) -> bool,
    ) -> Result<()> {
        if self.meta(SESSION)?.as_deref() == Some(name) {
            return Ok(());
        }
        let rows = |conn: &Connection| -> Result<Vec<PrivateWrite>> {
            let mut stmt = conn.prepare("SELECT space, key, value FROM adapter_state")?;
            let rows = stmt.query_map([], |row| {
                Ok(PrivateWrite {
                    space: row.get(0)?,
                    key: row.get(1)?,
                    value: row.get(2)?,
                })
            })?;
            let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            rows.retain(|row| is_session(&row.space));
            Ok(rows)
        };
        let new = rows(&from.conn())?;
        let mut conn = self.conn();
        let mut writes = rows(&conn)?;
        writes.iter_mut().for_each(|old| old.value = None);
        writes.extend(new);
        let tx = conn.transaction()?;
        apply::private(&tx, &writes)?;
        // What failed for want of a session needn't wait any longer.
        tx.execute("UPDATE recovery_jobs SET attempts = 0, not_before = 0", [])?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![SESSION, name],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The next recovery job whose wait is over.
    pub(crate) fn next_job(&self, now: i64) -> Result<Option<RecoveryJob>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT key, payload FROM recovery_jobs WHERE not_before <= ?1
                 ORDER BY not_before, key LIMIT 1",
                [now],
                |row| {
                    Ok(RecoveryJob {
                        key: row.get(0)?,
                        payload: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// Put a job off after a failed try: a minute, doubling up to a day.
    pub(crate) fn delay_job(&self, key: &str, now: i64) -> Result<()> {
        self.conn().execute(
            "UPDATE recovery_jobs SET attempts = attempts + 1,
                    not_before = ?2 + min(60000 << min(attempts, 11), 86400000)
             WHERE key = ?1",
            params![key, now],
        )?;
        Ok(())
    }

    /// When the next recovery job is due, if one is waiting.
    pub(crate) fn next_job_at(&self) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .query_row("SELECT min(not_before) FROM recovery_jobs", [], |row| {
                row.get(0)
            })?)
    }

    /// When the next send is due, if one is waiting.
    pub(crate) fn next_send_at(&self) -> Result<Option<i64>> {
        Ok(self.conn().query_row(
            "SELECT min(not_before) FROM outbox WHERE state = 'queued'",
            [],
            |row| row.get(0),
        )?)
    }
}
