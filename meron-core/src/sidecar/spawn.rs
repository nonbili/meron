use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

use meron_core::engine::Engine;
use meron_core::engine::*;
use meron_core::{rss, store};

use crate::sidecar::idle::*;
use crate::{Writer, emit};

/// Decide whether a thread has *new* ancestor gaps worth fetching, and if so
/// run [`fill_thread_gaps`] in the background so the read it was called from
/// returns immediately. Two guards keep this cheap:
///   - the gap set is computed from the local DB (no network) before spawning;
///   - a per-thread negative cache (`Engine::gap_attempts`) drops ids we've
///     already tried this session, so re-opening a thread whose ancestors will
///     never arrive (the common case) does no network work at all.
/// When the fill actually stores something, it emits `mail.synced` so the open
/// thread re-reads; the re-read sees no new gaps and won't reconnect.
pub(crate) fn maybe_spawn_fill_thread_gaps(
    engine: &Arc<Engine>,
    out: &Writer,
    account: &str,
    thread_key: &str,
) {
    // Synthetic `uid:` keys (drafts / headerless messages) have no References to
    // chase.
    if thread_key.starts_with("uid:") {
        return;
    }

    let gaps = {
        let db = engine.db.lock().unwrap();
        match store::get_thread_reference_gaps(&db, account, thread_key) {
            Ok(gaps) => gaps,
            Err(err) => {
                meron_core::elog!(
                    "meron-core: thread reference gaps thread_key={thread_key}: {err:#}"
                );
                return;
            }
        }
    };
    if gaps.is_empty() {
        return;
    }

    // Keep only ids not tried yet this session; record them as tried up front so
    // a second open (or a concurrent one) before this finishes won't re-spawn.
    let cache_key = format!("{account}|{thread_key}");
    let has_new = {
        let mut attempts = engine.gap_attempts.lock().unwrap();
        let tried = attempts.entry(cache_key).or_default();
        let mut has_new = false;
        for id in &gaps {
            if tried.insert(id.clone()) {
                has_new = true;
            }
        }
        has_new
    };
    if !has_new {
        return;
    }

    let engine = engine.clone();
    let out = out.clone();
    let account = account.to_string();
    let thread_key = thread_key.to_string();
    tokio::spawn(async move {
        match fill_thread_gaps(&engine, &account, &thread_key).await {
            Ok(true) => {
                emit(
                    &out,
                    "mail.synced",
                    json!({ "account": account, "folder": "inbox", "synced": 0 }),
                )
                .await;
            }
            Ok(false) => {}
            Err(err) => {
                meron_core::elog!("meron-core: fill thread gaps thread_key={thread_key}: {err:#}");
            }
        }
    });
}

/// Refresh a folder's messages from IMAP in the background (deduped), then emit
/// `mail.synced` so the UI re-reads the now-fresh store. Keeps network I/O off
/// the bridge's synchronous request path (which runs on the app's UI thread).
struct MessageSyncClaim {
    engine: Arc<Engine>,
    key: String,
}

impl Drop for MessageSyncClaim {
    fn drop(&mut self) {
        self.engine.syncing.lock().unwrap().remove(&self.key);
    }
}

pub(crate) fn spawn_message_sync(
    engine: Arc<Engine>,
    out: Writer,
    account: String,
    folder: String,
    limit: u32,
) {
    // sync_background_messages checks pause state in its blocking DB phase.
    let key = format!("msg:{account}/{folder}");
    {
        let mut syncing = engine.syncing.lock().unwrap();
        if !syncing.insert(key.clone()) {
            // Already syncing, perhaps from before what this asker heard of
            // arrived: that sync runs once more when it ends.
            engine.sync_again.lock().unwrap().insert(key);
            return;
        }
    }
    let claim = MessageSyncClaim {
        engine: engine.clone(),
        key: key.clone(),
    };
    tokio::spawn(async move {
        sync_messages_and_emit(&engine, &out, &account, &folder, limit, claim).await;
        if engine.sync_again.lock().unwrap().remove(&key) {
            spawn_message_sync(engine, out, account, folder, limit);
        }
    });
}

async fn sync_messages_and_emit(
    engine: &Arc<Engine>,
    out: &Writer,
    account: &str,
    folder: &str,
    limit: u32,
    claim: MessageSyncClaim,
) {
    let (account, folder) = (account.to_string(), folder.to_string());
    // sync_messages owns its network-only budget. Never time out its DB
    // phases: their completion must reach notification processing below.
    let result = sync_background_messages(engine, &account, &folder, limit).await;
    drop(claim);
    match result {
        Ok(synced) => {
            // Warm full bodies for the unread/recent set now that envelopes
            // are fresh. Deduped, and a no-op once everything is cached.
            spawn_body_prefetch(engine.clone(), account.clone(), folder.clone());
            // Piggyback Sent and Drafts syncs so replies sent or drafted
            // from another client thread into conversations straight from
            // the local store (no per-thread network check on read). Runs
            // before the emit so the re-read it triggers already sees them.
            for sync in sync_companion_folders(engine, &account, &folder, limit).await {
                if let Err(err) = sync.result {
                    meron_core::elog!("meron-core: sync {} {account}: {err:#}", sync.role);
                }
            }
            let arrivals = (!synced.arrivals.is_empty()).then_some(synced.arrivals);
            if let Some(headers) = arrivals
                && let Some(detail) = new_messages_detail(engine, &account, &folder, &headers).await
            {
                emit(out, "mail.newMessages", detail).await;
                return;
            }
            emit(
                out,
                "mail.synced",
                json!({ "account": account, "folder": folder, "synced": synced.count }),
            )
            .await
        }
        Err(e) if e.is::<BackgroundSyncCancelled>() => {}
        Err(e) => {
            if let Some((name, detail)) = meron_core::engine::needs_reconnect_event(&account, &e) {
                emit(out, name, detail).await;
            }
            emit(
                out,
                "mail.syncError",
                json!({
                    "account": account,
                    "folder": folder,
                    "message": format!("sync {folder}: {e:#}"),
                    "outer_timeout": e.is::<BackgroundSyncTimedOut>(),
                }),
            )
            .await
        }
    }
}

/// Re-fetch an RSS account's feeds in the background (deduped, blocking pool),
/// then emit `mail.synced` so the UI re-reads the refreshed store.
pub(crate) fn spawn_rss_sync(engine: Arc<Engine>, out: Writer, account: String) {
    let key = format!("rss:{account}");
    {
        let mut syncing = engine.syncing.lock().unwrap();
        if !syncing.insert(key.clone()) {
            // One under way does for this one, unless it fetches only the
            // feeds that are due (run_due_feeds): then all are, after it.
            if syncing.contains(&due_key(&account)) {
                syncing.insert(queued_key(&account));
            }
            return;
        }
    }
    tokio::spawn(async move {
        if crate::sidecar::db::account_paused(&engine.db, &account).await {
            engine.syncing.lock().unwrap().remove(&key);
            return;
        }
        let synced = fetch_announcing(&engine, &out, &account, {
            let engine = engine.clone();
            let account = account.clone();
            move |on_new| rss::sync_account_with(&engine.db, &account, on_new)
        })
        .await;
        engine.syncing.lock().unwrap().remove(&key);
        if let Err(e) = synced {
            emit(
                &out,
                "error",
                json!({ "message": format!("rss sync: {e:#}") }),
            )
            .await
        }
    });
}

/// How long new feed items wait for more to be announced with.
const FEED_ITEMS_WAIT: Duration = Duration::from_secs(5);

/// Run `fetch` on the blocking pool to its end, however long it takes, and
/// announce what it gives soon after: were the process to end in the middle,
/// what is stored by then isn't new to the next sync. The apps are told as it ends
/// too, unless that is what the last items said: feeds after them may have
/// changed with nothing new.
async fn fetch_announcing(
    engine: &Arc<Engine>,
    out: &Writer,
    account: &str,
    fetch: impl FnOnce(&mut dyn FnMut(Vec<rss::NewItem>)) -> anyhow::Result<()> + Send + 'static,
) -> anyhow::Result<()> {
    let (send, mut receive) = tokio::sync::mpsc::unbounded_channel();
    let fetching = tokio::task::spawn_blocking(move || {
        fetch(&mut |items| {
            let _ = send.send(items);
        })
    });
    let mut ended = false;
    while let Some(mut items) = receive.recv().await {
        let deadline = tokio::time::Instant::now() + FEED_ITEMS_WAIT;
        loop {
            match tokio::time::timeout_at(deadline, receive.recv()).await {
                Ok(Some(more)) => items.extend(more),
                Ok(None) => {
                    ended = true;
                    break;
                }
                Err(_) => break,
            }
        }
        // The newest first, as the notification names it.
        items.sort_by_key(|item| std::cmp::Reverse(item.date));
        announce_rss_sync(engine, out, account, &items).await;
    }
    fetching.await??;
    if !ended {
        announce_rss_sync(engine, out, account, &[]).await;
    }
    Ok(())
}

/// Tell the apps that `account`'s feeds were fetched, and what came. New feed
/// entries notify like fresh mail (toast + reload + OS notification) instead of
/// a silent refresh. The detail names the entries that actually arrived — not
/// the account's newest-dated stored row, which is a different item whenever a
/// feed publishes with a timestamp older than something already stored.
async fn announce_rss_sync(
    engine: &Arc<Engine>,
    out: &Writer,
    account: &str,
    new_items: &[rss::NewItem],
) {
    let quiet = meron_core::quiet_hours::active(&engine.db.lock().unwrap());
    match rss::new_items_detail(
        account,
        &account_label(engine, account),
        engine.is_muted(account),
        quiet,
        new_items,
    ) {
        Some(detail) => emit(out, "mail.newMessages", detail).await,
        None => {
            emit(
                out,
                "mail.synced",
                json!({ "account": account, "folder": "inbox" }),
            )
            .await
        }
    }
}

/// Marks, among `Engine::syncing`, an account whose feeds `run_due_feeds` is
/// fetching, and one all of whose feeds are to be fetched after that.
fn due_key(account: &str) -> String {
    format!("rss-due:{account}")
}

fn queued_key(account: &str) -> String {
    format!("rss-queued:{account}")
}

/// How long a `worker.feedsRun` goes on starting to fetch feeds: short, for it
/// to end before its worker is closed for another user's, slow feeds aside.
const FEEDS_RUN: Duration = Duration::from_secs(10);

/// `worker.feedsRun`: fetch the feeds that are due by their accounts' sync
/// intervals, announcing them as any sync does, and say when the next are, in
/// Unix seconds (null: the user has none to check), and in which accounts. With more due than it has
/// time for, or an account being synced already, that has passed: the server
/// asks again. A worker has no timer of its own: it comes and goes.
pub(crate) async fn run_due_feeds(
    engine: &Arc<Engine>,
    out: &Writer,
) -> anyhow::Result<serde_json::Value> {
    let until = std::time::Instant::now() + FEEDS_RUN;
    let now = meron_core::store::now_unix();
    let accounts = crate::sidecar::db::run(&engine.db, "worker.feedsRun", move |db| {
        rss::accounts_due(db, now)
    })
    .await?;
    for (account, _) in accounts.into_iter().filter(|(_, at)| *at <= now) {
        if std::time::Instant::now() >= until {
            break;
        }
        let key = format!("rss:{account}");
        {
            let mut syncing = engine.syncing.lock().unwrap();
            if !syncing.insert(key.clone()) {
                continue;
            }
            syncing.insert(due_key(&account));
        }
        let synced = fetch_announcing(engine, out, &account, {
            let engine = engine.clone();
            let account = account.clone();
            move |on_new| rss::sync_due_feeds(&engine.db, &account, now, until, on_new)
        })
        .await;
        let queued = {
            let mut syncing = engine.syncing.lock().unwrap();
            syncing.remove(&key);
            syncing.remove(&due_key(&account));
            syncing.remove(&queued_key(&account))
        };
        if queued {
            spawn_rss_sync(engine.clone(), out.clone(), account.clone());
        }
        synced?;
    }
    let accounts = crate::sidecar::db::run(&engine.db, "worker.feedsRun", |db| {
        rss::accounts_due(db, meron_core::store::now_unix())
    })
    .await?;
    let next = accounts.first().map(|(_, at)| *at);
    let accounts: Vec<String> = accounts.into_iter().map(|(account, _)| account).collect();
    Ok(json!({ "next": next, "accounts": accounts }))
}

pub(crate) fn spawn_folder_sync(engine: Arc<Engine>, out: Writer, account: String) {
    let key = format!("folders:{account}");
    if !engine.syncing.lock().unwrap().insert(key.clone()) {
        return;
    }
    tokio::spawn(async move {
        let result = retry_background_sync(
            &format!("folders sync for {account}"),
            || true,
            || async {
                // Check before every attempt without blocking the runtime.
                if crate::sidecar::db::account_paused(&engine.db, &account).await {
                    return Err(anyhow::Error::new(BackgroundSyncCancelled));
                }
                sync_folders(&engine, &account).await
            },
        )
        .await;
        engine.syncing.lock().unwrap().remove(&key);
        match result {
            Ok(_) => {
                emit(
                    &out,
                    "mail.synced",
                    json!({ "account": account, "folders": true }),
                )
                .await
            }
            Err(e) if e.is::<BackgroundSyncCancelled>() => {}
            Err(e) => {
                if let Some((name, detail)) =
                    meron_core::engine::needs_reconnect_event(&account, &e)
                {
                    emit(&out, name, detail).await;
                }
                emit(
                    &out,
                    "mail.syncError",
                    json!({
                        "account": account,
                        "message": format!("folders sync: {e:#}"),
                        "outer_timeout": e.is::<BackgroundSyncTimedOut>(),
                    }),
                )
                .await
            }
        }
    });
}
