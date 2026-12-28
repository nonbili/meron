//! Folder and message sync against the server, including companion folders.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::{imap, store};

use super::*;

/// Reconnect to IMAP, list folders, and refresh the store.
pub async fn sync_folders(
    engine: &Arc<Engine>,
    account: &str,
) -> anyhow::Result<Vec<imap::Folder>> {
    // Before the LIST goes out: only these may be forgotten for missing from it.
    let known_before = store::folder_names(&engine.db.lock().unwrap(), account)?;
    let folders = engine
        .with_read_session(account, |session| {
            Box::pin(async move { imap::list_folders(session).await })
        })
        .await?;
    crate::mlog!(
        crate::log::Level::Debug,
        "mail.sync",
        "folders account={account}: {} listed [{}]",
        folders.len(),
        folders
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let db = engine.db.lock().unwrap();
    store::upsert_folders(&db, account, &folders)?;
    let pruned = store::prune_unlisted_folders(&db, account, &known_before, &folders)?;
    if !pruned.is_empty() {
        crate::mlog!(
            crate::log::Level::Info,
            "mail.sync",
            "folders account={account}: forgot {} no longer listed",
            pruned.len()
        );
    }
    Ok(folders)
}

/// Update every physical copy selected by a star action. Commit each mailbox to
/// the cache only after its server write succeeds, including on partial failure.
pub async fn mark_starred_copies(
    engine: &Engine,
    account: &str,
    targets: &std::collections::BTreeMap<String, Vec<u32>>,
    starred: bool,
) -> anyhow::Result<()> {
    for (folder, uids) in targets {
        let _noted = engine.local_flag_writes.writing(account, folder, uids);
        engine
            .with_flag_write_session(
                account,
                |session| {
                    let folder = folder.clone();
                    Box::pin(async move { imap::prepare_flag_update(session, &folder).await })
                },
                |session| {
                    let uids = uids.clone();
                    Box::pin(async move { imap::store_starred(session, &uids, starred).await })
                },
            )
            .await?;
        let db = engine.db.lock().unwrap();
        for uid in uids {
            store::update_message_starred(&db, account, folder, *uid, starred)?;
        }
    }
    Ok(())
}

/// Bring the server up to date with pending tag changes. Each write commits on
/// its own, so a failure leaves only that write pending for the next try.
pub async fn push_pending_tags(engine: &Engine, account: &str) -> anyhow::Result<()> {
    let turn = engine
        .tag_pushes
        .lock()
        .unwrap()
        .entry(account.to_string())
        .or_default()
        .clone();
    let _turn = turn.lock().await;

    let refused_key = |folder: &str, tag: &str| format!("{account}\n{folder}\n{tag}");
    let pushes = {
        let db = engine.db.lock().unwrap();
        if store::account_paused(&db, account)? {
            return Ok(());
        }
        store::pending_tag_pushes(&db, account)?
    };
    let mut refused = std::collections::HashSet::new();
    for push in &pushes {
        let key = refused_key(&push.folder, &push.tag);
        if push.add && engine.refused_tags.lock().unwrap().contains(&key) {
            refused.insert((push.folder.clone(), push.tag.clone()));
            continue;
        }
        let writable = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stored = engine
            .with_flag_write_session(
                account,
                |session| {
                    let writable = writable.clone();
                    let push = push.clone();
                    Box::pin(async move {
                        let can =
                            imap::prepare_tag_update(session, &push.folder, &push.tag).await?;
                        writable.store(can, std::sync::atomic::Ordering::Relaxed);
                        anyhow::Ok(())
                    })
                },
                |session| {
                    let writable = writable.load(std::sync::atomic::Ordering::Relaxed);
                    let push = push.clone();
                    Box::pin(async move {
                        // Only a new keyword can be refused. Taking one away is
                        // always asked for: it may be there either way.
                        if push.add && !writable {
                            return anyhow::Ok(false);
                        }
                        imap::store_tag(session, &push.uids, &push.tag, push.add).await?;
                        anyhow::Ok(true)
                    })
                },
            )
            .await;
        match stored {
            Ok(true) => store::record_tag_push(&engine.db.lock().unwrap(), account, push)?,
            Ok(false) => {
                engine.refused_tags.lock().unwrap().insert(key);
                refused.insert((push.folder.clone(), push.tag.clone()));
            }
            Err(err) => {
                crate::mlog!(
                    crate::log::Level::Warn,
                    "mail.tags",
                    "account={account} folder={}: tag push deferred: {err:#}",
                    push.folder
                );
            }
        }
    }
    store::settle_pending_tags(&engine.db.lock().unwrap(), account, &refused)
}

/// [`push_pending_tags`] without waiting for it: a tag is already saved locally,
/// and a slow or absent server must not hold up the action or the sync that
/// asked. Whatever fails stays pending for the next sync to retry.
pub fn spawn_tag_push(engine: &Arc<Engine>, account: &str) {
    let engine = engine.clone();
    let account = account.to_string();
    tokio::spawn(async move {
        if let Err(err) = push_pending_tags(&engine, &account).await {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.tags",
                "account={account}: tag push failed: {err:#}"
            );
        }
    });
}

/// Where [`delete_to_trash`] moved messages, and the Trash folder's UIDNEXT
/// from just before the move (see [`refresh_moved_copies`]).
pub struct Trashed {
    pub folder: String,
    pub uid_next_before: Option<u32>,
}

/// Delete messages on the server. Returns `None` for a permanent expunge
/// (Drafts, or items already in Trash), or `Some` when moved to Trash. Where
/// the user may not delete for good, Trash is refused and Drafts, which may
/// hold others' mail, goes to Trash.
pub async fn delete_to_trash(
    engine: &Engine,
    account: &str,
    folder: &str,
    uids: &[u32],
) -> anyhow::Result<Option<Trashed>> {
    let for_good = engine.deletes_for_good(account);
    engine
        .with_write_session(account, |session| {
            let folder = folder.to_string();
            let uids = uids.to_vec();
            Box::pin(async move {
                let drafts = imap::find_drafts_folder(session).await?;
                if for_good && drafts.as_deref() == Some(folder.as_str()) {
                    imap::expunge_uids(session, &folder, &uids).await?;
                    return anyhow::Ok(None);
                }
                let trash = imap::find_trash_folder(session)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("Trash folder not found for this account"))?;
                if trash == folder {
                    anyhow::ensure!(
                        for_good,
                        "Only the owner of this shared mailbox can delete mail for good"
                    );
                    imap::expunge_uids(session, &folder, &uids).await?;
                    return anyhow::Ok(None);
                }
                let uid_next_before = imap::move_to_folder(session, &folder, &trash, &uids).await?;
                anyhow::Ok(Some(Trashed {
                    folder: trash,
                    uid_next_before,
                }))
            })
        })
        .await
}

/// The target folder's recent window, re-read after a move into it, and the
/// UIDs of the copies that move created there.
pub struct MovedCopies {
    /// `None` when the re-read failed; the move itself still stands.
    pub batch: Option<imap::RecentBatch>,
    pub uids: Vec<u32>,
    _snapshot_guard: Option<MessageSyncGuard>,
}

impl MovedCopies {
    /// Cache the re-read target window, if there is one.
    pub fn store(
        &self,
        conn: &rusqlite::Connection,
        account: &str,
        target: &str,
    ) -> anyhow::Result<()> {
        let Some(batch) = &self.batch else {
            return Ok(());
        };
        // A move always makes copies: none found means they are unknown.
        let own = (!self.uids.is_empty()).then_some(self.uids.as_slice());
        store_refreshed_window(conn, account, target, batch, own)
    }

    /// Record a finished move of `uids` from `source` in the cache: the
    /// re-read target window, and the source rows gone. The copies have new
    /// UIDs, so the source rows are dropped rather than relabeled: in `target`
    /// a source UID names another message, or nothing.
    pub fn settle(
        &self,
        conn: &rusqlite::Connection,
        account: &str,
        source: &str,
        target: &str,
        uids: &[u32],
    ) -> anyhow::Result<()> {
        self.store(conn, account, target)?;
        store::delete_messages_by_uid(conn, account, source, uids)?;
        Ok(())
    }
}

/// Cache `folder`'s window, re-read after a write that put mail there from
/// elsewhere in `account`. Mail in it that has arrived since the folder's last
/// sync is left out, with UIDNEXT short of it, for that folder's own sync:
/// storing it here would have it observed before the sync that runs its rules
/// and announces it. So does mail the window stopped short of.
///
/// `own` is the write's copies, `None` when they are unknown. Then only mail
/// the account has never seen under a lasting identity (a Gmail ID or a
/// Message-ID) is left out: a copy of mail without one looks new here, and
/// must not set off rules or a notification about the user's own move.
pub fn store_refreshed_window(
    conn: &rusqlite::Connection,
    account: &str,
    folder: &str,
    batch: &imap::RecentBatch,
    own: Option<&[u32]>,
) -> anyhow::Result<()> {
    store::ensure_folder(conn, account, folder)?;
    // Sent mail's rules take everything past UIDNEXT, seen or not (see
    // `store::new_sent_uids`): left out, a copy would be taken for sent mail.
    let state = store::get_folder_state(conn, account, folder)?
        .filter(|(validity, _)| *validity == batch.uidvalidity)
        .filter(|_| !store::folder_role(conn, account, folder).is_ok_and(|role| role == "sent"));
    let Some((validity, before)) = state else {
        store::upsert_messages(conn, account, folder, &batch.messages)?;
        return store::set_folder_state(conn, account, folder, batch.uidvalidity, batch.uid_next);
    };
    // Past UIDNEXT too: see the same bound in [`sync_messages_with_policy`].
    let after = batch
        .messages
        .iter()
        .map(|message| message.uid.saturating_add(1))
        .fold(batch.uid_next, u32::max);
    let identity = |message: &imap::MessageHeader| {
        (
            message.gmail_msg_id,
            message.message_id.trim().to_lowercase(),
        )
    };
    let first_seen =
        store::first_seen_messages(conn, account, folder, before, after, &batch.messages)?;
    // Every message sharing a new identity, not just the one standing for it:
    // storing another would have that identity observed, and none of them new.
    let new_identities: std::collections::HashSet<_> = first_seen
        .iter()
        .filter(|message| message.gmail_msg_id.is_some() || !message.message_id.trim().is_empty())
        .map(identity)
        .collect();
    let arrived: Vec<u32> = batch
        .messages
        .iter()
        .filter(|message| (before..after).contains(&message.uid))
        .filter(|message| match own {
            Some(own) => !own.contains(&message.uid),
            None => true,
        })
        .filter(|message| {
            new_identities.contains(&identity(message))
                || (own.is_some() && first_seen.iter().any(|seen| seen.uid == message.uid))
        })
        .map(|message| message.uid)
        .collect();
    let kept: Vec<imap::MessageHeader> = batch
        .messages
        .iter()
        .filter(|message| !arrived.contains(&message.uid))
        .cloned()
        .collect();
    store::upsert_messages(conn, account, folder, &kept)?;
    // A window starting past what the folder's own sync has read may have stopped
    // short of mail in between: that sync still has to find it as new. Not
    // judged by its size, as it can lack messages that couldn't be parsed; when
    // nothing was missed, that sync just moves on.
    let stopped_short = batch.messages.iter().all(|message| message.uid > before);
    let uid_next = if stopped_short {
        before
    } else {
        arrived.iter().copied().min().unwrap_or(after).max(before)
    };
    store::set_folder_state(conn, account, folder, validity, uid_next)
}

/// Move `uids` to `target` on the server and cache where they went. Not into
/// Drafts for a user who may not delete the account's mail for good: a draft
/// is, when it is sent, saved again or discarded.
pub async fn move_within_account(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    target: &str,
    uids: &[u32],
) -> anyhow::Result<MovedCopies> {
    let cached_ids = store::cached_message_ids(&engine.db.lock().unwrap(), account, folder, uids)?;
    let moved_ids = moved_message_ids(engine, account, folder, uids, cached_ids).await;
    let for_good = engine.deletes_for_good(account);
    let uid_next_before = engine
        .with_write_session(account, |session| {
            let folder = folder.to_string();
            let target = target.to_string();
            let uids = uids.to_vec();
            Box::pin(async move {
                if !for_good {
                    let drafts = imap::find_drafts_folder(session).await?;
                    anyhow::ensure!(
                        drafts.as_deref() != Some(target.as_str()),
                        "Only the owner of this shared mailbox can move mail to Drafts"
                    );
                }
                imap::move_to_folder(session, &folder, &target, &uids).await
            })
        })
        .await?;
    let copies = refresh_moved_copies(
        engine,
        account,
        target,
        uids.len(),
        uid_next_before,
        moved_ids.as_deref(),
    )
    .await;
    let db = engine.db.lock().unwrap();
    copies.settle(&db, account, folder, target, uids)?;
    drop(db);
    Ok(copies)
}

/// The lowercased Message-ID of each message about to be moved, `""` for one
/// without, so [`refresh_moved_copies`] can tell its copies from other mail in
/// the target. `cached` comes from `store::cached_message_ids`; what the cache
/// lacks is read from the server. `None` when a message can't be described
/// there either — then no copies are picked.
///
/// Read-only, on its own session, and run before the move: best-effort, since
/// failing here costs only the exact undo, never the move.
pub async fn moved_message_ids(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    uids: &[u32],
    cached: Vec<Option<String>>,
) -> Option<Vec<String>> {
    let missing: Vec<u32> = uids
        .iter()
        .zip(&cached)
        .filter(|(_, id)| id.is_none())
        .map(|(uid, _)| *uid)
        .collect();
    let fetched: HashMap<u32, String> = if missing.is_empty() {
        HashMap::new()
    } else {
        match fetch_headers_isolating_unparseable(engine, account, folder, missing).await {
            Ok((headers, _)) => headers
                .into_iter()
                .map(|header| (header.uid, header.message_id.trim().to_lowercase()))
                .collect(),
            Err(err) => {
                crate::mlog!(
                    crate::log::Level::Warn,
                    "mail.sync",
                    "account={account} folder={folder}: reading messages before move failed: {err:#}"
                );
                return None;
            }
        }
    };
    uids.iter()
        .zip(cached)
        .map(|(uid, id)| id.or_else(|| fetched.get(uid).cloned()))
        .collect()
}

/// The UIDs of the copies a move created, among the target's messages at or
/// above its pre-move UIDNEXT (`arrivals`). `moved` holds the lowercased
/// Message-ID of each moved message, `""` for one without.
///
/// Arrivals whose Message-ID the move didn't carry are other mail delivered
/// meanwhile, and are passed over. Each Message-ID the move did carry — the
/// empty one included — must account for exactly as many arrivals as moved
/// messages: fewer means a copy is missing, more means a concurrent delivery
/// is indistinguishable from it. Either way the answer would be wrong, so none
/// is given, and no Undo is offered.
pub(super) fn moved_copy_uids(arrivals: &[imap::MessageHeader], moved: &[String]) -> Vec<u32> {
    let mut expected: HashMap<&str, usize> = HashMap::new();
    for id in moved {
        *expected.entry(id.as_str()).or_default() += 1;
    }
    let mut found: HashMap<&str, Vec<u32>> = HashMap::new();
    for arrival in arrivals {
        let id = arrival.message_id.trim().to_lowercase();
        if let Some((&key, _)) = expected.get_key_value(id.as_str()) {
            found.entry(key).or_default().push(arrival.uid);
        }
    }
    let mut uids = Vec::with_capacity(moved.len());
    for (id, count) in expected {
        match found.remove(id) {
            Some(copies) if copies.len() == count => uids.extend(copies),
            _ => return Vec::new(),
        }
    }
    uids.sort_unstable();
    uids
}

/// Re-read `target` after moving `count` messages into it, and pick out the
/// copies the move created (see [`moved_copy_uids`]): every message at or
/// above the target's UIDNEXT from before the move is read, not just the
/// recent window, so a large move can't lose its earliest copies. Undo moves
/// exactly these back, rather than resolving the thread key in the target —
/// which would also take older mail of the same conversation, and finds
/// nothing for a `uid:` key, as UIDs change on a move.
///
/// `moved` is `None` when the moved messages couldn't all be described, and
/// then no copies are picked, as when the pre-move UIDNEXT is unknown.
///
/// Read-only and best-effort, on its own sessions: the MOVE has landed and
/// must not be retried or reported failed because a re-read went wrong.
pub async fn refresh_moved_copies(
    engine: &Arc<Engine>,
    account: &str,
    target: &str,
    count: usize,
    uid_next_before: Option<u32>,
    moved: Option<&[String]>,
) -> MovedCopies {
    let guard = match MessageSyncGuard::begin(engine) {
        Ok(guard) => guard,
        Err(err) => {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.sync",
                "cannot guard moved-copy refresh: {err:#}"
            );
            return MovedCopies {
                batch: None,
                uids: Vec::new(),
                _snapshot_guard: None,
            };
        }
    };
    let batch = match fetch_recent_resilient(engine, account, target, 50.max(count as u32)).await {
        Ok(batch) => Some(batch),
        Err(err) => {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.sync",
                "account={account} folder={target}: refresh after move failed: {err:#}"
            );
            None
        }
    };
    let uids = match (uid_next_before.filter(|uid_next| *uid_next > 0), moved) {
        (Some(floor), Some(moved)) => match moved_arrivals(engine, account, target, floor).await {
            Ok(arrivals) => moved_copy_uids(&arrivals, moved),
            Err(err) => {
                crate::mlog!(
                    crate::log::Level::Warn,
                    "mail.sync",
                    "account={account} folder={target}: locating moved copies failed: {err:#}"
                );
                Vec::new()
            }
        },
        _ => Vec::new(),
    };
    MovedCopies {
        batch,
        uids,
        _snapshot_guard: Some(guard),
    }
}

/// Every message in `target` at or above `floor`. Fails rather than return a
/// partial set, which [`moved_copy_uids`] would take for a missing copy.
async fn moved_arrivals(
    engine: &Arc<Engine>,
    account: &str,
    target: &str,
    floor: u32,
) -> anyhow::Result<Vec<imap::MessageHeader>> {
    let uids = engine
        .with_read_session(account, |session| {
            let target = target.to_string();
            Box::pin(async move { imap::uids_from(session, &target, floor).await })
        })
        .await?;
    let (headers, skipped) =
        fetch_headers_isolating_unparseable(engine, account, target, uids.clone()).await?;
    anyhow::ensure!(
        skipped.is_empty() && headers.len() == uids.len(),
        "read {} of {} messages",
        headers.len(),
        uids.len()
    );
    Ok(headers)
}

/// Reconnect to IMAP, fetch the most recent `limit` messages of a folder into
/// the store, resetting cached messages if the server's UIDVALIDITY changed.
pub struct SyncMessagesResult {
    pub count: usize,
    pub messages: Vec<imap::MessageHeader>,
    pub arrivals: Vec<imap::MessageHeader>,
}

/// `messages` as fetched, except that each one in `changed_here` keeps the
/// flags already stored for it: they were changed on this device after the
/// fetch read the server (see `LocalFlagWrites`).
fn with_stored_flags<'a>(
    db: &rusqlite::Connection,
    account: &str,
    folder: &str,
    messages: &'a [imap::MessageHeader],
    changed_here: &std::collections::HashSet<u32>,
) -> anyhow::Result<std::borrow::Cow<'a, [imap::MessageHeader]>> {
    if !messages
        .iter()
        .any(|message| changed_here.contains(&message.uid))
    {
        return Ok(std::borrow::Cow::Borrowed(messages));
    }
    let mut kept = messages.to_vec();
    for message in &mut kept {
        if !changed_here.contains(&message.uid) {
            continue;
        }
        if let Some((seen, starred)) = store::stored_flags(db, account, folder, message.uid)? {
            message.seen = seen;
            message.starred = starred;
        }
    }
    Ok(std::borrow::Cow::Owned(kept))
}

/// Rebuild what the batched sync would have produced, for a folder holding at
/// least one message whose FETCH response cannot be parsed. Establishes the
/// window with [`recover_recent_batch`], then re-runs the best-effort flag
/// reconciliation and UID listing that the failed attempt never reached.
pub(super) async fn sync_state_isolating_unparseable(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    limit: u32,
    prior_modseq: u64,
    prior_validity: u32,
) -> anyhow::Result<(
    imap::RecentBatch,
    Option<imap::FlagSync>,
    Option<std::collections::HashSet<u32>>,
    Option<std::collections::HashSet<u32>>,
)> {
    let batch = recover_recent_batch(engine, account, folder, limit).await?;
    let uidvalidity = batch.uidvalidity;
    let (flag_sync, server_uids, server_unseen) = engine
        .with_read_session(account, |session| {
            let folder = folder.to_string();
            Box::pin(async move {
                let validity_matches = prior_validity != 0 && prior_validity == uidvalidity;
                let flag_sync = imap::sync_flags(session, &folder, prior_modseq, validity_matches)
                    .await
                    .ok();
                let server_uids = imap::list_all_uids(session, &folder).await.ok();
                let server_unseen = imap::list_unseen_uids(session, &folder).await.ok();
                anyhow::Ok((flag_sync, server_uids, server_unseen))
            })
        })
        .await
        .unwrap_or((None, None, None));
    Ok((batch, flag_sync, server_uids, server_unseen))
}

/// [`imap::fetch_recent`] for one folder, recovering from messages whose FETCH
/// response cannot be parsed instead of failing the whole batch. Prefer this to
/// calling `imap::fetch_recent` inside a session closure.
///
/// Read-only, so it must not share a session with a mutating command: a wedged
/// connection has to be discarded, and a mutation that already reached the
/// server must never be retried. Run the mutation first, then call this.
pub async fn fetch_recent_resilient(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    limit: u32,
) -> anyhow::Result<imap::RecentBatch> {
    let attempt = engine
        .with_read_session(account, |session| {
            let folder = folder.to_string();
            Box::pin(async move { imap::fetch_recent(session, &folder, limit).await })
        })
        .await;
    match attempt {
        Ok(batch) => Ok(batch),
        Err(err) if imap::is_unparseable_response(&err) => {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.sync",
                "account={account} folder={folder}: unparseable FETCH response, \
                 re-reading the window message by message: {err:#}"
            );
            recover_recent_batch(engine, account, folder, limit).await
        }
        Err(err) => Err(err),
    }
}

/// Re-read the recent window of `folder` while working around messages whose
/// FETCH response cannot be parsed. Establishes the window as UIDs (a
/// `UID SEARCH` reply is immune to the failure), then reads it in ranges that
/// exclude the offending messages.
pub(super) async fn recover_recent_batch(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    limit: u32,
) -> anyhow::Result<imap::RecentBatch> {
    // Most often it is a body structure the parser rejects (a server sending
    // NIL for a part's encoding): read without, the whole window lists at the
    // cost of one connection, where isolating the message takes several,
    // which on a slow server outlast the sync's budget, every sync. The
    // attachment catch-up of later syncs reads the structures, isolating the
    // bad one under its own deadline.
    let (uidvalidity, uid_next, uids) = engine
        .with_read_session(account, |session| {
            let folder = folder.to_string();
            Box::pin(async move { imap::recent_uids(session, &folder, limit).await })
        })
        .await?;
    // A session of its own: one an unparseable response wedged is discarded.
    let listed = match engine
        .with_read_session(account, |session| {
            let folder = folder.to_string();
            let uids = uids.clone();
            Box::pin(async move {
                imap::fetch_headers_by_uid_without_structure(session, &folder, &uids).await
            })
        })
        .await
    {
        Ok(messages) => Some(messages),
        Err(err) if imap::is_unparseable_response(&err) => None,
        Err(err) => return Err(err),
    };
    if let Some(messages) = listed {
        crate::mlog!(
            crate::log::Level::Warn,
            "mail.sync",
            "account={account} folder={folder}: read {} messages without their body \
             structures, one of which could not be parsed",
            messages.len()
        );
        return Ok(imap::RecentBatch {
            without_structures: true,
            uidvalidity,
            uid_next,
            messages,
        });
    }
    let (messages, skipped) =
        fetch_headers_isolating_unparseable(engine, account, folder, uids).await?;
    if !skipped.is_empty() {
        crate::mlog!(
            crate::log::Level::Warn,
            "mail.sync",
            "account={account} folder={folder}: {} of {} messages skipped as unreadable: {skipped:?}",
            skipped.len(),
            messages.len() + skipped.len()
        );
    }
    Ok(imap::RecentBatch {
        without_structures: false,
        uidvalidity,
        uid_next,
        messages,
    })
}

/// Ceiling on FETCH attempts one poison-message recovery may spend. A run with
/// a single bad message costs about `2 * log2(window)` attempts; this only
/// bites when a folder is riddled with them, where the right answer is to store
/// what we have rather than reconnect dozens of times.
pub(super) const ISOLATION_ATTEMPT_LIMIT: usize = 32;

/// Fetch headers for `uids`, working around messages whose FETCH response the
/// IMAP parser rejects (see [`imap::is_unparseable_response`]).
///
/// Such a response wedges the connection it arrived on, so it cannot be skipped
/// mid-stream — the session has to go and the range has to be re-fetched
/// without it. This halves any failing range until the offending message sits
/// alone, drops just that one, and keeps its neighbours. Every attempt runs
/// through `with_read_session`, which discards the failed session and hands the
/// retry a fresh connection.
///
/// Returns the headers it could read plus the UIDs it gave up on. A genuine
/// network or server error aborts, since retrying narrower ranges would not
/// help.
pub(super) async fn fetch_headers_isolating_unparseable(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    uids: Vec<u32>,
) -> anyhow::Result<(Vec<imap::MessageHeader>, Vec<u32>)> {
    let read = fetch_headers_isolating_until(engine, account, folder, uids, None).await?;
    Ok((read.headers, read.skipped))
}

/// What [`fetch_headers_isolating_until`] made of the UIDs it was given.
struct IsolatedHeaders {
    headers: Vec<imap::MessageHeader>,
    /// Given up on: no FETCH of them can be parsed.
    skipped: Vec<u32>,
    /// Not reached before the deadline or the isolation limit.
    unread: Vec<u32>,
}

/// A catch-up deadline returns completed headers and isolated poison UIDs;
/// cancelled or unread chunks remain eligible for the next sync.
async fn fetch_headers_isolating_until(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    uids: Vec<u32>,
    deadline: Option<tokio::time::Instant>,
) -> anyhow::Result<IsolatedHeaders> {
    let mut pending = vec![uids];
    let mut out: Vec<imap::MessageHeader> = Vec::new();
    let mut skipped: Vec<u32> = Vec::new();
    let mut unread: Vec<u32> = Vec::new();
    let mut attempts = 0usize;

    while let Some(chunk) = pending.pop() {
        if chunk.is_empty() {
            continue;
        }
        if attempts >= ISOLATION_ATTEMPT_LIMIT {
            let abandoned: usize = pending.iter().map(Vec::len).sum::<usize>() + chunk.len();
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.sync",
                "account={account} folder={folder}: giving up isolating unparseable \
                 messages after {attempts} fetches, {abandoned} UIDs left unread"
            );
            unread = chunk;
            break;
        }
        attempts += 1;
        let operation = engine.with_read_session(account, |session| {
            let folder = folder.to_string();
            let chunk = chunk.clone();
            Box::pin(async move { imap::fetch_headers_by_uid(session, &folder, &chunk).await })
        });
        let result = if let Some(deadline) = deadline {
            match tokio::time::timeout_at(deadline, operation).await {
                Ok(result) => result,
                Err(_) => {
                    unread = chunk;
                    break;
                }
            }
        } else {
            operation.await
        };
        match result {
            Ok(headers) => out.extend(headers),
            Err(err) if !imap::is_unparseable_response(&err) => return Err(err),
            Err(err) if chunk.len() == 1 => {
                // Most often it is the body structure the parser rejects (a
                // server sending NIL for a part's encoding): without it, the
                // message still lists, its files unknown. Once per isolated
                // message, so not counted against the isolation limit.
                let uid = chunk[0];
                let operation = engine.with_read_session(account, |session| {
                    let folder = folder.to_string();
                    Box::pin(async move {
                        imap::fetch_headers_by_uid_without_structure(session, &folder, &[uid]).await
                    })
                });
                let retried = if let Some(deadline) = deadline {
                    match tokio::time::timeout_at(deadline, operation).await {
                        Ok(result) => result,
                        Err(_) => {
                            unread = chunk;
                            break;
                        }
                    }
                } else {
                    operation.await
                };
                match retried {
                    Ok(headers) if !headers.is_empty() => {
                        crate::mlog!(
                            crate::log::Level::Warn,
                            "mail.sync",
                            "account={account} folder={folder}: read uid={uid} without its \
                             body structure, which could not be parsed"
                        );
                        out.extend(headers);
                    }
                    Err(retry) if !imap::is_unparseable_response(&retry) => return Err(retry),
                    _ => {
                        crate::mlog!(
                            crate::log::Level::Warn,
                            "mail.sync",
                            "account={account} folder={folder}: skipping uid={uid}, its FETCH \
                             response could not be parsed: {err:#}"
                        );
                        skipped.push(uid);
                    }
                }
            }
            Err(_) => {
                // Push the tail first so the halves are attempted in UID order.
                let mid = chunk.len() / 2;
                pending.push(chunk[mid..].to_vec());
                pending.push(chunk[..mid].to_vec());
            }
        }
    }

    out.sort_unstable_by_key(|header| std::cmp::Reverse(header.uid));
    unread.extend(pending.into_iter().flatten());
    Ok(IsolatedHeaders {
        headers: out,
        skipped,
        unread,
    })
}

/// Every UID in `folder` from `floor` on, asked for on its own when a sync's
/// listing of the whole folder failed. `None` when this fails too.
async fn list_arrivals(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    floor: u32,
    budget: Duration,
) -> Option<std::collections::HashSet<u32>> {
    let listing = engine.with_read_session(account, |session| {
        let folder = folder.to_string();
        Box::pin(async move { imap::uids_from(session, &folder, floor).await })
    });
    let uids = tokio::time::timeout(budget, listing).await.ok()?.ok()?;
    Some(uids.into_iter().collect())
}

/// How many messages the first read of [`fetch_missed_arrivals`] takes, and the
/// most a later one does. Each doubles the last: a server too slow for a large
/// one within the budget still gets somewhere every sync.
const MISSED_ARRIVALS_FIRST_PAGE: usize = 10;
const MISSED_ARRIVALS_PAGE: usize = 100;

/// How long one sync spends on [`fetch_missed_arrivals`].
const MISSED_ARRIVALS_BUDGET: Duration = Duration::from_secs(15);

/// Read `uids`, mail that arrived since the last sync but that this one's
/// window stopped short of, oldest first. Answers with what it read and the
/// first UID it didn't get to, where the next sync has to continue. Never
/// fails: the window is already read, and must be stored whatever happens here.
async fn fetch_missed_arrivals(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    mut uids: Vec<u32>,
    budget: Duration,
) -> (Vec<imap::MessageHeader>, Option<u32>) {
    uids.sort_unstable();
    let deadline = tokio::time::Instant::now() + budget;
    let mut headers = Vec::new();
    let mut stopped_at = None;
    let mut rest = uids.as_slice();
    let mut size = MISSED_ARRIVALS_FIRST_PAGE;
    while !rest.is_empty() {
        let (page, after) = rest.split_at(size.min(rest.len()));
        rest = after;
        size = (size * 2).min(MISSED_ARRIVALS_PAGE);
        match fetch_headers_isolating_until(engine, account, folder, page.to_vec(), Some(deadline))
            .await
        {
            Ok(read) => {
                headers.extend(read.headers);
                stopped_at = read.unread.into_iter().min();
            }
            Err(err) => {
                crate::mlog!(
                    crate::log::Level::Warn,
                    "mail.sync",
                    "account={account} folder={folder}: reading missed arrivals: {err:#}"
                );
                stopped_at = page.first().copied();
            }
        }
        if stopped_at.is_some() {
            break;
        }
    }
    if let Some(uid) = stopped_at {
        // Read again by the next sync, from `uid` on.
        headers.retain(|header| header.uid < uid);
        crate::mlog!(
            crate::log::Level::Warn,
            "mail.sync",
            "account={account} folder={folder}: read {} of {} new messages below the window, \
             the next sync continues from uid={uid}",
            headers.len(),
            uids.len()
        );
    } else {
        crate::mlog!(
            crate::log::Level::Info,
            "mail.sync",
            "account={account} folder={folder}: read {} new messages below the window",
            headers.len()
        );
    }
    (headers, stopped_at)
}

pub async fn sync_messages(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    limit: u32,
) -> anyhow::Result<SyncMessagesResult> {
    sync_messages_with_policy(
        engine,
        account,
        folder,
        limit,
        false,
        ATTACHMENT_CATCHUP_BUDGET,
        MISSED_ARRIVALS_BUDGET,
    )
    .await
}

/// Automatic desktop refresh: bounded network work, respecting pause state.
/// IDLE recovery and explicit mobile refresh retain their original policy.
pub async fn sync_background_messages(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    limit: u32,
) -> anyhow::Result<SyncMessagesResult> {
    sync_messages_with_policy(
        engine,
        account,
        folder,
        limit,
        true,
        ATTACHMENT_CATCHUP_BUDGET,
        MISSED_ARRIVALS_BUDGET,
    )
    .await
}

/// A cache refresh after a successful server write. Keep the guard until the
/// returned batch has been persisted, so cleanup cannot release stale UIDs.
pub struct WrittenFolderRefresh {
    pub batch: imap::RecentBatch,
    _guard: MessageSyncGuard,
}

/// Cache warming must not turn a completed APPEND/save into a failed write.
/// Registration and network failures skip the refresh; callers retain success.
pub async fn refresh_written_folder(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    limit: u32,
) -> Option<WrittenFolderRefresh> {
    let result = async {
        let guard = MessageSyncGuard::begin(engine)?;
        let batch = fetch_recent_resilient(engine, account, folder, limit).await?;
        anyhow::Ok(WrittenFolderRefresh {
            batch,
            _guard: guard,
        })
    }
    .await;
    match result {
        Ok(refresh) => Some(refresh),
        Err(err) => {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.sync",
                "account={account} folder={folder}: post-write refresh skipped: {err:#}"
            );
            None
        }
    }
}

// Keep registration alive through persistence, including when the caller drops
// its future after spawn_blocking has started. Drop also covers network errors
// and cancellation without leaving markers protected by a dead snapshot.
pub struct MessageSyncGuard {
    engine: Arc<Engine>,
    id: i64,
}

impl MessageSyncGuard {
    pub fn begin(engine: &Arc<Engine>) -> anyhow::Result<Self> {
        let db = engine.db.lock().unwrap();
        let (id, _) = store::begin_message_sync(&db)?;
        Ok(Self {
            engine: engine.clone(),
            id,
        })
    }
}

impl Drop for MessageSyncGuard {
    fn drop(&mut self) {
        let db = self.engine.db.lock().unwrap();
        if let Err(err) = store::end_message_sync(&db, self.id) {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.sync",
                "removal marker cleanup failed: {err:#}"
            );
        }
    }
}

const ATTACHMENT_CATCHUP_BUDGET: Duration = Duration::from_secs(5);

async fn sync_messages_with_policy(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    limit: u32,
    background: bool,
    catchup_budget: Duration,
    missed_budget: Duration,
) -> anyhow::Result<SyncMessagesResult> {
    // Read the prior sync position before any network I/O so we can ask the
    // server for only the flag changes since then (CONDSTORE CHANGEDSINCE).
    // Callers must await this operation rather than timing out the whole sync;
    // only the network phase below is cancellable by the sync budget.
    let prepare_engine = engine.clone();
    let prepare_account = account.to_string();
    let prepare_folder = folder.to_string();
    let (
        prior_modseq,
        prior_validity,
        prior_uid_next,
        rules_on_arrivals,
        removed_epoch,
        removal_guard,
        missing_files,
        needs_tag_baseline,
    ) = tokio::task::spawn_blocking(move || {
        let engine = prepare_engine;
        let account = prepare_account.as_str();
        let folder = prepare_folder.as_str();
        let db = crate::log::timed_db_lock(&engine.db, "sync_messages.prepare/backfill");
        if background && store::account_paused(&db, account)? {
            return Err(anyhow::Error::new(BackgroundSyncCancelled));
        }
        let modseq = store::get_folder_modseq(&db, account, folder)?;
        let (validity, uid_next) = store::get_folder_state(&db, account, folder)?.unwrap_or((0, 0));
        let rules_on_arrivals = store::has_arrival_rules(&db, account, folder)?;
        // Removals after this point (an archive that lands while the fetch is
        // still on the wire) get a higher epoch. This snapshot must not write
        // those UIDs back.
        let missing_files = store::missing_attachment_metadata_uids(&db, account, folder, limit)?;
        let (id, removed_epoch) = store::begin_message_sync(&db)?;
        let guard = MessageSyncGuard {
            engine: engine.clone(),
            id,
        };
        let tag_baseline = store::needs_tag_baseline(&db, account, folder)?;
        anyhow::Ok((
            modseq,
            validity,
            uid_next,
            rules_on_arrivals,
            removed_epoch,
            guard,
            missing_files,
            tag_baseline,
        ))
    })
    .await??;

    // Before the server is read: a flag change made here after this point
    // reaches the server after that read, and must not be overwritten with it.
    let flag_snapshot = engine.local_flag_writes.snapshot();
    let fetch = || async {
        let attempt = engine
            .with_read_session(account, |session| {
                let folder = folder.to_string();
                Box::pin(async move {
                    let batch = imap::fetch_recent(session, &folder, limit).await?;
                    // Reconcile \Seen across the whole folder (catches reads on other
                    // devices, even for messages older than the recent window).
                    // Best-effort: a no-op when there's no baseline, UIDVALIDITY changed,
                    // or the server lacks CONDSTORE.
                    let validity_matches =
                        prior_validity != 0 && prior_validity == batch.uidvalidity;
                    let mut flag_sync =
                        imap::sync_flags(session, &folder, prior_modseq, validity_matches)
                            .await
                            .ok();
                    if needs_tag_baseline
                        && validity_matches
                        && let Some(flag_sync) = flag_sync.as_mut()
                    {
                        flag_sync.tag_baseline = imap::fetch_all_tags(session).await.ok();
                    }
                    // Server-side UID set so we can drop locally cached messages another
                    // client moved or deleted. Best-effort: a failure here skips the prune.
                    let server_uids = imap::list_all_uids(session, &folder).await.ok();
                    // Unread mail older than the window still counts toward the
                    // folder's unread total. Best-effort like the prune above.
                    let server_unseen = imap::list_unseen_uids(session, &folder).await.ok();
                    anyhow::Ok((batch, flag_sync, server_uids, server_unseen))
                })
            })
            .await;
        // A message whose FETCH response we cannot parse takes the whole batch down
        // with it, and does so again on every later sync. Re-read the window a
        // narrower range at a time so the rest of the folder still syncs.
        let state = match attempt {
            Ok(state) => Ok(state),
            Err(err) if imap::is_unparseable_response(&err) => {
                crate::mlog!(
                    crate::log::Level::Warn,
                    "mail.sync",
                    "account={account} folder={folder}: unparseable FETCH response, \
                 re-reading the window message by message: {err:#}"
                );
                sync_state_isolating_unparseable(
                    engine,
                    account,
                    folder,
                    limit,
                    prior_modseq,
                    prior_validity,
                )
                .await
            }
            Err(err) => Err(err),
        }?;
        Ok(state)
    };
    let (mut batch, flag_sync, server_uids, server_unseen) = if background {
        retry_background_sync(&format!("sync {folder} for {account}"), || true, fetch).await?
    } else {
        fetch().await?
    };
    // Another sync can store newer mail while this one is still reading: its
    // listing of the server says nothing about UIDs from its UIDNEXT on. A
    // server that reports none gives no such bound.
    let reports_uid_next = batch.uid_next != 0;
    // UIDNEXT comes from the SELECT, the window from the FETCH after it. Mail
    // a server shows in that FETCH, having arrived in between, has a UID past
    // UIDNEXT: this sync stores it, so this sync must count it as new, or no
    // sync ever does and its rules never run.
    if let Some(highest) = batch.messages.iter().map(|header| header.uid).max() {
        batch.uid_next = batch.uid_next.max(highest.saturating_add(1));
    }
    let synced_validity = batch.uidvalidity;
    // What this sync read with its structure is attempted; the rest, those
    // outside the window and a window read without structures (one being
    // unparseable), is the catch-up's to read.
    let read_with_structure = |uid: u32| {
        !batch.without_structures && batch.messages.iter().any(|header| header.uid == uid)
    };
    let catchup_uids: Vec<_> = if prior_validity != 0 && prior_validity == synced_validity {
        missing_files
            .iter()
            .copied()
            .filter(|uid| !read_with_structure(*uid))
            .collect()
    } else {
        Vec::new()
    };
    let attempted: Vec<_> = missing_files
        .into_iter()
        .filter(|uid| read_with_structure(*uid))
        .collect();
    let tag_engine = engine.clone();
    let tag_account = account.to_string();
    let rule_folder = folder.to_string();
    let catchup_engine = engine.clone();
    let catchup_account = account.to_string();
    let catchup_folder = folder.to_string();

    let synced_messages = batch.messages.clone();
    let count = synced_messages.len();
    // Mail in the window that is new since the last sync.
    let new_uids = if prior_uid_next != 0 && prior_validity == synced_validity {
        prior_uid_next..batch.uid_next
    } else {
        0..0
    };
    let new_in_window: std::collections::HashSet<u32> = synced_messages
        .iter()
        .map(|header| header.uid)
        .filter(|uid| new_uids.contains(uid))
        .collect();
    // Having just read `count` messages out of this same mailbox, a listing with
    // none of them, or none of the new ones, contradicts itself: the connection
    // lied (see the CONDSTORE desync in imap::sync_flags) or is behind. Pruning
    // against it would delete the very messages just read.
    let lists_new = |uids: &std::collections::HashSet<u32>| {
        new_in_window.is_empty() || !new_in_window.is_disjoint(uids)
    };
    let server_uids = server_uids.filter(|uids| {
        let credible = lists_new(uids)
            && (count == 0
                || synced_messages
                    .iter()
                    .any(|header| uids.contains(&header.uid)));
        if !credible {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.sync",
                "skipping prune for account={account} folder={folder}: \
                 UID SEARCH returned {} UIDs, none of the {count} messages just fetched \
                 or none of the new ones",
                uids.len()
            );
        }
        credible
    });
    // More can have arrived since the last sync than the window holds, as while
    // the computer slept. Rules only ever run on mail past the stored UIDNEXT,
    // so what the window missed is read before that moves on. Only for them:
    // without rules, older mail is loaded when the user scrolls to it.
    let mut rules_continue_at = None;
    let mut caught_up = std::collections::HashSet::new();
    if rules_on_arrivals && !new_uids.is_empty() {
        let listed = match server_uids.as_ref() {
            Some(uids) => Some(uids.clone()),
            // A window with every UID there could be, or reaching back to mail
            // already read, missed nothing.
            None if new_in_window.len() == new_uids.len()
                || synced_messages
                    .iter()
                    .any(|header| header.uid < prior_uid_next) =>
            {
                Some(Default::default())
            }
            None => list_arrivals(engine, account, folder, prior_uid_next, missed_budget)
                .await
                .filter(lists_new),
        };
        if let Some(uids) = listed {
            let missed: Vec<u32> = uids
                .into_iter()
                .filter(|uid| new_uids.contains(uid) && !new_in_window.contains(uid))
                .collect();
            if !missed.is_empty() {
                let (headers, stopped_at) =
                    fetch_missed_arrivals(engine, account, folder, missed, missed_budget).await;
                caught_up.extend(headers.iter().map(|header| header.uid));
                batch.messages.extend(headers);
                rules_continue_at = stopped_at;
            }
        } else {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.sync",
                "account={account} folder={folder}: can't tell what arrived below the window, \
                 the next sync looks again from uid={prior_uid_next}"
            );
            rules_continue_at = Some(prior_uid_next);
        }
    }
    crate::mlog!(
        crate::log::Level::Debug,
        "mail.sync",
        "messages account={account} folder={folder}: fetched={count} \
         uidvalidity={} uid_next={} prior_validity={prior_validity} server_uids={}",
        batch.uidvalidity,
        batch.uid_next,
        server_uids.as_ref().map_or(-1, |u| u.len() as i64)
    );
    let engine = engine.clone();
    let account = account.to_string();
    let folder = folder.to_string();
    // Outside the network timeout: always observe the committed result.
    let (mut result, removal_guard, first_seen) = tokio::task::spawn_blocking(move || {
    let account = account.as_str();
    let folder = folder.as_str();
    let db = crate::log::timed_db_lock(&engine.db, "sync_messages.persist");
    let current = store::get_folder_state(&db, account, folder)?;
    let arrivals = if current.is_some_and(|(validity, _)| validity == batch.uidvalidity) && store::folder_notifies(&db, account, folder)? {
        store::classify_arrivals(&db, account, folder, current.unwrap().1, batch.uid_next, &synced_messages)?
    } else { Vec::new() };
    // Before the upsert records them as observed. Nothing on a first sync, when
    // everything is new to the store and none of it to the mailbox.
    let first_seen: Vec<u32> = match current {
        Some((validity, uid_next)) if validity == batch.uidvalidity => {
            store::first_seen_messages(&db, account, folder, uid_next, batch.uid_next, &batch.messages)?
                .into_iter()
                .map(|message| message.uid)
                .collect()
        }
        _ => Vec::new(),
    };
    if let Some((validity, uid_next)) = current
        && validity == batch.uidvalidity
    {
        let observed: Vec<u32> = batch
            .messages
            .iter()
            .map(|message| message.uid)
            .filter(|uid| (uid_next..batch.uid_next).contains(uid) && !first_seen.contains(uid))
            .collect();
        if !first_seen.is_empty() || !observed.is_empty() {
            crate::mlog!(
                crate::log::Level::Info,
                "mail.rules",
                "{account}/{folder}: uids {uid_next}..{}: first seen={first_seen:?}, \
                 already observed={observed:?}",
                batch.uid_next
            );
        }
    }
    // Mail sent from another client: this sync is the first to see its copy.
    let sent: Vec<u32> = if store::folder_role(&db, account, folder)? == "sent" {
        // Up to where the next sync continues: it takes everything from there
        // on as newly sent, seen or not.
        let until = rules_continue_at.unwrap_or(batch.uid_next);
        store::new_sent_uids(&db, account, folder, batch.uidvalidity, until, &batch.messages)?
    } else {
        Vec::new()
    };
    let persist_started = std::time::Instant::now();
    let phase_started = std::time::Instant::now();
    if prior_validity != 0 && prior_validity != batch.uidvalidity {
        store::clear_folder_messages(&db, account, folder)?;
    }
    let clear_time = phase_started.elapsed();
    let phase_started = std::time::Instant::now();
    let fetched_uids: Vec<u32> = batch.messages.iter().map(|message| message.uid).collect();
    store::release_removed_messages(&db, account, folder, &fetched_uids, removed_epoch)?;
    // Changed here while this sync was reading the server: what it read is
    // older than the change, so the stored flags stand until the next sync.
    let changed_here = engine.local_flag_writes.since(account, folder, flag_snapshot);
    let upserted = with_stored_flags(&db, account, folder, &batch.messages, &changed_here)?;
    store::upsert_messages(&db, account, folder, &upserted)?;
    store::mark_attachment_metadata_attempted(&db, account, folder, &attempted)?;
    let upsert_time = phase_started.elapsed();
    // Make sure the folder is represented in the folders table so its unread
    // count surfaces (tray dot / badges) even before a full folder LIST sync —
    // which, in the unified view, may never run for this account.
    let phase_started = std::time::Instant::now();
    store::ensure_folder(&db, account, folder)?;
    let ensure_time = phase_started.elapsed();
    let phase_started = std::time::Instant::now();
    let mut pruned = 0;
    if let Some(uids) = server_uids.as_ref() {
        let validity_ok = prior_validity == 0 || prior_validity == batch.uidvalidity;
        if validity_ok {
            let until = if reports_uid_next { batch.uid_next } else { u32::MAX };
            pruned = store::prune_missing_messages(&db, account, folder, uids, until)?;
        }
    }
    let prune_time = phase_started.elapsed();
    let flag_count = flag_sync.as_ref().map_or(0, |fs| fs.changes.len());
    let phase_started = std::time::Instant::now();
    if let Some(fs) = flag_sync {
        // A message changed here keeps its stored \Seen and \Flagged. What the
        // server said about them may still be news from another device, so the
        // folder's MODSEQ stays put and the next sync asks again.
        let mut skipped = false;
        for (uid, seen, starred, tags) in &fs.changes {
            // Read after these changes were, so its flags are the newer ones.
            if caught_up.contains(uid) {
                continue;
            }
            if changed_here.contains(uid) {
                skipped = true;
            } else {
                store::update_message_seen(&db, account, folder, *uid, *seen)?;
                store::update_message_starred(&db, account, folder, *uid, *starred)?;
            }
            store::observe_server_tags(&db, account, folder, *uid, tags)?;
        }
        if let Some(baseline) = &fs.tag_baseline {
            for (uid, tags) in baseline {
                store::observe_server_tags(&db, account, folder, *uid, tags)?;
            }
            store::mark_tag_baseline(&db, account, folder)?;
        }
        if fs.highest_modseq > 0 && !skipped {
            store::set_folder_modseq(&db, account, folder, fs.highest_modseq)?;
        }
    }
    let flags_time = phase_started.elapsed();
    if let Some(unseen) = server_unseen.as_ref() {
        store::set_uncached_unseen(&db, account, folder, unseen)?;
    }
    if let Err(err) = store::apply_rules(&db, account, folder, batch.uidvalidity, &first_seen) {
        crate::mlog!(
            crate::log::Level::Warn,
            "mail.rules",
            "account={account} folder={folder}: rules skipped: {err:#}"
        );
    }
    if let Err(err) = store::apply_sent_rules(&db, account, folder, batch.uidvalidity, &sent) {
        crate::mlog!(
            crate::log::Level::Warn,
            "mail.rules",
            "account={account} folder={folder}: rules for sent mail skipped: {err:#}"
        );
    }
    if let Err(err) = store::apply_due_rules(&db, account, folder, batch.uidvalidity, store::now_unix()) {
        crate::mlog!(
            crate::log::Level::Warn,
            "mail.rules",
            "account={account} folder={folder}: delayed rules skipped: {err:#}"
        );
    }
    let phase_started = std::time::Instant::now();
    // Not back from where another sync got to meanwhile.
    let uid_next = rules_continue_at.unwrap_or(batch.uid_next);
    let uid_next = match current {
        Some((validity, stored)) if validity == batch.uidvalidity && stored > prior_uid_next => {
            uid_next.max(stored)
        }
        _ => uid_next,
    };
    store::set_folder_state(&db, account, folder, batch.uidvalidity, uid_next)?;
    let state_time = phase_started.elapsed();
    let total = persist_started.elapsed();
    drop(db);
    if let Some(level) = crate::log::slow_level(total) {
        crate::mlog!(
            level,
            "sync.persist.timing",
            "account={account} folder={folder:?} fetched={count} server_uids={} pruned={pruned} flag_changes={flag_count} clear_ms={} upsert_ms={} ensure_ms={} prune_ms={} flags_ms={} state_ms={} total_ms={}",
            server_uids.as_ref().map_or(0, |uids| uids.len()),
            clear_time.as_millis(),
            upsert_time.as_millis(),
            ensure_time.as_millis(),
            prune_time.as_millis(),
            flags_time.as_millis(),
            state_time.as_millis(),
            total.as_millis()
        );
    }
    Ok::<_, anyhow::Error>((SyncMessagesResult {
        count, messages: synced_messages, arrivals,
    }, removal_guard, first_seen))
    }).await??;

    // The main sync is already committed. Catch-up gets its own small budget;
    // an exhausted deadline cannot discard new mail, flags, or sync markers.
    if !catchup_uids.is_empty() {
        let deadline = tokio::time::Instant::now() + catchup_budget;
        match fetch_headers_isolating_until(
            &catchup_engine,
            &catchup_account,
            &catchup_folder,
            catchup_uids,
            Some(deadline),
        )
        .await
        {
            Ok(IsolatedHeaders {
                headers, skipped, ..
            }) => {
                let persist = tokio::task::spawn_blocking(move || {
                    let _removal_guard = removal_guard;
                    let db = catchup_engine.db.lock().unwrap();
                    if store::get_folder_state(&db, &catchup_account, &catchup_folder)?
                        .map(|(validity, _)| validity)
                        != Some(synced_validity)
                    {
                        return anyhow::Ok(());
                    }
                    let attempted: Vec<_> = headers
                        .iter()
                        .map(|header| header.uid)
                        .chain(skipped)
                        .collect();
                    // Read from the server after the main fetch, so no later
                    // than it: flags changed here since are kept the same way.
                    let changed_here = catchup_engine.local_flag_writes.since(
                        &catchup_account,
                        &catchup_folder,
                        flag_snapshot,
                    );
                    let headers = with_stored_flags(
                        &db,
                        &catchup_account,
                        &catchup_folder,
                        &headers,
                        &changed_here,
                    )?;
                    store::upsert_messages(&db, &catchup_account, &catchup_folder, &headers)?;
                    store::mark_attachment_metadata_attempted(
                        &db,
                        &catchup_account,
                        &catchup_folder,
                        &attempted,
                    )?;
                    anyhow::Ok(())
                })
                .await;
                if let Err(err) = persist
                    .map_err(anyhow::Error::from)
                    .and_then(|result| result)
                {
                    crate::mlog!(
                        crate::log::Level::Warn,
                        "mail.sync",
                        "attachment metadata persistence skipped: {err:#}"
                    );
                }
            }
            Err(err) => crate::mlog!(
                crate::log::Level::Warn,
                "mail.sync",
                "attachment metadata catch-up skipped: {err:#}"
            ),
        }
    }
    // Rules reading the body see the new mail once it is here: before the
    // tags are pushed and the actions run, so theirs go out with the rest.
    check_rule_bodies(
        &tag_engine,
        &tag_account,
        &rule_folder,
        synced_validity,
        &first_seen,
    )
    .await;
    let tags_pending = store::has_pending_tags(&tag_engine.db.lock().unwrap(), &tag_account)?;
    if tags_pending {
        spawn_tag_push(&tag_engine, &tag_account);
    }
    // Awaited, unlike the tags, so what the caller announces next is where the
    // rules left it: mail they read or moved doesn't notify, and mail they failed
    // to still does. Whatever doesn't finish stays queued for the next sync.
    let mut silenced = std::collections::BTreeSet::new();
    let rules_ran = tokio::time::timeout(
        rule_actions_budget(),
        run_rule_actions(&tag_engine, &tag_account, &rule_folder, &mut silenced),
    )
    .await;
    match rules_ran {
        Ok(Ok(())) => {}
        Ok(Err(err)) => crate::mlog!(
            crate::log::Level::Warn,
            "mail.rules",
            "account={tag_account}: rule actions skipped: {err:#}"
        ),
        // A large message can take longer to copy than any sync may wait.
        Err(_) => spawn_rule_worker(&tag_engine, &tag_account, &rule_folder),
    }
    // Only now, with this sync's actions and what they spared from notifying
    // done: the backlog's actions go to a worker of their own.
    spawn_rule_body_backlog(&tag_engine, &tag_account, &rule_folder, synced_validity);
    schedule_due_rules(&tag_engine, &tag_account, &rule_folder);
    result
        .arrivals
        .retain(|message| !silenced.contains(&message.uid));
    // A rule worker running alongside, a timer's say, may have taken some of
    // this sync's work: what it marked read or moved is not announced either.
    if !result.arrivals.is_empty() {
        let db = tag_engine.db.lock().unwrap();
        let uids: Vec<u32> = result.arrivals.iter().map(|message| message.uid).collect();
        let unread = store::unread_cached_uids(&db, &tag_account, &rule_folder, &uids)?;
        result
            .arrivals
            .retain(|message| unread.contains(&message.uid));
    }
    Ok(result)
}

/// How long a sync waits on the server work its rules queued: 60s, or
/// `MERON_RULE_ACTIONS_BUDGET` seconds, which lets the integration tests run
/// out of it without a minute's wait.
fn rule_actions_budget() -> Duration {
    static BUDGET: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        parse_rule_actions_budget(std::env::var("MERON_RULE_ACTIONS_BUDGET").ok().as_deref())
    })
}

pub(super) fn parse_rule_actions_budget(value: Option<&str>) -> Duration {
    value
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|&secs| secs > 0)
        .map_or(Duration::from_secs(60), Duration::from_secs)
}

pub(super) const DEFAULT_BACKGROUND_SYNC_TIMEOUT_SECS: u64 = 30;
pub(super) const MAX_BACKGROUND_SYNC_TIMEOUT_SECS: u64 = 24 * 60 * 60;

pub(super) fn parse_background_sync_timeout(value: Option<&str>) -> Duration {
    value
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|&secs| (1..=MAX_BACKGROUND_SYNC_TIMEOUT_SECS).contains(&secs))
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(DEFAULT_BACKGROUND_SYNC_TIMEOUT_SECS))
}

/// Per-folder sync budget, shared by background syncs and each piggybacked
/// companion sync so one slow mailbox can't hold the post-sync tail (and the
/// emit that follows it) indefinitely. The 30s default suits direct IMAP
/// servers; slow gateways (e.g. DavMail bridging Exchange EWS) can need more,
/// so it can be overridden with `MERON_SYNC_TIMEOUT` (seconds, up to one day).
pub fn background_sync_timeout() -> Duration {
    static TIMEOUT: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *TIMEOUT.get_or_init(|| {
        let value = std::env::var("MERON_SYNC_TIMEOUT").ok();
        parse_background_sync_timeout(value.as_deref())
    })
}

/// The companion mailboxes (Sent, then Drafts) to piggyback onto a sync of
/// another folder, each paired with its role label for the caller's logs.
/// Callers resolve the names via `cached_sent_folder`/`cached_drafts_folder`,
/// which already exclude the folder being synced; this only guards against the
/// two roles resolving to the same mailbox.
pub(super) fn companion_folders(
    sent: Option<String>,
    drafts: Option<String>,
) -> Vec<(&'static str, String)> {
    let mut companions = Vec::new();
    if let Some(sent) = sent {
        companions.push(("Sent", sent));
    }
    if let Some(drafts) = drafts
        && !companions
            .iter()
            .any(|(_, existing)| existing.eq_ignore_ascii_case(&drafts))
    {
        companions.push(("Drafts", drafts));
    }
    companions
}

/// Outcome of one companion-folder sync from [`sync_companion_folders`]:
/// `role` is "Sent" or "Drafts", `folder` the resolved mailbox name.
pub struct CompanionSync {
    pub role: &'static str,
    pub folder: String,
    pub result: anyhow::Result<SyncMessagesResult>,
}

/// Piggyback Sent and Drafts envelope syncs onto a completed sync of `folder`,
/// so messages sent or drafted from another client surface in the cross-folder
/// conversation view straight from the local store — the per-folder recent
/// sync only ever covers the open folder, and thread-gap filling only fetches
/// referenced *ancestors*, so nothing else ever pulls in a reply another
/// client added to Sent. Shared by desktop and mobile so the two can't drift.
/// Failures are returned per folder, never propagated: a companion hiccup must
/// not fail the primary sync that already succeeded.
pub async fn sync_companion_folders(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    limit: u32,
) -> Vec<CompanionSync> {
    let sent = cached_sent_folder(engine, account, folder);
    let drafts = cached_drafts_folder(engine, account, folder);
    let mut outcomes = Vec::new();
    for (role, companion) in companion_folders(sent, drafts) {
        let result = sync_background_messages(engine, account, &companion, limit).await;
        outcomes.push(CompanionSync {
            role,
            folder: companion,
            result,
        });
    }
    outcomes
}

#[cfg(test)]
mod removal_guard_tests {
    use super::*;

    struct TestHost;

    impl EngineHost for TestHost {
        fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
            store::open_at(":memory:")
        }
        fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut imap::Creds) {}
        fn store_secret(
            &self,
            _: &rusqlite::Connection,
            _: &str,
            _: &crate::secrets::Secrets,
        ) -> anyhow::Result<()> {
            Ok(())
        }
    }

    async fn metadata_test_server(
        total: u32,
        poison_uids: Vec<u32>,
    ) -> (
        Arc<Engine>,
        tokio::task::JoinHandle<()>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        metadata_test_server_with_stall(total, poison_uids, None).await
    }

    async fn metadata_test_server_with_stall(
        total: u32,
        poison_uids: Vec<u32>,
        stalled_uid: Option<u32>,
    ) -> (
        Arc<Engine>,
        tokio::task::JoinHandle<()>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        metadata_test_server_with(total, poison_uids, stalled_uid, false, &[]).await
    }

    /// The test server; with `structure_only`, the poison UIDs' FETCH is
    /// unparseable only when it asks for BODYSTRUCTURE, as a server that
    /// sends NIL for a part's encoding. Commands starting with one of
    /// `stale_searches` find only UID 1.
    async fn metadata_test_server_with(
        total: u32,
        poison_uids: Vec<u32>,
        stalled_uid: Option<u32>,
        structure_only: bool,
        stale_searches: &'static [&'static str],
    ) -> (
        Arc<Engine>,
        tokio::task::JoinHandle<()>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let commands_after_poison = Arc::new(AtomicUsize::new(0));
        let server_counter = commands_after_poison.clone();
        let server = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let counter = server_counter.clone();
                let poison_uids = poison_uids.clone();
                tokio::spawn(async move {
                    let (reader, mut writer) = socket.into_split();
                    writer.write_all(b"* OK IMAP4rev1 ready\r\n").await.unwrap();
                    let mut lines = tokio::io::BufReader::new(reader).lines();
                    let mut poisoned = false;
                    while let Ok(Some(line)) = lines.next_line().await {
                        if poisoned {
                            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        }
                        let (tag, command) = line.split_once(' ').unwrap();
                        let mut reply = if command.starts_with("SELECT") {
                            format!(
                                "* {total} EXISTS\r\n* OK [UIDVALIDITY 42] valid\r\n* OK [UIDNEXT {}] next\r\n",
                                total + 1
                            )
                        } else if command.starts_with("CAPABILITY") {
                            "* CAPABILITY IMAP4rev1\r\n".to_string()
                        } else if command.starts_with("UID SEARCH") {
                            if command.contains("UNSEEN") {
                                "* SEARCH\r\n".to_string()
                            } else if stale_searches
                                .iter()
                                .any(|stale| command.starts_with(stale))
                            {
                                "* SEARCH 1\r\n".to_string()
                            } else {
                                format!(
                                    "* SEARCH {}\r\n",
                                    (1..=total)
                                        .map(|uid| uid.to_string())
                                        .collect::<Vec<_>>()
                                        .join(" ")
                                )
                            }
                        } else if command.starts_with("UID FETCH") {
                            let set = command.split_whitespace().nth(2).unwrap();
                            let mut uids = Vec::new();
                            for segment in set.split(',') {
                                if let Some((lo, hi)) = segment.split_once(':') {
                                    uids.extend(
                                        lo.parse::<u32>().unwrap()..=hi.parse::<u32>().unwrap(),
                                    );
                                } else {
                                    uids.push(segment.parse::<u32>().unwrap());
                                }
                            }
                            let poisoning = !structure_only || command.contains("BODYSTRUCTURE");
                            if let Some(uid) = uids
                                .iter()
                                .find(|uid| poisoning && poison_uids.contains(uid))
                            {
                                poisoned = true;
                                format!(
                                    "* {uid} FETCH (UID {uid} BODYSTRUCTURE (\"APPLICATION\" \"café\" NIL NIL NIL \"7BIT\" 1))\r\n"
                                )
                            } else if stalled_uid.is_some_and(|uid| uids.contains(&uid)) {
                                // Hold a partial FETCH open until cancellation drops
                                // the connection. No later command may reuse it.
                                writer.write_all(b"* 1 FETCH (UID 1 ").await.unwrap();
                                if let Ok(Some(_)) = lines.next_line().await {
                                    counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                }
                                break;
                            } else {
                                uids.iter().map(|uid| {
                                    if *uid == 2 && command.contains("BODYSTRUCTURE") { format!("* 2 FETCH (UID 2 FLAGS (\\Seen) BODYSTRUCTURE (\"APPLICATION\" \"PDF\" (\"NAME\" \"older.pdf\") NIL NIL \"BASE64\" 4))\r\n") }
                                    else { format!("* {uid} FETCH (UID {uid} FLAGS (\\Seen))\r\n") }
                                }).collect()
                            }
                        } else if command.starts_with("FETCH")
                            && structure_only
                            && poison_uids.contains(&total)
                            && command.contains("BODYSTRUCTURE")
                        {
                            poisoned = true;
                            format!(
                                "* {total} FETCH (UID {total} BODYSTRUCTURE (\"APPLICATION\" \"café\" NIL NIL NIL \"7BIT\" 1))\r\n"
                            )
                        } else if command.starts_with("FETCH") {
                            format!(
                                "* {total} FETCH (UID {total} FLAGS (\\Seen) BODYSTRUCTURE (\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 4 1))\r\n"
                            )
                        } else {
                            String::new()
                        };
                        reply.push_str(&format!("{tag} OK done\r\n"));
                        if writer.write_all(reply.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let engine = Arc::new(Engine::new(Box::new(TestHost)).unwrap());
        let mut creds = {
            let db = engine.db.lock().unwrap();
            let config = serde_json::json!({"host":"127.0.0.1", "port":port, "tls":false, "user":"u", "proxy":{"mode":"direct"}}).to_string();
            db.execute(
                "INSERT INTO accounts(id, config) VALUES('acct', ?1)",
                [&config],
            )
            .unwrap();
            store::set_folder_state(&db, "acct", "INBOX", 42, total + 1).unwrap();
            let headers: Vec<_> = (1..=total)
                .map(|uid| imap::MessageHeader {
                    uid,
                    date: uid as i64,
                    seen: true,
                    files: (uid == total).then(Vec::new),
                    ..Default::default()
                })
                .collect();
            store::upsert_messages(&db, "acct", "INBOX", &headers).unwrap();
            store::load_account(&db, "acct").unwrap().unwrap()
        };
        creds.password = "p".into();
        engine.accounts.lock().await.insert("acct".into(), creds);
        (engine, server, commands_after_poison)
    }

    #[test]
    fn a_flag_changed_here_during_the_fetch_keeps_its_stored_value() {
        let engine = Engine::new(Box::new(TestHost)).unwrap();
        let db = engine.db.lock().unwrap();
        let header = |uid, seen, starred| imap::MessageHeader {
            uid,
            date: uid as i64,
            seen,
            starred,
            ..Default::default()
        };
        // Marked read and starred here; the fetch read the server before that.
        store::upsert_messages(
            &db,
            "acct",
            "INBOX",
            &[header(1, true, true), header(2, false, false)],
        )
        .unwrap();
        let fetched = [
            header(1, false, false),
            header(2, true, true),
            header(3, false, false),
        ];

        let unchanged =
            with_stored_flags(&db, "acct", "INBOX", &fetched, &Default::default()).unwrap();
        assert!(matches!(unchanged, std::borrow::Cow::Borrowed(_)));

        let kept = with_stored_flags(
            &db,
            "acct",
            "INBOX",
            &fetched,
            &std::collections::HashSet::from([1, 3]),
        )
        .unwrap();
        let flags: Vec<_> = kept.iter().map(|m| (m.uid, m.seen, m.starred)).collect();
        // 1 keeps what is stored, 2 was not changed here, 3 is not cached yet.
        assert_eq!(
            flags,
            vec![(1, true, true), (2, true, true), (3, false, false)]
        );
    }

    /// UID 4 poisons every FETCH containing it, UID 3 omits BODYSTRUCTURE,
    /// and UID 2 carries a file. Catch-up must reach UID 2 on the next sync.
    #[tokio::test]
    async fn catchup_discards_poison_sessions_advances_and_preserves_sync_count() {
        use std::sync::atomic::Ordering;
        let (engine, server, commands_after_poison) = metadata_test_server(5, vec![4]).await;
        for expected_missing in [vec![2, 1], vec![]] {
            let result = tokio::time::timeout(
                Duration::from_secs(10),
                sync_messages(&engine, "acct", "INBOX", 2),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(result.count, 1);
            assert_eq!(result.messages.len(), 1);
            let db = engine.db.lock().unwrap();
            assert_eq!(
                store::missing_attachment_metadata_uids(&db, "acct", "INBOX", 10).unwrap(),
                expected_missing
            );
            let count: i64 = db
                .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 5, "pruning must retain all live cached rows");
        }
        assert_eq!(commands_after_poison.load(Ordering::SeqCst), 0);
        assert_eq!(
            store::get_recent_page(
                &engine.db.lock().unwrap(),
                "acct",
                "INBOX",
                50,
                None,
                store::RecentFilter {
                    unread_only: false,
                    attachments_only: true
                }
            )
            .unwrap()
            .0[0]
                .uid,
            2
        );
        server.abort();
    }

    /// A window holding a message whose body structure alone can't be parsed
    /// lists whole, read without structures, at the cost of one fetch.
    #[tokio::test]
    async fn a_window_with_an_unparseable_body_structure_still_lists() {
        let (engine, server, _) = metadata_test_server_with(5, vec![5], None, true, &[]).await;
        let batch = tokio::time::timeout(
            Duration::from_secs(10),
            recover_recent_batch(&engine, "acct", "INBOX", 5),
        )
        .await
        .unwrap()
        .unwrap();
        let mut uids: Vec<_> = batch.messages.iter().map(|m| m.uid).collect();
        uids.sort_unstable();
        assert_eq!(uids, vec![1, 2, 3, 4, 5]);
        assert!(batch.messages.iter().all(|m| m.files.is_none()));
        server.abort();
    }

    /// A window read without structures leaves its messages' files to the
    /// catch-up rather than marking them attempted: UID 2's file is found in
    /// the same sync.
    #[tokio::test]
    async fn a_window_read_without_structures_leaves_files_to_the_catchup() {
        let (engine, server, _) = metadata_test_server_with(5, vec![5], None, true, &[]).await;
        tokio::time::timeout(
            Duration::from_secs(10),
            sync_messages(&engine, "acct", "INBOX", 5),
        )
        .await
        .unwrap()
        .unwrap();
        let db = engine.db.lock().unwrap();
        let (with_files, _) = store::get_recent_page(
            &db,
            "acct",
            "INBOX",
            50,
            None,
            store::RecentFilter {
                unread_only: false,
                attachments_only: true,
            },
        )
        .unwrap();
        assert_eq!(
            with_files.iter().map(|m| m.uid).collect::<Vec<_>>(),
            vec![2]
        );
        drop(db);
        server.abort();
    }

    /// Isolating it (the attachment catch-up), the message is read without
    /// its structure and its neighbours with theirs.
    #[tokio::test]
    async fn an_isolated_unparseable_body_structure_is_read_without_it() {
        let (engine, server, _) = metadata_test_server_with(5, vec![5], None, true, &[]).await;
        let (headers, skipped) = tokio::time::timeout(
            Duration::from_secs(10),
            fetch_headers_isolating_unparseable(&engine, "acct", "INBOX", vec![1, 2, 3, 4, 5]),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(skipped.is_empty());
        let read = |uid| headers.iter().find(|m| m.uid == uid).unwrap();
        assert!(read(5).files.is_none(), "read without its structure");
        assert!(
            read(2)
                .files
                .as_ref()
                .is_some_and(|files| !files.is_empty())
        );
        server.abort();
    }

    #[tokio::test]
    async fn catchup_leaves_unread_chunks_eligible_at_isolation_limit() {
        let (engine, server, commands_after_poison) =
            metadata_test_server(51, (26..=50).collect()).await;
        let sync = || {
            tokio::time::timeout(
                Duration::from_secs(15),
                sync_messages(&engine, "acct", "INBOX", 50),
            )
        };
        assert_eq!(sync().await.unwrap().unwrap().count, 1);
        let missing = store::missing_attachment_metadata_uids(
            &engine.db.lock().unwrap(),
            "acct",
            "INBOX",
            100,
        )
        .unwrap();
        assert!(
            missing.contains(&1),
            "healthy UID in an unread chunk must stay eligible"
        );
        assert!(
            missing.len() < 50,
            "isolated poison UIDs should advance progress"
        );
        // Further bounded syncs finish the poison range and reach the healthy file.
        for _ in 0..5 {
            if store::missing_attachment_metadata_uids(
                &engine.db.lock().unwrap(),
                "acct",
                "INBOX",
                100,
            )
            .unwrap()
            .is_empty()
            {
                break;
            }
            sync().await.unwrap().unwrap();
        }
        let db = engine.db.lock().unwrap();
        assert!(
            store::missing_attachment_metadata_uids(&db, "acct", "INBOX", 100)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store::get_recent_page(
                &db,
                "acct",
                "INBOX",
                50,
                None,
                store::RecentFilter {
                    unread_only: false,
                    attachments_only: true
                }
            )
            .unwrap()
            .0[0]
                .uid,
            2
        );
        assert_eq!(
            commands_after_poison.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        server.abort();
    }

    /// The server gained UIDs 51 to 250 since the last sync, and a rule stars
    /// all mail.
    fn burst_of_200(engine: &Engine) {
        let db = engine.db.lock().unwrap();
        db.execute("DELETE FROM messages WHERE uid > 50", [])
            .unwrap();
        db.execute("DELETE FROM observed_mail_identities", [])
            .unwrap();
        store::set_folder_state(&db, "acct", "INBOX", 42, 51).unwrap();
        store::set_rules(
            &db,
            vec![store::Rule {
                id: "all".into(),
                star: true,
                ..Default::default()
            }],
        )
        .unwrap();
    }

    /// UIDs the rule took on, and the stored UIDNEXT.
    fn ruled(engine: &Engine) -> (Vec<u32>, u32) {
        let db = engine.db.lock().unwrap();
        let mut stmt = db
            .prepare(
                "SELECT m.uid FROM messages m JOIN rule_events e ON e.message = m.id
                 WHERE e.arrived_at IS NOT NULL ORDER BY m.uid",
            )
            .unwrap();
        let uids = stmt
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let state = store::get_folder_state(&db, "acct", "INBOX").unwrap();
        (uids, state.unwrap().1)
    }

    /// More mail than the window holds arrived since the last sync: rules run
    /// on all of it, once.
    #[tokio::test]
    async fn rules_run_on_arrivals_the_window_stopped_short_of() {
        let (engine, server, _) = metadata_test_server(250, vec![]).await;
        burst_of_200(&engine);
        sync_messages(&engine, "acct", "INBOX", 1).await.unwrap();
        assert_eq!(ruled(&engine), ((51..=250).collect(), 251));
        let logged: i64 = engine
            .db
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM rule_log", [], |row| row.get(0))
            .unwrap();
        assert_eq!(logged, 200);
        server.abort();
    }

    /// The listing of the whole folder has none of the new mail in the window:
    /// the arrivals are asked for on their own, and not pruned against it.
    #[tokio::test]
    async fn a_stale_listing_does_not_hide_missed_arrivals() {
        let (engine, server, _) =
            metadata_test_server_with(250, vec![], None, false, &["UID SEARCH ALL"]).await;
        burst_of_200(&engine);
        sync_messages(&engine, "acct", "INBOX", 1).await.unwrap();
        assert_eq!(ruled(&engine), ((51..=250).collect(), 251));
        server.abort();
    }

    /// With no listing at all, UIDNEXT stays for the next sync to look again.
    #[tokio::test]
    async fn arrivals_that_cannot_be_listed_are_left_to_the_next_sync() {
        let stale = &["UID SEARCH ALL", "UID SEARCH UID"];
        let (engine, server, _) = metadata_test_server_with(250, vec![], None, false, stale).await;
        burst_of_200(&engine);
        sync_messages(&engine, "acct", "INBOX", 1).await.unwrap();
        assert_eq!(ruled(&engine), (vec![250], 51));
        server.abort();
    }

    /// Another sync stores newer mail while this one is still catching up: it
    /// is neither pruned nor taken for unread.
    #[tokio::test]
    async fn mail_an_overlapping_sync_stored_survives_a_slow_catchup() {
        let (engine, server, _) = metadata_test_server_with_stall(250, vec![], Some(200)).await;
        burst_of_200(&engine);
        let slow = sync_messages_with_policy(
            &engine,
            "acct",
            "INBOX",
            1,
            false,
            Duration::from_millis(150),
            Duration::from_secs(2),
        );
        let other = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let db = engine.db.lock().unwrap();
            store::upsert_messages(
                &db,
                "acct",
                "INBOX",
                &[imap::MessageHeader {
                    uid: 251,
                    ..Default::default()
                }],
            )
            .unwrap();
            store::set_folder_state(&db, "acct", "INBOX", 42, 252).unwrap();
        };
        let (synced, ()) = tokio::join!(slow, other);
        synced.unwrap();
        let db = engine.db.lock().unwrap();
        let kept: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE uid = 251)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(kept);
        assert_eq!(
            store::get_folder_state(&db, "acct", "INBOX").unwrap(),
            Some((42, 252))
        );
        drop(db);
        server.abort();
    }

    /// With no listing either, but a window that has all there is to have,
    /// nothing was missed and the sync moves on.
    #[tokio::test]
    async fn a_window_covering_all_arrivals_needs_no_listing() {
        let stale = &["UID SEARCH ALL", "UID SEARCH UID"];
        let (engine, server, _) = metadata_test_server_with(51, vec![], None, false, stale).await;
        burst_of_200(&engine);
        sync_messages(&engine, "acct", "INBOX", 1).await.unwrap();
        assert_eq!(ruled(&engine), (vec![51], 52));
        server.abort();
    }

    /// A sync that can't read all of it stores what it did read, and the next
    /// one continues from there.
    #[tokio::test]
    async fn arrivals_a_sync_ran_out_of_time_for_are_left_to_the_next() {
        // UID 200 stalls the page it is in. Pages start small again each sync,
        // so the second gets further than the first.
        let (engine, server, _) = metadata_test_server_with_stall(250, vec![], Some(200)).await;
        burst_of_200(&engine);
        for next in [121, 191] {
            sync_messages_with_policy(
                &engine,
                "acct",
                "INBOX",
                1,
                false,
                Duration::from_millis(150),
                Duration::from_secs(1),
            )
            .await
            .unwrap();
            assert_eq!(
                ruled(&engine),
                ((51..next).chain([250]).collect(), next),
                "the window is stored, UIDNEXT waits below the rest"
            );
        }
        server.abort();
    }

    #[tokio::test]
    async fn catchup_timeout_preserves_main_sync_and_completed_progress() {
        let (engine, server, commands_after_failure) =
            metadata_test_server_with_stall(5, vec![4], Some(1)).await;
        // The poison UID is isolated and UID 3 completes before the healthy
        // [1,2] chunk stalls. Both completed rows must survive the deadline.
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            sync_messages_with_policy(
                &engine,
                "acct",
                "INBOX",
                4,
                true,
                Duration::from_secs(2),
                MISSED_ARRIVALS_BUDGET,
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result.count, 1);
        assert_eq!(
            store::missing_attachment_metadata_uids(
                &engine.db.lock().unwrap(),
                "acct",
                "INBOX",
                10
            )
            .unwrap(),
            vec![2, 1]
        );
        for _ in 0..2 {
            {
                let db = engine.db.lock().unwrap();
                db.execute("DELETE FROM messages WHERE uid = 5", [])
                    .unwrap();
                store::set_folder_state(&db, "acct", "INBOX", 42, 5).unwrap();
            }
            // Repeated catch-up timeouts must not hold new mail or sync state
            // hostage, nor mark cancelled UIDs as attempted.
            let result = tokio::time::timeout(
                Duration::from_secs(5),
                sync_messages_with_policy(
                    &engine,
                    "acct",
                    "INBOX",
                    4,
                    true,
                    Duration::from_millis(150),
                    MISSED_ARRIVALS_BUDGET,
                ),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(result.count, 1);
            let db = engine.db.lock().unwrap();
            assert_eq!(
                store::get_folder_state(&db, "acct", "INBOX").unwrap(),
                Some((42, 6))
            );
            let seen: bool = db
                .query_row("SELECT seen FROM messages WHERE uid = 5", [], |r| r.get(0))
                .unwrap();
            assert!(
                seen,
                "new recent headers must be persisted despite catch-up timeout"
            );
            assert_eq!(
                store::missing_attachment_metadata_uids(&db, "acct", "INBOX", 10).unwrap(),
                vec![2, 1]
            );
        }
        assert_eq!(
            commands_after_failure.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        server.abort();
    }

    #[tokio::test]
    async fn post_write_refresh_skips_a_failed_guard_registration() {
        let engine = Arc::new(Engine::new(Box::new(TestHost)).unwrap());
        // Force the registration INSERT to fail before any network request.
        engine
            .db
            .lock()
            .unwrap()
            .execute_batch("CREATE TEMP TABLE active_message_syncs (invalid_column INTEGER);")
            .unwrap();
        assert!(
            refresh_written_folder(&engine, "acct", "Drafts", 20)
                .await
                .is_none()
        );
    }

    #[tokio::test]
    async fn cancelling_a_snapshot_releases_its_removal_markers() {
        let engine = Arc::new(Engine::new(Box::new(TestHost)).unwrap());
        let worker_engine = engine.clone();
        let (ready, started) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _guard = MessageSyncGuard::begin(&worker_engine).unwrap();
            ready.send(()).unwrap();
            std::future::pending::<()>().await;
        });
        started.await.unwrap();
        {
            let db = engine.db.lock().unwrap();
            store::delete_messages_by_uid(&db, "acct", "INBOX", &[7]).unwrap();
            let count: i64 = db
                .query_row("SELECT count(*) FROM removed_message_uids", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(count, 1);
        }
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        let db = engine.db.lock().unwrap();
        let count: i64 = db
            .query_row("SELECT count(*) FROM removed_message_uids", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 0);
    }
}

#[cfg(test)]
mod moved_copies_tests {
    use super::*;

    fn header(uid: u32, subject: &str, from: &str) -> imap::MessageHeader {
        imap::MessageHeader {
            uid,
            subject: subject.to_string(),
            from_name: from.to_string(),
            thread_key: subject.to_lowercase(),
            ..Default::default()
        }
    }

    /// `(uid, subject, from)` of every cached message in `folder`, by UID.
    fn cached(conn: &rusqlite::Connection, folder: &str) -> Vec<(u32, String, String)> {
        let mut stmt = conn
            .prepare(
                "SELECT uid, subject, from_name FROM messages
                 WHERE account = 'acct' AND folder = ?1 ORDER BY uid",
            )
            .unwrap();
        stmt.query_map([folder], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn moved(batch: Option<Vec<imap::MessageHeader>>) -> MovedCopies {
        MovedCopies {
            batch: batch.map(|messages| imap::RecentBatch {
                without_structures: false,
                uidvalidity: 1,
                uid_next: 10,
                messages,
            }),
            uids: vec![9],
            _snapshot_guard: None,
        }
    }

    // UIDs are per folder: the moved message's old UID 3 names another message
    // in the target. Relabeling the source row used to overwrite that one.
    #[test]
    fn settling_a_move_keeps_the_target_message_sharing_the_source_uid() {
        let conn = store::open_at(":memory:").unwrap();
        for folder in ["Work", "INBOX"] {
            store::ensure_folder(&conn, "acct", folder).unwrap();
        }
        store::upsert_messages(&conn, "acct", "Work", &[header(3, "Lunch", "Noah")]).unwrap();
        let q4 = header(3, "Q4 sync", "Sophia");
        store::upsert_messages(&conn, "acct", "INBOX", std::slice::from_ref(&q4)).unwrap();

        moved(Some(vec![q4, header(9, "Lunch", "Noah")]))
            .settle(&conn, "acct", "Work", "INBOX", &[3])
            .unwrap();

        assert_eq!(cached(&conn, "Work"), vec![]);
        assert_eq!(
            cached(&conn, "INBOX"),
            vec![
                (3, "Q4 sync".to_string(), "Sophia".to_string()),
                (9, "Lunch".to_string(), "Noah".to_string()),
            ]
        );
    }

    // Mail that arrived in the target since its last sync shows up in the
    // re-read too. Stored there it would count as seen, and the target's own
    // sync would never run its rules or announce it.
    #[test]
    fn settling_a_move_leaves_new_arrivals_to_the_targets_own_sync() {
        let conn = store::open_at(":memory:").unwrap();
        for folder in ["Work", "INBOX"] {
            store::ensure_folder(&conn, "acct", folder).unwrap();
        }
        store::upsert_messages(&conn, "acct", "Work", &[header(3, "Lunch", "Noah")]).unwrap();
        store::upsert_messages(&conn, "acct", "INBOX", &[header(2, "Q4 sync", "Sophia")]).unwrap();
        store::set_folder_state(&conn, "acct", "INBOX", 1, 5).unwrap();
        let arrival = header(7, "Automatic reply: Newsletter", "Lucas");

        let batch = vec![
            header(2, "Q4 sync", "Sophia"),
            arrival.clone(),
            header(9, "Lunch", "Noah"),
        ];
        moved(Some(batch.clone()))
            .settle(&conn, "acct", "Work", "INBOX", &[3])
            .unwrap();

        assert_eq!(
            cached(&conn, "INBOX"),
            vec![
                (2, "Q4 sync".to_string(), "Sophia".to_string()),
                (9, "Lunch".to_string(), "Noah".to_string()),
            ]
        );
        assert_eq!(
            store::get_folder_state(&conn, "acct", "INBOX").unwrap(),
            Some((1, 7))
        );
        let first_seen: Vec<u32> =
            store::first_seen_messages(&conn, "acct", "INBOX", 7, 10, &batch)
                .unwrap()
                .into_iter()
                .map(|message| message.uid)
                .collect();
        assert_eq!(first_seen, vec![7]);
    }

    // UIDNEXT comes from the SELECT: mail arriving before the FETCH after it
    // is past it, and is no less new for that.
    #[test]
    fn a_refreshed_window_leaves_mail_past_uidnext_to_the_folders_own_sync() {
        let conn = store::open_at(":memory:").unwrap();
        store::set_folder_state(&conn, "acct", "INBOX", 1, 5).unwrap();
        let batch = imap::RecentBatch {
            without_structures: false,
            uidvalidity: 1,
            uid_next: 10,
            messages: vec![
                header(4, "Q4 sync", "Sophia"),
                header(9, "Lunch", "Noah"),
                header(12, "Automatic reply", "Lucas"),
            ],
        };
        store_refreshed_window(&conn, "acct", "INBOX", &batch, Some(&[9])).unwrap();
        assert_eq!(
            cached(&conn, "INBOX"),
            vec![
                (4, "Q4 sync".to_string(), "Sophia".to_string()),
                (9, "Lunch".to_string(), "Noah".to_string())
            ]
        );
        assert_eq!(
            store::get_folder_state(&conn, "acct", "INBOX").unwrap(),
            Some((1, 12))
        );
    }

    // The window of a re-read is as short as a sync's: moving on past mail it
    // stopped short of would keep the rules from ever running on that.
    #[test]
    fn a_refreshed_window_does_not_move_past_mail_it_stopped_short_of() {
        let conn = store::open_at(":memory:").unwrap();
        store::set_folder_state(&conn, "acct", "INBOX", 1, 5).unwrap();
        let batch = imap::RecentBatch {
            without_structures: false,
            uidvalidity: 1,
            uid_next: 150,
            messages: (110..150).map(|uid| header(uid, "Lunch", "Noah")).collect(),
        };
        store_refreshed_window(&conn, "acct", "INBOX", &batch, Some(&[149])).unwrap();
        assert_eq!(
            store::get_folder_state(&conn, "acct", "INBOX").unwrap(),
            Some((1, 5))
        );
    }

    // Copies not told apart from other mail: one without a Message-ID may be
    // a copy, which must not count as new mail, while mail with one the
    // account has never seen can't be.
    #[test]
    fn a_refresh_with_unknown_copies_leaves_out_only_mail_new_to_the_account() {
        let conn = store::open_at(":memory:").unwrap();
        store::set_folder_state(&conn, "acct", "INBOX", 1, 5).unwrap();
        let mut arrival = header(6, "Automatic reply", "Lucas");
        arrival.message_id = "<reply@example.com>".into();
        let batch = imap::RecentBatch {
            without_structures: false,
            uidvalidity: 1,
            uid_next: 8,
            messages: vec![
                header(4, "Q4 sync", "Sophia"),
                arrival,
                header(7, "Lunch", "Noah"),
            ],
        };
        store_refreshed_window(&conn, "acct", "INBOX", &batch, None).unwrap();
        assert_eq!(
            cached(&conn, "INBOX"),
            vec![
                (4, "Q4 sync".to_string(), "Sophia".to_string()),
                (7, "Lunch".to_string(), "Noah".to_string())
            ]
        );
        assert_eq!(
            store::get_folder_state(&conn, "acct", "INBOX").unwrap(),
            Some((1, 6))
        );
    }

    // Two new messages with one Message-ID: storing either would have both
    // taken as seen.
    #[test]
    fn a_refresh_leaves_out_every_new_message_sharing_an_identity() {
        let conn = store::open_at(":memory:").unwrap();
        store::set_folder_state(&conn, "acct", "INBOX", 1, 5).unwrap();
        let twin = |uid| {
            let mut message = header(uid, "Automatic reply", "Lucas");
            message.message_id = "<reply@example.com>".into();
            message
        };
        let batch = imap::RecentBatch {
            without_structures: false,
            uidvalidity: 1,
            uid_next: 9,
            messages: vec![twin(6), twin(7), header(8, "Lunch", "Noah")],
        };
        store_refreshed_window(&conn, "acct", "INBOX", &batch, Some(&[8])).unwrap();
        assert_eq!(
            cached(&conn, "INBOX"),
            vec![(8, "Lunch".to_string(), "Noah".to_string())]
        );
    }

    // In Sent everything past UIDNEXT counts as sent, seen or not: nothing is
    // left out there, or a moved copy would be.
    #[test]
    fn a_refresh_of_sent_leaves_nothing_out() {
        let conn = store::open_at(":memory:").unwrap();
        store::ensure_folder(&conn, "acct", "Sent").unwrap();
        conn.execute(
            "UPDATE folders SET special_use = '\\Sent' WHERE account = 'acct' AND name = 'Sent'",
            [],
        )
        .unwrap();
        assert_eq!(store::folder_role(&conn, "acct", "Sent").unwrap(), "sent");
        store::set_folder_state(&conn, "acct", "Sent", 1, 5).unwrap();
        let mut sent = header(6, "Report", "Me");
        sent.message_id = "<report@example.com>".into();
        let batch = imap::RecentBatch {
            without_structures: false,
            uidvalidity: 1,
            uid_next: 8,
            messages: vec![sent, header(7, "Lunch", "Noah")],
        };
        store_refreshed_window(&conn, "acct", "Sent", &batch, Some(&[7])).unwrap();
        assert_eq!(cached(&conn, "Sent").len(), 2);
        assert_eq!(
            store::get_folder_state(&conn, "acct", "Sent").unwrap(),
            Some((1, 8))
        );
    }

    // Without a re-read the copy is left for the next sync to find, under the
    // UID the server gave it; the source row must not stand in for it.
    #[test]
    fn settling_a_move_without_a_reread_leaves_the_target_alone() {
        let conn = store::open_at(":memory:").unwrap();
        for folder in ["Work", "INBOX"] {
            store::ensure_folder(&conn, "acct", folder).unwrap();
        }
        store::upsert_messages(&conn, "acct", "Work", &[header(3, "Lunch", "Noah")]).unwrap();
        store::upsert_messages(&conn, "acct", "INBOX", &[header(3, "Q4 sync", "Sophia")]).unwrap();

        moved(None)
            .settle(&conn, "acct", "Work", "INBOX", &[3])
            .unwrap();

        assert_eq!(cached(&conn, "Work"), vec![]);
        assert_eq!(
            cached(&conn, "INBOX"),
            vec![(3, "Q4 sync".to_string(), "Sophia".to_string())]
        );
    }
}
