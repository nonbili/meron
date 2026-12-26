//! Mail older than what a sync keeps. A sync reads a folder's newest messages
//! only; the rest is read here, a page at a time, as a list is scrolled to its
//! end.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::Engine;
use super::sync::{MessageSyncGuard, fetch_headers_isolating_until, with_stored_flags};
use crate::{imap, store};

/// A folder whose server listing hasn't been read this run is offered as
/// having more once it holds this much: the fewest a sync asks for.
const LIKELY_MORE: u32 = 50;

/// How long a listing serves: all of a large folder is much to ask for with
/// every page. What has gone from the server since is only not found.
const LISTING_AGE: Duration = Duration::from_secs(5 * 60);

/// What is known of the mail a folder has on the server and not here.
#[derive(Default)]
pub struct OlderMail {
    /// The UIDVALIDITY the rest was read under: UIDs mean other mail in another.
    validity: u32,
    /// By the cursor a page was asked for with: the messages read from the
    /// server for it that belong above it. A merged list asks for the page
    /// again when it couldn't show all of it at once.
    above: HashMap<(i64, u32), Above>,
    /// Whether there is any, by the last listing read. `None` before the first.
    more: Option<bool>,
    /// The last listing read, for the pages that soon follow.
    listing: Option<(Instant, Arc<HashSet<u32>>)>,
    /// Asked for without anything arriving that could be stored.
    unreadable: HashSet<u32>,
}

/// The `rows` belonging above a cursor, which follow the first `forgotten`.
#[derive(Default)]
struct Above {
    forgotten: usize,
    rows: Vec<(i64, u32)>,
}

impl OlderMail {
    /// Forgets what was read of a folder the server has since replaced.
    fn under(&mut self, validity: u32) -> &mut Self {
        if self.validity != validity {
            *self = Self {
                validity,
                ..Self::default()
            };
        }
        self
    }
}

impl OlderMail {
    fn recent_listing(&self) -> Option<(u32, Arc<HashSet<u32>>)> {
        let (read, server) = self.listing.as_ref()?;
        (read.elapsed() < LISTING_AGE).then(|| (self.validity, server.clone()))
    }

    /// Keeps `server`, whose age counts from when it was first read.
    fn keep_listing(&mut self, server: Option<Arc<HashSet<u32>>>) {
        self.listing = server.map(|server| match self.listing.take() {
            Some((read, kept)) if Arc::ptr_eq(&kept, &server) => (read, kept),
            _ => (Instant::now(), server),
        });
    }

    fn above_after(&self, cursor: (i64, u32), shown: usize) -> Vec<(i64, u32)> {
        self.above
            .get(&cursor)
            .and_then(|above| above.rows.get(shown.saturating_sub(above.forgotten)..))
            .map(<[_]>::to_vec)
            .unwrap_or_default()
    }

    fn above_total(&self, cursor: (i64, u32)) -> usize {
        self.above
            .get(&cursor)
            .map_or(0, |above| above.forgotten.saturating_add(above.rows.len()))
    }

    fn add_above(&mut self, cursor: (i64, u32), shown: usize, read: Vec<(i64, u32)>) {
        let above = self.above.entry(cursor).or_default();
        if above.forgotten.saturating_add(above.rows.len()) < shown {
            *above = Above {
                forgotten: shown,
                rows: Vec::new(),
            };
        }
        above.rows.extend(read);
    }
}

/// What of `server` is neither `known` nor given up on, below `until`: from
/// there on it has arrived since the last sync, which has to see it first to
/// notify of it and run rules on it.
fn missing<'a>(
    server: &'a HashSet<u32>,
    known: &'a HashSet<u32>,
    unreadable: &'a HashSet<u32>,
    until: u32,
) -> impl Iterator<Item = u32> + 'a {
    server
        .iter()
        .copied()
        .filter(move |uid| *uid < until && !known.contains(uid) && !unreadable.contains(uid))
}

/// The newest `limit` of what is [`missing`], and whether there is more.
fn next_older(
    server: &HashSet<u32>,
    known: &HashSet<u32>,
    unreadable: &HashSet<u32>,
    until: u32,
    limit: usize,
) -> (Vec<u32>, bool) {
    let mut missing: Vec<u32> = missing(server, known, unreadable, until).collect();
    missing.sort_unstable_by_key(|uid| std::cmp::Reverse(*uid));
    let more = missing.len() > limit;
    missing.truncate(limit);
    (missing, more)
}

impl Engine {
    /// Note what a listing of all of `folder` on the server says about the
    /// mail not stored here. `until` is the UIDNEXT it was synced up to.
    pub(super) fn note_server_uids(
        &self,
        db: &rusqlite::Connection,
        account: &str,
        folder: &str,
        validity: u32,
        until: u32,
        server: &HashSet<u32>,
    ) -> anyhow::Result<()> {
        let known = store::known_uids(db, account, folder)?;
        let mut older = self.older_mail.lock().unwrap();
        let state = older
            .entry((account.to_string(), folder.to_string()))
            .or_default()
            .under(validity);
        state.listing = None;
        state.more = Some(
            missing(server, &known, &state.unreadable, until)
                .next()
                .is_some(),
        );
        Ok(())
    }

    /// Whether `folder` may have mail on the server that is not stored here.
    pub fn may_have_older(
        &self,
        db: &rusqlite::Connection,
        account: &str,
        folder: &str,
    ) -> anyhow::Result<bool> {
        let validity = store::get_folder_state(db, account, folder)?.map(|(known, _)| known);
        let noted = self
            .older_mail
            .lock()
            .unwrap()
            .get(&(account.to_string(), folder.to_string()))
            .filter(|state| Some(state.validity) == validity)
            .and_then(|state| state.more);
        match noted {
            Some(more) => Ok(more),
            None => Ok(store::known_uids(db, account, folder)?.len() >= LIKELY_MORE as usize),
        }
    }
}

impl Engine {
    /// Whether the last listing read had more than was asked for.
    pub fn has_more_older(&self, account: &str, folder: &str) -> bool {
        self.older_mail
            .lock()
            .unwrap()
            .get(&(account.to_string(), folder.to_string()))
            .is_some_and(|state| state.more == Some(true))
    }

    /// What was read for the page at `cursor` and belongs above it, but for the
    /// first `shown`.
    pub fn read_above(
        &self,
        account: &str,
        folder: &str,
        cursor: (i64, u32),
        shown: usize,
    ) -> Vec<(i64, u32)> {
        self.older_mail
            .lock()
            .unwrap()
            .get(&(account.to_string(), folder.to_string()))
            .map(|state| state.above_after(cursor, shown))
            .unwrap_or_default()
    }

    /// How many of those there are by now: a list newly read down to `cursor`
    /// has them all, while another may still hold some back.
    pub fn above_total(&self, account: &str, folder: &str, cursor: (i64, u32)) -> usize {
        self.older_mail
            .lock()
            .unwrap()
            .get(&(account.to_string(), folder.to_string()))
            .map(|state| state.above_total(cursor))
            .unwrap_or_default()
    }

    /// Adds `read` to it, after the first `shown` at least: those may be
    /// forgotten since, but the cursors in use count them.
    pub fn note_above(
        &self,
        account: &str,
        folder: &str,
        cursor: (i64, u32),
        shown: usize,
        read: Vec<(i64, u32)>,
    ) {
        if read.is_empty() {
            return;
        }
        self.older_mail
            .lock()
            .unwrap()
            .entry((account.to_string(), folder.to_string()))
            .or_default()
            .add_above(cursor, shown, read);
    }
}

/// Read the next `limit` messages of `folder` not stored yet, newest first,
/// and store them. Answers with the date and UID of each that was, or None if
/// the server has replaced the folder: only a sync can read it from there.
pub async fn fetch_older(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    limit: u32,
) -> anyhow::Result<Option<Vec<(i64, u32)>>> {
    // Mail removed here while this reads the server must not come back.
    let guard = MessageSyncGuard::begin(engine)?;
    let flag_snapshot = engine.local_flag_writes.snapshot();
    let key = (account.to_string(), folder.to_string());
    let listed = engine
        .older_mail
        .lock()
        .unwrap()
        .get(&key)
        .and_then(OlderMail::recent_listing);
    let (validity, server) = engine
        .with_read_session(account, |session| {
            let folder = folder.to_string();
            let listed = listed.clone();
            Box::pin(async move {
                let validity = imap::folder_uidvalidity(session, &folder).await?;
                let server = match listed {
                    Some((known, server)) if known == validity => server,
                    _ => Arc::new(imap::list_all_uids(session, &folder).await?),
                };
                anyhow::Ok((validity, server))
            })
        })
        .await?;
    let picking = (engine.clone(), key.clone());
    let picked = tokio::task::spawn_blocking(move || {
        let (engine, key) = picking;
        let (until, known) = {
            let db = crate::log::timed_db_lock(&engine.db, "fetch_older.known");
            let until = match store::get_folder_state(&db, &key.0, &key.1)? {
                Some((known, uid_next)) if known == validity => uid_next,
                _ => return anyhow::Ok(None),
            };
            (until, store::known_uids(&db, &key.0, &key.1)?)
        };
        // Some servers report none.
        let until = if until == 0 { u32::MAX } else { until };
        let unreadable = {
            let mut older = engine.older_mail.lock().unwrap();
            let state = older.entry(key.clone()).or_default().under(validity);
            state.unreadable.clone()
        };
        let picked = next_older(&server, &known, &unreadable, until, limit as usize);
        // Kept only while there is more to read.
        let mut older = engine.older_mail.lock().unwrap();
        let state = older.entry(key).or_default().under(validity);
        state.keep_listing(picked.1.then_some(server));
        Ok(Some(picked))
    })
    .await??;
    let Some((uids, more)) = picked else {
        return Ok(None);
    };
    let read = fetch_headers_isolating_until(engine, account, folder, uids.clone(), None).await?;
    // Replaced since the UIDs were listed, those read may be of other mail.
    if !uids.is_empty() {
        let now = engine
            .with_read_session(account, |session| {
                let folder = folder.to_string();
                Box::pin(async move { imap::folder_uidvalidity(session, &folder).await })
            })
            .await?;
        if now != validity {
            return Ok(None);
        }
    }
    let engine = engine.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let (account, folder) = (key.0.as_str(), key.1.as_str());
        let db = crate::log::timed_db_lock(&engine.db, "fetch_older.persist");
        if store::get_folder_state(&db, account, folder)?.map(|(known, _)| known) != Some(validity)
        {
            return anyhow::Ok(None);
        }
        let changed_here = engine
            .local_flag_writes
            .since(account, folder, flag_snapshot);
        let headers = with_stored_flags(&db, account, folder, &read.headers, &changed_here)?;
        store::upsert_messages(&db, account, folder, &headers)?;
        let stored: HashSet<u32> = headers.iter().map(|header| header.uid).collect();
        let mut older = engine.older_mail.lock().unwrap();
        let state = older.entry(key.clone()).or_default().under(validity);
        // Those it didn't get to can still be asked for again.
        let unread: HashSet<u32> = read.unread.into_iter().collect();
        state.unreadable.extend(
            uids.into_iter()
                .filter(|uid| !stored.contains(uid) && !unread.contains(uid)),
        );
        state.more = Some(more || !unread.is_empty());
        Ok(Some(
            headers
                .iter()
                .map(|header| (header.date, header.uid))
                .collect(),
        ))
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_mail_not_stored_comes_next() {
        let server: HashSet<u32> = (1..=100).collect();
        let known: HashSet<u32> = (51..=100).filter(|uid| *uid != 70).collect();
        let unreadable = HashSet::from([50]);
        // A gap in what is stored is filled as well.
        assert_eq!(
            next_older(&server, &known, &unreadable, u32::MAX, 3),
            (vec![70, 49, 48], true)
        );
        assert_eq!(
            next_older(&server, &known, &unreadable, u32::MAX, 50).1,
            false
        );
        assert_eq!(
            next_older(&server, &server, &unreadable, u32::MAX, 3),
            (vec![], false)
        );
    }

    #[test]
    fn mail_no_sync_has_seen_yet_is_left_to_it() {
        let server: HashSet<u32> = (1..=12).collect();
        let known: HashSet<u32> = (5..=10).collect();
        assert_eq!(
            next_older(&server, &known, &HashSet::new(), 11, 2),
            (vec![4, 3], true)
        );
    }

    #[test]
    fn a_replaced_folder_starts_afresh() {
        let mut state = OlderMail {
            validity: 1,
            more: Some(false),
            unreadable: HashSet::from([7]),
            ..Default::default()
        };
        assert_eq!(state.under(1).more, Some(false));
        let state = state.under(2);
        assert_eq!((state.more, state.unreadable.len()), (None, 0));
    }

    #[test]
    fn a_listing_serves_the_next_pages_of_the_same_folder() {
        let mut state = OlderMail::default();
        state.under(1);
        let server = Arc::new(HashSet::from([1, 2]));
        state.keep_listing(Some(server.clone()));
        let read = state.listing.as_ref().unwrap().0;
        state.keep_listing(Some(server.clone()));
        assert_eq!(state.listing.as_ref().unwrap().0, read);
        assert_eq!(state.recent_listing(), Some((1, server)));
        assert_eq!(state.under(2).recent_listing(), None);
    }

    #[test]
    fn mail_from_above_the_cursor_is_shown_once_but_can_be_asked_for_again() {
        let mut state = OlderMail::default();
        let cursor = (100, 7);
        state.add_above(cursor, 0, vec![(300, 5), (200, 4)]);
        assert_eq!(state.above_after(cursor, 0).len(), 2);
        assert_eq!(state.above_after(cursor, 0).len(), 2);
        assert!(state.above_after(cursor, 2).is_empty());
        state.add_above(cursor, 2, vec![(150, 3)]);
        assert_eq!(state.above_after(cursor, 2), vec![(150, 3)]);
        // A list read anew has all three, one that held some back asks on.
        assert_eq!(state.above_total(cursor), 3);
        assert!(state.above_after(cursor, 3).is_empty());
        assert_eq!(state.above_after(cursor, 1).len(), 2);
        // Forgotten by a restart, those shown still count.
        let mut state = OlderMail::default();
        state.add_above(cursor, usize::MAX, vec![(150, 3)]);
        assert_eq!(state.above_after(cursor, usize::MAX), vec![(150, 3)]);
    }
}
