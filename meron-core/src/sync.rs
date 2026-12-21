//! Device sync capture, reconciliation, and authenticated store transports.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

mod apply;
mod commands;
mod crypto;
mod folder;
mod group;
mod invalidate;
mod log;
mod membership;
mod project;
mod records;
mod replica;
mod service;
mod settings;
mod webdav;

pub use apply::Applied;
pub use commands::dispatch_command;
pub use folder::FolderStore;
pub use group::{InvitePayload, StoreLocation};
pub use invalidate::AppliedCallback;
pub use log::{AccountDirectoryEntry, DeviceDirectory, Store};
#[cfg(test)]
pub use log::{MemoryStore, read_directories};
pub use records::{Kind, Record};
pub(crate) use replica::rule_destination_known;
pub use replica::{Choices, Replica, Scope, can_forward, deactivate};
pub use service::{
    SyncAccount, SyncChoices, SyncCommand, SyncDevice, SyncInvite, SyncReply, SyncService,
    SyncStatus, SyncTarget, TransportKind, WebDavCredentials,
};
pub use settings::{
    Platform, SettingLabel, fill_paired_settings, paired_key, paired_setting, setting_label,
};
pub use webdav::ErrorKind as SyncErrorKind;

fn silently<T>(
    conn: &Connection,
    write: impl FnOnce(&Connection) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    tx.execute("UPDATE sync_state SET applying=1", [])?;
    let value = write(&tx)?;
    tx.execute("UPDATE sync_state SET applying=0", [])?;
    tx.commit()?;
    Ok(value)
}

/// Exclude and delete an account in one transaction. Keep rules and avoid
/// publishing a tombstone even if the user later switches back to All.
pub(crate) fn remove_account_only_here(
    conn: &Connection,
    id: &str,
    directory: Vec<String>,
) -> anyhow::Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let account_directory = project::directory(&tx)?;
    let mut scope = Scope::load(&tx)?;
    let natural = project::Identities::load(&tx)?;
    if let Some(natural_id) = natural.natural(id) {
        if scope.all {
            scope.all = false;
            scope.accounts = directory
                .into_iter()
                .chain(account_directory.into_iter().map(|entry| entry.id))
                .collect();
        }
        scope.accounts.remove(natural_id);
        store_scope(&tx, &scope)?;
        replica::mark_local_removal(&tx, natural_id)?;
    }
    tx.execute("UPDATE sync_state SET applying=1", [])?;
    crate::store::delete_secret(&tx, id)?;
    crate::store::delete_account_for_sync(&tx, id)?;
    tx.execute("UPDATE sync_state SET applying=0", [])?;
    tx.commit()?;
    Ok(())
}

fn store_scope(conn: &Connection, scope: &Scope) -> anyhow::Result<()> {
    crate::store::setting_set(conn, "sync_scope", &serde_json::to_value(scope)?)
}

/// Queue a desktop password write or removal. The caller handles keychain
/// storage separately. Mobile password writes are captured by SQLite triggers.
pub fn mark_secret_change(conn: &Connection, account: &str, deleted: bool) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO sync_changes (source, row_key, deleted)
         SELECT 'account_secrets', ?1, ?2
         WHERE (SELECT applying FROM sync_state) = 0
           AND NOT EXISTS (SELECT 1 FROM accounts WHERE id = ?1 AND engine = 'local')",
        (account, deleted),
    )?;
    Ok(())
}

#[cfg(test)]
mod capture_tests;
#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod folder_tests;
#[cfg(test)]
mod settings_audit;

/// An HLC timestamp, ordered by wall time, then logical counter, then device.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Hlc {
    pub wall_ms: u64,
    pub counter: u32,
    pub device_id: String,
}

impl Hlc {
    pub fn baseline(device_id: impl Into<String>) -> Self {
        Self {
            wall_ms: 0,
            counter: 0,
            device_id: device_id.into(),
        }
    }

    /// Stamp a local edit using the caller's wall clock in milliseconds.
    pub fn tick(&mut self, now_ms: u64) {
        self.advance(now_ms, (self.wall_ms, self.counter));
    }

    /// Advance the local clock past an observed timestamp. The updated clock
    /// state still belongs to this device, including when the peer is ahead.
    pub fn receive(&mut self, now_ms: u64, received: &Self) {
        self.advance(now_ms, (received.wall_ms, received.counter));
    }

    fn advance(&mut self, now_ms: u64, received: (u64, u32)) {
        let (wall_ms, counter) = (self.wall_ms, self.counter).max(received);
        (self.wall_ms, self.counter) = if now_ms > wall_ms {
            (now_ms, 0)
        } else if let Some(next) = counter.checked_add(1) {
            (wall_ms, next)
        } else {
            (wall_ms.checked_add(1).expect("HLC exhausted"), 0)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::Hlc;

    #[test]
    fn local_ticks_are_monotonic_when_time_stalls_or_moves_backwards() {
        let mut clock = Hlc::baseline("alpha");
        clock.tick(100);
        assert_eq!((clock.wall_ms, clock.counter), (100, 0));
        let before = clock.clone();
        clock.tick(100);
        assert!(clock > before);
        clock.tick(90);
        assert_eq!((clock.wall_ms, clock.counter), (100, 2));
        clock.tick(101);
        assert_eq!((clock.wall_ms, clock.counter), (101, 0));
    }

    #[test]
    fn receiving_advances_the_local_clock_past_both_timestamps() {
        let mut local = Hlc::baseline("alpha");
        let mut peer = Hlc::baseline("beta");
        peer.tick(200);
        peer.tick(200);
        local.receive(100, &peer);
        assert_eq!((local.wall_ms, local.counter), (200, 2));
        assert!(local > peer);
        local.receive(100, &peer);
        assert_eq!((local.wall_ms, local.counter), (200, 3));
        peer.receive(200, &local);
        assert_eq!((peer.wall_ms, peer.counter), (200, 4));
        local.receive(300, &peer);
        assert_eq!((local.wall_ms, local.counter), (300, 0));
        assert_eq!(local.device_id, "alpha");
    }

    #[test]
    fn device_id_breaks_ties_and_survives_serialization() {
        let alpha = Hlc::baseline("alpha");
        let beta = Hlc::baseline("beta");
        assert!(alpha < beta);
        let json = serde_json::to_string(&beta).unwrap();
        assert_eq!(serde_json::from_str::<Hlc>(&json).unwrap(), beta);
    }

    #[test]
    fn a_full_counter_advances_the_logical_wall_time() {
        let mut clock = Hlc {
            wall_ms: 100,
            counter: u32::MAX,
            device_id: "alpha".into(),
        };
        clock.tick(100);
        assert_eq!((clock.wall_ms, clock.counter), (101, 0));
    }
}
