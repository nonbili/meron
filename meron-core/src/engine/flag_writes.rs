//! Flag changes the user made on this device, so a sync that read the server
//! before one of them landed does not write the old flags back.
//!
//! A sync reads \Seen and \Flagged from the server, then stores what it read.
//! A "mark read" sent while that read is on the wire reaches the server after
//! it, so the sync's copy is older than the change, yet would be stored last.
//! Each change gets a sequence number; a sync notes the number before it reads
//! the server and keeps the stored flags of any message changed since. The
//! next sync reads the server after the change and stores it as usual.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Longer than any sync's server read takes. A change older than this cannot
/// be newer than what a running sync read.
const REMEMBER_FOR: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub struct LocalFlagWrites {
    seq: AtomicU64,
    /// (account, folder, uid) -> the sequence number of its latest change.
    writes: Mutex<HashMap<(String, String, u32), (u64, Instant)>>,
}

impl LocalFlagWrites {
    /// Taken by a sync before it reads flags from the server.
    pub fn snapshot(&self) -> u64 {
        self.seq.load(Ordering::SeqCst)
    }

    /// Records a change to these messages' flags, before it is sent.
    pub fn note(&self, account: &str, folder: &str, uids: &[u32]) {
        if uids.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut writes = self.writes.lock().unwrap();
        // Under the lock, so a later note never stores the lower number.
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        writes.retain(|_, (_, at)| now.duration_since(*at) < REMEMBER_FOR);
        for uid in uids {
            writes.insert((account.to_string(), folder.to_string(), *uid), (seq, now));
        }
    }

    /// Notes a change to these messages' flags now, and again when the result
    /// is dropped, once the server write is over: a sync that starts while it
    /// is on the wire may read the server before it lands.
    pub fn writing<'a>(
        &'a self,
        account: &'a str,
        folder: &'a str,
        uids: &'a [u32],
    ) -> Writing<'a> {
        self.note(account, folder, uids);
        Writing {
            writes: self,
            account,
            folder,
            uids,
        }
    }

    /// The messages in `folder` changed here after `snapshot` was taken.
    pub fn since(&self, account: &str, folder: &str, snapshot: u64) -> HashSet<u32> {
        self.writes
            .lock()
            .unwrap()
            .iter()
            .filter(|((a, f, _), (seq, _))| a == account && f == folder && *seq > snapshot)
            .map(|((_, _, uid), _)| *uid)
            .collect()
    }
}

/// A flag write on its way to the server; see [`LocalFlagWrites::writing`].
pub struct Writing<'a> {
    writes: &'a LocalFlagWrites,
    account: &'a str,
    folder: &'a str,
    uids: &'a [u32],
}

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        self.writes.note(self.account, self.folder, self.uids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_only_changes_after_the_snapshot_in_that_folder() {
        let writes = LocalFlagWrites::default();
        writes.note("a", "INBOX", &[1]);
        let snapshot = writes.snapshot();
        assert!(writes.since("a", "INBOX", snapshot).is_empty());

        writes.note("a", "INBOX", &[2, 3]);
        writes.note("a", "Sent", &[4]);
        writes.note("b", "INBOX", &[5]);
        assert_eq!(writes.since("a", "INBOX", snapshot), HashSet::from([2, 3]));
        assert_eq!(writes.since("a", "Sent", snapshot), HashSet::from([4]));
    }

    #[test]
    fn a_sync_that_starts_during_a_write_sees_it() {
        let writes = LocalFlagWrites::default();
        let writing = writes.writing("a", "INBOX", &[1]);
        let snapshot = writes.snapshot();
        drop(writing);
        assert_eq!(writes.since("a", "INBOX", snapshot), HashSet::from([1]));
    }

    #[test]
    fn a_later_change_to_the_same_message_moves_it_past_a_newer_snapshot() {
        let writes = LocalFlagWrites::default();
        writes.note("a", "INBOX", &[1]);
        let snapshot = writes.snapshot();
        writes.note("a", "INBOX", &[1]);
        assert_eq!(writes.since("a", "INBOX", snapshot), HashSet::from([1]));
    }
}
