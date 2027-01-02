//! How many IMAP connections one account may hold.
//!
//! Providers cap them per account (Gmail at 15) or per user and address
//! (Dovecot at 10 by default), across every client the user runs. Sessions
//! and watches together stay within the lower of the two.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Sessions running commands or warm in the pool, per account.
pub const MAX_SESSIONS: usize = 5;

/// Connections held in IMAP IDLE, per account: INBOX, the opted-in folders
/// ([`crate::store::NOTIFY_LIVE_MAX`]), and what a view shows in the rest.
pub const MAX_WATCHES: usize = 5;

/// Automatic folder syncs at once, per account. With [`MAX_PREFETCHES`] this
/// leaves a session for what the user is waiting on.
const MAX_SYNCS: usize = 3;

/// Background body downloads at once, per account.
const MAX_PREFETCHES: usize = 1;

/// The longest an operation waits for a session. Past this the ones ahead are
/// stuck, and connecting anyway would only run into the provider's cap. Well
/// under the 30s the desktop bridge waits for an answer: a deletion must not
/// start after the user was told it failed.
const SESSION_WAIT: Duration = Duration::from_secs(15);

struct AccountSlots {
    sessions: Arc<Semaphore>,
    syncs: Arc<Semaphore>,
    prefetches: Arc<Semaphore>,
    watches: Arc<Semaphore>,
}

#[derive(Default)]
pub struct ConnectionSlots(std::sync::Mutex<HashMap<String, AccountSlots>>);

impl ConnectionSlots {
    fn of(&self, account: &str, pick: fn(&AccountSlots) -> &Arc<Semaphore>) -> Arc<Semaphore> {
        let mut accounts = self.0.lock().unwrap();
        let slots = accounts
            .entry(account.to_string())
            .or_insert_with(|| AccountSlots {
                sessions: Arc::new(Semaphore::new(MAX_SESSIONS)),
                syncs: Arc::new(Semaphore::new(MAX_SYNCS)),
                prefetches: Arc::new(Semaphore::new(MAX_PREFETCHES)),
                watches: Arc::new(Semaphore::new(MAX_WATCHES)),
            });
        pick(slots).clone()
    }

    /// The right to use one session. Hold it until the session is back in the
    /// pool or dropped: a new connection is only made when the pool is empty,
    /// so pooled sessions never come on top of [`MAX_SESSIONS`].
    pub(super) async fn session(&self, account: &str) -> anyhow::Result<OwnedSemaphorePermit> {
        let slots = self.of(account, |slots| &slots.sessions);
        tokio::time::timeout(SESSION_WAIT, slots.acquire_owned())
            .await
            .map_err(|_| anyhow::anyhow!("timed out waiting for a free IMAP connection"))?
            .map_err(Into::into)
    }

    /// Queue an automatic sync. Taken before its time budget starts, so a long
    /// queue is not reported as a slow server.
    pub(super) async fn sync(&self, account: &str) -> anyhow::Result<OwnedSemaphorePermit> {
        let slots = self.of(account, |slots| &slots.syncs);
        Ok(slots.acquire_owned().await?)
    }

    /// The right to hold one IDLE connection, for as long as it is open. Who
    /// gets to watch is decided before this; it makes a new watch wait for the
    /// connection of one that was stopped but is still finishing a sync.
    pub async fn watch(&self, account: &str) -> anyhow::Result<OwnedSemaphorePermit> {
        let slots = self.of(account, |slots| &slots.watches);
        Ok(slots.acquire_owned().await?)
    }

    /// Queue a background download, before its time budget starts.
    pub(super) async fn prefetch(&self, account: &str) -> anyhow::Result<OwnedSemaphorePermit> {
        let slots = self.of(account, |slots| &slots.prefetches);
        Ok(slots.acquire_owned().await?)
    }
}
