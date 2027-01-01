use anyhow::Context as _;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

use meron_core::engine::Engine;
use meron_core::engine::connection_slots::MAX_WATCHES;
use meron_core::engine::*;
use meron_core::log::Level;
use meron_core::{imap, mail_model, parse, store};

use crate::{Writer, emit};

pub(crate) const IDLE_LIMIT: u32 = 50;

/// How long the end-of-cycle check for unannounced mail may take before the
/// connection is treated as dead and the watcher reconnects.
const MISSED_CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// Longest a notification waits on the body fetch its snippets need. Past this
/// the event goes out with whatever bodies are cached: a late notification is
/// worse than one showing subjects alone, and the general prefetch fills the
/// rest in anyway.
pub(crate) const NOTIFY_PREVIEW_TIMEOUT: Duration = Duration::from_secs(8);

/// `mail.newMessages` detail for a batch of arrivals, with the arrivals' bodies
/// fetched first so the notification can show the mail itself.
pub(crate) async fn new_messages_detail(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    headers: &[imap::MessageHeader],
) -> Option<Value> {
    let uids: Vec<u32> = headers
        .iter()
        .take(mail_model::NEW_MESSAGES_DETAIL_MAX)
        .map(|header| header.uid)
        .collect();
    // Previews read the bodies, so fetch them first. An engine that keeps
    // headers only (a server's worker) fetches these few too: the detail is
    // what a server pushes to the user's phone, and the bodies stay as an
    // opened message's do.
    let fetch = fetch_bodies_for_uids(engine, account, folder, &uids, parse::media_root());
    match tokio::time::timeout(NOTIFY_PREVIEW_TIMEOUT, fetch).await {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => {
            meron_core::elog!("meron-core: notification bodies for {account}: {err:#}")
        }
        Err(_) => meron_core::elog!("meron-core: notification bodies for {account}: timed out"),
    }
    let account_name = account_label(engine, account);
    let muted = engine.is_muted(account);
    let db = engine.db.lock().unwrap();
    mail_model::new_messages_detail(&db, account, &account_name, folder, muted, headers)
}

/// Friendly display name or email address of an account for user-facing notifications.
pub(crate) fn account_label(engine: &Arc<Engine>, account: &str) -> String {
    let db = engine.db.lock().unwrap();
    store::account_label(&db, account)
}

pub(crate) fn watch_key(account: &str, folder: &str) -> String {
    format!("{account}\n{folder}")
}

pub(crate) fn start_idle_watch(
    engine: Arc<Engine>,
    out: Writer,
    account: String,
    folder: String,
) -> bool {
    // A worker holds no connection open past its requests.
    if crate::sidecar::worker::enabled() {
        return false;
    }
    let Some(id) = register_watch(&engine, watch_key(&account, &folder)) else {
        return false;
    };
    tokio::spawn(idle_watch(engine, out, account, folder, id));
    true
}

/// Claim `key` for a new watch and return its id; `None` when it has one.
fn register_watch(engine: &Engine, key: String) -> Option<u64> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut watched = engine.watched.lock().unwrap();
    if watched.contains_key(&key) {
        return None;
    }
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    watched.insert(key, id);
    Some(id)
}

/// The folders of `account` with a watch running.
fn watched_folders(engine: &Engine, account: &str) -> Vec<String> {
    let prefix = watch_key(account, "");
    let watched = engine.watched.lock().unwrap();
    watched
        .keys()
        .filter_map(|key| key.strip_prefix(&prefix).map(str::to_string))
        .collect()
}

/// Whether watch `id` is still the one wanted for `key`.
fn watch_is_current(engine: &Engine, key: &str, id: u64) -> bool {
    engine.watched.lock().unwrap().get(key) == Some(&id)
}

/// Give up `key`, unless a later watch has it by now.
fn unregister_watch(engine: &Engine, key: &str, id: u64) {
    let mut watched = engine.watched.lock().unwrap();
    if watched.get(key) == Some(&id) {
        watched.remove(key);
    }
}

/// Watches a view asked for (`watch.start`: a kanban column showing the
/// folder), as opposed to ones kept for notifications. A watch runs while
/// either wants it, so each side checks the other before stopping one.
/// In the order asked for, which decides who is watched live when there are
/// more than [`live_views`] allows.
static VIEW_WATCHES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Record whether a view wants `folder` watched.
pub(crate) fn set_view_watch(account: &str, folder: &str, wanted: bool) {
    let key = watch_key(account, folder);
    let mut views = VIEW_WATCHES.lock().unwrap();
    if !wanted {
        views.retain(|view| *view != key);
    } else if !views.contains(&key) {
        views.push(key);
    }
}

/// The folders of `account` views want watched, in the order asked for.
fn viewed_folders(account: &str) -> Vec<String> {
    let prefix = watch_key(account, "");
    let views = VIEW_WATCHES.lock().unwrap();
    views
        .iter()
        .filter_map(|key| key.strip_prefix(&prefix).map(str::to_string))
        .collect()
}

/// Which `viewed` folders get an IDLE connection of their own: the first ones
/// to fit in what INBOX and the opted-in `notify` folders leave of
/// [`MAX_WATCHES`]. The rest are polled. A board can have more columns than a
/// provider allows connections.
fn live_views(viewed: Vec<String>, notify: &[String]) -> Vec<String> {
    viewed
        .into_iter()
        .filter(|folder| !folder.eq_ignore_ascii_case("INBOX") && !notify.contains(folder))
        .take(MAX_WATCHES.saturating_sub(1 + notify.len()))
        .collect()
}

/// Watch a folder a view asked for, live if there is room for it. Returns
/// whether a watch was started, and whether the folder is polled instead.
pub(crate) fn start_view_watch(
    engine: &Arc<Engine>,
    out: &Writer,
    account: &str,
    folder: &str,
) -> (bool, bool) {
    set_view_watch(account, folder, true);
    let notify = store::notify_folder_plan(&engine.db.lock().unwrap(), account)
        .unwrap_or_default()
        .live;
    let folder = folder.to_string();
    let live = folder.eq_ignore_ascii_case("INBOX")
        || notify.contains(&folder)
        || live_views(viewed_folders(account), &notify).contains(&folder);
    let started =
        live && start_idle_watch(engine.clone(), out.clone(), account.to_string(), folder);
    (started, !live)
}

pub(crate) fn view_watches(account: &str, folder: &str) -> bool {
    VIEW_WATCHES
        .lock()
        .unwrap()
        .contains(&watch_key(account, folder))
}

/// Stop a running watch and wake it so it exits now. Returns whether one ran.
pub(crate) fn stop_idle_watch(engine: &Engine, account: &str, folder: &str) -> bool {
    let removed = engine
        .watched
        .lock()
        .unwrap()
        .remove(&watch_key(account, folder))
        .is_some();
    if removed {
        engine.pause_signal.notify_waiters();
    }
    removed
}

/// Watch the folders the user opted in to notifications for (INBOX is started
/// by the caller). IMAP IDLE covers one mailbox per connection, so only the
/// plan's live folders get a watcher; [`poll_notify_folders`] covers the rest.
/// Safe to call again after the opt-ins change: running watches are kept, and
/// a folder promoted into the live set gets one. Folders only a view wants are
/// fitted into the connections left.
pub(crate) fn start_notify_folder_watches(engine: &Arc<Engine>, out: &Writer, account: &str) {
    if crate::sidecar::worker::enabled() {
        return;
    }
    // Listed before what is wanted: one started meanwhile is not judged by a
    // plan made without it.
    let running = watched_folders(engine, account);
    let plan = match store::notify_folder_plan(&engine.db.lock().unwrap(), account) {
        Ok(plan) => plan,
        // Not a reason to stop what is running; the next check fits it.
        Err(err) => {
            meron_core::elog!("meron-core: watches for {account}: {err:#}");
            return;
        }
    };
    let live_views = live_views(viewed_folders(account), &plan.live);
    // Any watch nobody wants goes, not only a view past its turn: one closed
    // while this ran before may have been started again after it.
    for folder in running {
        if !folder.eq_ignore_ascii_case("INBOX")
            && !plan.live.contains(&folder)
            && !live_views.contains(&folder)
        {
            stop_idle_watch(engine, account, &folder);
        }
    }
    for folder in plan.live.into_iter().chain(live_views) {
        start_idle_watch(engine.clone(), out.clone(), account.to_string(), folder);
    }
}

/// How often opted-in and viewed folders past the live set are checked for new
/// mail.
pub(crate) const NOTIFY_POLL_INTERVAL: Duration = Duration::from_secs(120);

/// Check the opted-in and viewed folders that have no IDLE connection of their
/// own, over pooled sessions, for as long as the sidecar runs. Each account goes
/// at its own pace, so a slow server delays no other account's notifications.
pub(crate) async fn poll_notify_folders(engine: Arc<Engine>, out: Writer) {
    let mut rounds: std::collections::HashMap<String, tokio::task::JoinHandle<()>> =
        std::collections::HashMap::new();
    loop {
        tokio::time::sleep(NOTIFY_POLL_INTERVAL).await;
        rounds.retain(|_, round| !round.is_finished());
        let accounts: Vec<String> = engine.accounts.lock().await.keys().cloned().collect();
        for account in accounts {
            if engine.is_paused(&account) || rounds.contains_key(&account) {
                continue;
            }
            let round = poll_account(engine.clone(), out.clone(), account.clone());
            rounds.insert(account, tokio::spawn(round));
        }
    }
}

/// One round of [`poll_notify_folders`] for one account: a folder at a time, as
/// a poll is cheap and nothing is waiting on it. Opted-in folders come first.
async fn poll_account(engine: Arc<Engine>, out: Writer, account: String) {
    // A view closed since may have left a connection for another. Not done as
    // it closes: a board being switched closes all of its own.
    start_notify_folder_watches(&engine, &out, &account);
    let mut polled = store::notify_folder_plan(&engine.db.lock().unwrap(), &account)
        .map(|plan| plan.polled)
        .unwrap_or_default();
    for folder in viewed_folders(&account) {
        if !polled.contains(&folder) {
            polled.push(folder);
        }
    }
    for folder in polled {
        // The ones before may have taken a while: a board closed or an account
        // paused since is no longer worth a connection.
        let opted_in = store::folder_notifies(&engine.db.lock().unwrap(), &account, &folder);
        if engine.is_paused(&account)
            || !(view_watches(&account, &folder) || opted_in.unwrap_or(true))
        {
            continue;
        }
        // A view (a kanban column) may already be watching it live.
        if engine
            .watched
            .lock()
            .unwrap()
            .contains_key(&watch_key(&account, &folder))
        {
            continue;
        }
        if let Err(err) = sync_and_notify(&engine, &out, &account, &folder).await {
            meron_core::elog!("meron-core: poll {account}/{folder}: {err:#}");
        }
    }
}

/// Long-lived per-account/folder IDLE watcher. Reconnects with backoff on error
/// so a dropped connection or server timeout resumes pushing updates.
pub(crate) async fn idle_watch(
    engine: Arc<Engine>,
    out: Writer,
    account: String,
    folder: String,
    id: u64,
) {
    let key = watch_key(&account, &folder);
    let mut idle_refused = false;
    loop {
        // Stop cleanly once the account has been removed (account.remove).
        if !engine.accounts.lock().await.contains_key(&account) {
            unregister_watch(&engine, &key, id);
            break;
        }
        // Stop checking while paused; account.setPaused respawns us on resume.
        if engine.is_paused(&account) {
            unregister_watch(&engine, &key, id);
            break;
        }
        if !watch_is_current(&engine, &key, id) {
            break;
        }
        if let Err(e) = idle_once(&engine, &out, &account, &folder, id, &mut idle_refused).await {
            if let Some((name, detail)) = meron_core::engine::needs_reconnect_event(&account, &e) {
                emit(&out, name, detail).await;
            }
            emit(
                &out,
                "error",
                json!({ "message": format!("idle {account}/{folder}: {e:#}") }),
            )
            .await;
            // Back off before reconnecting on error, but wake immediately on a
            // pause toggle so a just-paused account stops promptly (next
            // iteration sees is_paused). A clean return (pause or OS resume)
            // skips the backoff: pause exits at the top, resume reconnects now.
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(15)) => {}
                _ = wait_for_watch_stop(&engine, &account, &key, id) => {}
            }
        }
    }
    meron_core::mlog!(Level::Info, "idle", "{account}/{folder}: stopped");
    emit(
        &out,
        "watch.stopped",
        json!({ "account": account, "folder": folder }),
    )
    .await;
}

async fn wait_for_watch_stop(engine: &Engine, account: &str, key: &str, id: u64) {
    loop {
        let notified = engine.pause_signal.notified();
        tokio::pin!(notified);
        // Register before checking persistent state so notify_waiters cannot
        // fall between the check and the wait. Stops before registration are
        // caught by the state check instead.
        notified.as_mut().enable();
        if !watch_is_current(engine, key, id) || engine.is_paused(account) {
            return;
        }
        notified.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meron_core::secrets;
    use rusqlite::Connection;

    struct TestHost;

    impl EngineHost for TestHost {
        fn open_db(&self) -> anyhow::Result<Connection> {
            store::open_at(":memory:")
        }

        fn apply_secret(&self, _: &Connection, _: &str, _: &mut imap::Creds) {}

        fn store_secret(
            &self,
            _: &Connection,
            _: &str,
            _: &secrets::Secrets,
        ) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn stop_before_wait_registration_is_not_lost() {
        let engine = Engine::new(Box::new(TestHost)).unwrap();
        let key = watch_key("bob", "Archive");
        let id = register_watch(&engine, key.clone()).unwrap();
        let wait = wait_for_watch_stop(&engine, "bob", &key, id);
        // Simulate watch.stop during sync, before the cancellation future polls.
        engine.watched.lock().unwrap().remove(&key);
        engine.pause_signal.notify_waiters();
        tokio::time::timeout(Duration::from_secs(1), wait)
            .await
            .expect("a stop before registration must still cancel the watch");
    }

    #[tokio::test]
    async fn stopping_a_watch_wakes_it_and_view_interest_is_tracked_per_folder() {
        let engine = Engine::new(Box::new(TestHost)).unwrap();
        let key = watch_key("carol", "Work");
        let id = register_watch(&engine, key.clone()).unwrap();
        set_view_watch("carol", "Work", true);
        assert!(view_watches("carol", "Work"));
        assert!(!view_watches("carol", "Other"));
        set_view_watch("carol", "Work", false);
        assert!(!view_watches("carol", "Work"));

        let wait = wait_for_watch_stop(&engine, "carol", &key, id);
        tokio::pin!(wait);
        assert!(futures::poll!(&mut wait).is_pending());
        assert!(stop_idle_watch(&engine, "carol", "Work"));
        tokio::time::timeout(Duration::from_secs(1), wait)
            .await
            .expect("a stopped watch must wake");
        assert!(!stop_idle_watch(&engine, "carol", "Work"));
    }

    #[test]
    fn views_are_watched_live_only_in_the_connections_left() {
        let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let columns = names(&["A", "INBOX", "B", "C", "D", "E", "F"]);
        assert_eq!(
            live_views(columns.clone(), &[]),
            names(&["A", "B", "C", "D"])
        );
        // Opted-in folders come first, and are not counted twice.
        assert_eq!(live_views(columns, &names(&["B", "X", "Y"])), names(&["A"]));
    }

    #[test]
    fn viewed_folders_keep_the_order_they_were_asked_for_in() {
        for folder in ["Zeta", "Alpha", "Zeta", "Mid"] {
            set_view_watch("dave", folder, true);
        }
        set_view_watch("dave2", "Other", true);
        assert_eq!(viewed_folders("dave"), ["Zeta", "Alpha", "Mid"]);
        set_view_watch("dave", "Zeta", false);
        assert_eq!(viewed_folders("dave"), ["Alpha", "Mid"]);
    }

    #[tokio::test]
    async fn a_watch_started_again_does_not_keep_the_stopped_one_running() {
        let engine = Engine::new(Box::new(TestHost)).unwrap();
        let key = watch_key("erin", "Work");
        let old = register_watch(&engine, key.clone()).unwrap();
        assert!(register_watch(&engine, key.clone()).is_none());
        assert!(stop_idle_watch(&engine, "erin", "Work"));
        let new = register_watch(&engine, key.clone()).unwrap();
        // The old one only looks now, after a long sync.
        tokio::time::timeout(
            Duration::from_secs(1),
            wait_for_watch_stop(&engine, "erin", &key, old),
        )
        .await
        .expect("the stopped watch must end");
        unregister_watch(&engine, &key, old);
        assert!(watch_is_current(&engine, &key, new));
    }

    #[tokio::test]
    async fn a_watch_nobody_wants_is_stopped() {
        let engine = Arc::new(Engine::new(Box::new(TestHost)).unwrap());
        for folder in ["INBOX", "Closed", "Open"] {
            register_watch(&engine, watch_key("frank", folder)).unwrap();
        }
        register_watch(&engine, watch_key("grace", "Closed")).unwrap();
        set_view_watch("frank", "Open", true);
        let out: Writer = Arc::new(tokio::sync::Mutex::new(tokio::io::stdout()));
        start_notify_folder_watches(&engine, &out, "frank");
        let mut left = watched_folders(&engine, "frank");
        left.sort();
        assert_eq!(left, ["INBOX", "Open"]);
        assert_eq!(watched_folders(&engine, "grace"), ["Closed"]);
    }

    #[tokio::test]
    async fn unrelated_stop_keeps_watching_until_own_stop() {
        let engine = Engine::new(Box::new(TestHost)).unwrap();
        let key = watch_key("bob", "Archive");
        let id = register_watch(&engine, key.clone()).unwrap();
        let wait = wait_for_watch_stop(&engine, "bob", &key, id);
        tokio::pin!(wait);
        assert!(futures::poll!(&mut wait).is_pending());
        engine.pause_signal.notify_waiters();
        assert!(futures::poll!(&mut wait).is_pending());
        engine.watched.lock().unwrap().remove(&key);
        engine.pause_signal.notify_waiters();
        tokio::time::timeout(Duration::from_secs(1), wait)
            .await
            .expect("a registered watcher must wake when stopped");
    }
}

/// Sync `folder` and surface the result to the UI: a "new mail" toast when
/// genuine arrivals landed in INBOX or a folder opted in to notifications,
/// otherwise a silent refresh.
/// Shared by the IDLE wake path and the post-connect catch-up so both behave
/// identically.
pub(crate) async fn sync_and_notify(
    engine: &Arc<Engine>,
    out: &Writer,
    account: &str,
    folder: &str,
) -> anyhow::Result<()> {
    // An IDLE wake can mean new mail *or* just a flag change (e.g. a message
    // read on another device). UIDNEXT only advances for new arrivals, so
    // compare it across the refresh to tell them apart.
    let is_inbox = folder.eq_ignore_ascii_case("INBOX");
    // Refresh on a separate connection (the IDLE one stays dedicated to IDLE).
    // Bounded and queued like other automatic syncs: every watch refreshes at
    // once after a resume, and a server that stalls must not hold them all up.
    let synced = match sync_background_messages(engine, account, folder, IDLE_LIMIT).await {
        // Paused while queued: the caller sees that for itself.
        Err(err) if err.is::<BackgroundSyncCancelled>() => return Ok(()),
        synced => synced?,
    };

    let arrivals = (!synced.arrivals.is_empty()).then_some(synced.arrivals);
    if let Some(headers) = &arrivals {
        let uids: Vec<u32> = headers.iter().map(|header| header.uid).collect();
        meron_core::mlog!(
            Level::Info,
            "mail.arrivals",
            "{account}/{folder}: {} new, uids={uids:?}",
            uids.len()
        );
    }

    if let Some(headers) = arrivals {
        // Building the detail fetches the arrivals' own bodies (the notification
        // shows a snippet of each); warm the rest of the backlog behind it so the
        // first open of anything else is instant too.
        let detail = new_messages_detail(engine, account, folder, &headers).await;
        spawn_body_prefetch(engine.clone(), account.to_string(), folder.to_string());
        if let Some(detail) = detail {
            emit(out, "mail.newMessages", detail).await;
        }
    } else {
        if !is_inbox {
            spawn_body_prefetch(engine.clone(), account.to_string(), folder.to_string());
        }
        // Flag-only change: refresh the UI silently, no "new mail" toast.
        emit(
            out,
            "mail.synced",
            json!({ "account": account, "folder": folder, "synced": synced.count }),
        )
        .await;
    }
    Ok(())
}

/// One IDLE connection lifecycle: hold a dedicated session on one mailbox, and
/// on each server notification refresh that folder in the store. A server
/// without IDLE is asked for changes over that session instead. One that
/// refuses IDLE sets `idle_refused` and ends this cleanly, to be called again.
/// That holds until a connection was made with it set, which polls for at most
/// [`imap::idle::REFUSED_RETRY`]: the one after tries IDLE again.
pub(crate) async fn idle_once(
    engine: &Arc<Engine>,
    out: &Writer,
    account: &str,
    folder: &str,
    id: u64,
    idle_refused: &mut bool,
) -> anyhow::Result<()> {
    let key = watch_key(account, folder);
    // Declared before the session, so given up only once that is closed.
    let _slot = tokio::select! {
        biased;
        _ = wait_for_watch_stop(engine, account, &key, id) => return Ok(()),
        slot = engine.connection_slots.watch(account) => slot?,
    };
    let (mut session, can_idle) = tokio::select! {
        biased;
        _ = wait_for_watch_stop(engine, account, &key, id) => return Ok(()),
        result = async {
            let creds = engine.ensure_valid_creds(account).await?;
            let mut session = engine.connect(account, &creds).await?;
            session.select(folder).await.with_context(|| format!("SELECT {folder}"))?;
            let can_idle = !*idle_refused && imap::idle::supported(&mut session).await?;
            Ok::<_, anyhow::Error>((session, can_idle))
        } => result?,
    };
    let refused_at = std::mem::take(idle_refused).then(tokio::time::Instant::now);
    meron_core::mlog!(Level::Info, "idle", "{account}/{folder}: connected");
    if !can_idle {
        meron_core::mlog!(
            Level::Info,
            "idle",
            "{account}/{folder}: no IDLE on this server, polling"
        );
    }

    // Catch up before parking in IDLE: the server only pushes notifications for
    // mail that arrives *after* IDLE begins, so anything delivered while we were
    // disconnected (startup, error reconnect, or resume from suspend) would
    // otherwise stay invisible until the next push. Cheap because idle_once is
    // only (re)entered on a fresh connection, not on each 15-min IDLE timeout.
    // Finish persistence and notification together even if stopped mid-sync:
    // dropping the future could lose arrivals after UIDNEXT is saved, or leave
    // an incomplete JSON line on stdout while emit is writing it.
    sync_and_notify(engine, out, account, folder).await?;

    // Mailbox updates the server sends outside the IDLE wait — before IDLE's
    // continuation, or alongside the DONE that ends each 15-minute cycle — are
    // queued here by async-imap, not returned as NewData. Mail that lands in
    // that window is only ever announced there, so it must be read, or the
    // arrival waits for some later push. What SELECT and the catch-up sync
    // covered is already stale.
    let unsolicited = session.unsolicited_responses.clone();
    imap::idle::drain_mailbox_changes(&unsolicited);

    loop {
        if refused_at.is_some_and(|at| at.elapsed() >= imap::idle::REFUSED_RETRY) {
            return Ok(());
        }
        // Only cancel socket work. Checking persistent stop state here also
        // catches stops received during the preceding sync or event write.
        // Unrelated pause signals leave this connection in IDLE.
        let waited = tokio::select! {
            biased;
            _ = wait_for_watch_stop(engine, account, &key, id) => return Ok(()),
            // Drop a socket held across suspend without waiting for DONE.
            _ = engine.resume_signal.notified() => {
                meron_core::mlog!(Level::Info, "idle", "{account}/{folder}: reconnecting after resume");
                return Ok(());
            }
            result = async {
                if !can_idle {
                    tokio::time::sleep(imap::idle::POLL_CYCLE).await;
                    return Ok(Some((session, false)));
                }
                let mut handle = session.idle();
                if !imap::idle::start(&mut handle).await? {
                    return Ok(None);
                }
                // A change announced while IDLE was starting needs no wait.
                let pushed = imap::idle::drain_mailbox_changes(&unsolicited)
                    || imap::idle::wait_for_push(&mut handle, imap::idle::IDLE_CYCLE).await?;
                let session = handle.done().await.context("IDLE done")?;
                Ok::<_, anyhow::Error>(Some((session, pushed)))
            } => result?,
        };
        let Some((next_session, pushed)) = waited else {
            *idle_refused = true;
            return Ok(());
        };
        session = next_session;
        // Drain even after a push, so a change queued with it is not taken
        // for a fresh one next cycle.
        let announced = imap::idle::drain_mailbox_changes(&unsolicited);
        if pushed || announced {
            let how = if pushed {
                "push"
            } else {
                "update outside IDLE"
            };
            meron_core::mlog!(Level::Info, "idle", "{account}/{folder}: woken by {how}");
            sync_and_notify(engine, out, account, folder).await?;
        } else {
            let known = store::get_folder_state(&engine.db.lock().unwrap(), account, folder)
                .ok()
                .flatten();
            let check = imap::idle::missed_arrivals(&mut session, folder, known);
            if tokio::time::timeout(MISSED_CHECK_TIMEOUT, check)
                .await
                .context("missed-mail check timed out")??
            {
                meron_core::mlog!(
                    Level::Info,
                    "idle",
                    "{account}/{folder}: found an unannounced change"
                );
                sync_and_notify(engine, out, account, folder).await?;
            } else {
                meron_core::mlog!(
                    Level::Debug,
                    "idle",
                    "{account}/{folder}: cycle ended quietly"
                );
            }
        }
    }
}
