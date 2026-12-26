//! Request dispatch: routes each method to its domain handler.

mod accounts;
mod actions;
mod backup;
pub(crate) mod caldav;
mod calendar;
pub(crate) mod chat;
mod compose;
mod feeds;
mod folders;
pub(crate) mod google_tasks;
pub(crate) mod messages;
mod oauth;
mod openpgp;
pub(crate) mod scheduled;
pub(crate) mod sync;
mod watch;

use serde_json::Value;
use std::sync::Arc;

use meron_core::changelog;
use meron_core::engine::Engine;
use meron_core::protocol::{Request, ping_response};

use crate::Writer;

pub(crate) async fn dispatch(
    engine: &Arc<Engine>,
    req: &Request,
    out: &Writer,
) -> anyhow::Result<Value> {
    let p = &req.params;
    if crate::sidecar::local::handles(req) {
        return crate::sidecar::local::dispatch(engine, req, out).await;
    }
    let host = CommandHost::new(engine, out);
    if req.method == "scheduled.create" && crate::sidecar::worker::enabled() {
        scheduled::check_room(engine, p)?;
    }
    if meron_core::commands::handles(&req.method) {
        return meron_core::commands::dispatch(engine, &host, &req.method, p).await;
    }
    match req.method.as_str() {
        m if m.starts_with("sync.") => sync::dispatch(engine, req).await,
        "mcp.prepareDelete" => meron_core::mcp_mail::prepare_delete(engine, p.clone()).await,
        "mcp.delete" => meron_core::mcp_mail::delete(engine, p.clone()).await,
        "mcp.organize" => meron_core::mcp_mail::organize(engine, p.clone()).await,
        "mcp.compose" => meron_core::mcp_mail::compose(engine, p),
        "mcp.signatures" => meron_core::mcp_mail::signatures(engine, p),
        "ping" => Ok(ping_response()),
        "worker.accessToken" if crate::sidecar::worker::enabled() => {
            crate::sidecar::worker::access_token(engine, p).await
        }
        // The due reminders, claimed, and when the next is (null: none in a
        // month): the server shows them, a worker coming and going.
        "worker.reminders" if crate::sidecar::worker::enabled() => {
            crate::sidecar::db::run(&engine.db, "worker.reminders", move |db| {
                let (due, next) =
                    meron_core::reminders::take_due(db, meron_core::store::now_unix())?;
                Ok(serde_json::json!({ "due": due, "next": next }))
            })
            .await
        }
        // Which of the reminders named still stand, to show them again.
        "worker.remindersStill" if crate::sidecar::worker::enabled() => {
            let keys: Vec<String> = serde_json::from_value(p["keys"].clone())?;
            crate::sidecar::db::run(&engine.db, "worker.remindersStill", move |db| {
                let still =
                    meron_core::reminders::still_due(db, &keys, meron_core::store::now_unix())?;
                Ok(serde_json::json!({ "keys": still }))
            })
            .await
        }
        "worker.outboxNext" if crate::sidecar::worker::enabled() => scheduled::next(engine),
        "worker.outboxRun" if crate::sidecar::worker::enabled() => {
            scheduled::run_once(engine, out).await
        }
        "worker.feedsRun" if crate::sidecar::worker::enabled() => {
            crate::sidecar::spawn::run_due_feeds(engine, out).await
        }
        "eml.read" => {
            let path = crate::sidecar::params::req_str(p, "path")?;
            let session = crate::sidecar::params::req_str(p, "session")?;
            let message = tokio::task::spawn_blocking(move || {
                meron_core::eml::read(
                    std::path::Path::new(&path),
                    &session,
                    &meron_core::parse::media_root(),
                )
            })
            .await??;
            Ok(serde_json::to_value(message)?)
        }
        "reminders.list" | "reminders.claim" | "reminders.skipPast" | "reminders.acknowledge" => {
            let method = req.method.clone();
            let params = p.clone();
            crate::sidecar::db::run(&engine.db, "reminders.dispatch", move |db| {
                meron_core::reminders::dispatch(db, &method, &params)
            })
            .await
        }

        // Fetch the in-app changelog from the GitHub releases atom feed. The
        // network call runs on the blocking pool.
        "changelog.fetch" => {
            let variant = changelog::Variant::parse(
                p.get("variant")
                    .and_then(Value::as_str)
                    .unwrap_or("desktop"),
            );
            let releases = tokio::task::spawn_blocking(move || changelog::fetch(variant)).await??;
            Ok(releases)
        }

        "translate.tokenGet" => {
            let token = tokio::task::spawn_blocking(meron_core::secrets::load_meronpan_token)
                .await??
                .unwrap_or_default();
            Ok(serde_json::json!({ "token": token }))
        }
        "translate.tokenSet" => {
            let token = p
                .get("token")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            tokio::task::spawn_blocking(move || meron_core::secrets::store_meronpan_token(&token))
                .await??;
            Ok(serde_json::json!({ "ok": true }))
        }
        "translate.tokenDelete" => {
            tokio::task::spawn_blocking(meron_core::secrets::delete_meronpan_token).await??;
            Ok(serde_json::json!({ "ok": true }))
        }

        // The desktop bridge's own, never the page's: a server profile's
        // device token (desktop/server_profiles.go).
        "server.tokenGet" | "server.tokenSet" | "server.tokenDelete" => {
            let profile = p
                .get("profile")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let token = p
                .get("token")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let method = req.method.clone();
            tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
                use meron_core::secrets;
                Ok(match method.as_str() {
                    "server.tokenGet" => serde_json::json!({
                        "token": secrets::load_server_token(&profile)?.unwrap_or_default()
                    }),
                    "server.tokenSet" => {
                        secrets::store_server_token(&profile, &token)?;
                        serde_json::json!({ "ok": true })
                    }
                    _ => {
                        secrets::delete_server_token(&profile)?;
                        serde_json::json!({ "ok": true })
                    }
                })
            })
            .await?
        }

        "oauth.authorizeUrl" | "oauth.exchangeCode" | "oauth.fetchPhoto" | "oauth.mailbox" => {
            oauth::dispatch(req).await
        }

        "backup.export" | "backup.import" => backup::dispatch(engine, req, out).await,

        m if m.starts_with("pgp.") => openpgp::dispatch(engine, req, out).await,

        m if m.starts_with("googleTasks.") => google_tasks::dispatch(engine, req, out).await,
        m if m.starts_with("caldav.") => caldav::dispatch(engine, req, out).await,
        m if m.starts_with("carddav.") => {
            let engine = engine.clone();
            let method = m.to_string();
            let params = p.clone();
            let result = tokio::task::spawn_blocking(move || {
                meron_core::carddav::dispatch(&engine, &method, &params)
            })
            .await??;
            if !matches!(
                m,
                "carddav.accounts"
                    | "carddav.contacts"
                    | "carddav.cardsFor"
                    | "carddav.discoverServer"
                    | "carddav.exportLocal"
            ) {
                crate::emit(out, "carddav.changed", serde_json::json!({})).await;
            }
            Ok(result)
        }

        "account.connect" | "account.remove" | "account.setAvatar" => {
            accounts::dispatch(engine, req, out).await
        }

        "account.addRss" | "account.addRSS" | "rss.exportOpml" | "rss.importOpml"
        | "rss.thread" | "rss.markRead" | "rss.markAllRead" | "rss.markStarred" => {
            feeds::dispatch(engine, req, out).await
        }

        "calendar.previewImport" | "calendar.importIcs" | "calendar.exportIcs" => {
            calendar::dispatch(engine, req, out).await
        }

        "folders.list"
        | "folders.create"
        | "folders.delete"
        | "folders.rename"
        | "folders.setNotify"
        | "messages.emptyFolder" => folders::dispatch(engine, req, out).await,

        // The shared thread lists under the core's own parameter names.
        "messages.recent" => meron_core::commands::recent(engine, &host, p).await,
        "messages.unifiedRecent" => meron_core::commands::unified_recent(engine, &host, p).await,
        "starred.items"
        | "messages.stillUnread"
        | "messages.sync"
        | "messages.read"
        | "messages.thread"
        | "messages.threadHeaders" => messages::dispatch(engine, req, out).await,

        "send"
        | "save_draft"
        | "discard_draft"
        | "messages.saveRaw"
        | "messages.exportUids"
        | "messages.saveRawBatch" => compose::dispatch(engine, req, out).await,

        "messages.markRead"
        | "messages.markStarred"
        | "messages.setTags"
        | "tags.replace"
        | "messages.delete"
        | "messages.move"
        | "messages.archive"
        | "messages.copy"
        | "messages.markAllRead"
        | "messages.markAllReadUnified" => actions::dispatch(engine, req, out).await,

        "tags.list" | "rules.list" | "rules.targets" | "rules.set" | "rules.create"
        | "rules.update" | "rules.delete" | "rules.matches" | "rules.run" | "rules.status"
        | "rules.stop" | "rules.parse" | "rules.source" | "rules.test" | "rules.create_many" => {
            messages::dispatch(engine, req, out).await
        }

        "watch.start" | "watch.stop" | "system.resumed" => watch::dispatch(engine, req, out).await,

        other => Err(anyhow::anyhow!("unknown method: {other}")),
    }
}

/// The sidecar's side of the shared frontend commands: refreshes report
/// through its events.
pub(crate) struct CommandHost {
    engine: Arc<Engine>,
    out: Writer,
}

impl CommandHost {
    pub(crate) fn new(engine: &Arc<Engine>, out: &Writer) -> Self {
        Self {
            engine: engine.clone(),
            out: out.clone(),
        }
    }
}

impl meron_core::commands::CommandHost for CommandHost {
    fn refresh_folders(&self, account: &str) {
        crate::sidecar::spawn::spawn_folder_sync(
            self.engine.clone(),
            self.out.clone(),
            account.to_string(),
        );
    }
    fn refresh_messages(&self, account: &str, folder: &str, limit: u32) {
        crate::sidecar::spawn::spawn_message_sync(
            self.engine.clone(),
            self.out.clone(),
            account.to_string(),
            folder.to_string(),
            limit,
        );
    }
    fn refresh_feeds(&self, account: &str) {
        crate::sidecar::spawn::spawn_rss_sync(
            self.engine.clone(),
            self.out.clone(),
            account.to_string(),
        );
    }
    fn fill_thread_gaps(&self, account: &str, thread_key: &str) {
        crate::sidecar::spawn::maybe_spawn_fill_thread_gaps(
            &self.engine,
            &self.out,
            account,
            thread_key,
        );
    }
    fn sent(&self, account: String, raw: Vec<u8>) {
        compose::finish_sent(&self.engine, &self.out, account, raw);
    }
    fn sent_and_filed(
        &self,
        account: String,
        raw: Vec<u8>,
    ) -> futures::future::BoxFuture<'static, ()> {
        let (done, filed) = tokio::sync::oneshot::channel();
        compose::finish_sent_then(&self.engine, &self.out, account, raw, |_| async {
            let _ = done.send(());
        });
        Box::pin(async {
            let _ = filed.await;
        })
    }
    fn outbox_changed(&self) {
        let out = self.out.clone();
        tokio::spawn(
            async move { crate::emit(&out, "scheduled.changed", serde_json::json!({})).await },
        );
    }
    fn tasks_changed(&self, command: &str) {
        let out = self.out.clone();
        let detail = serde_json::json!({ "method": command });
        tokio::spawn(async move { crate::emit(&out, "tasks.changed", detail).await });
    }
    fn sync_calendars(&self, calendars: Option<Vec<String>>) {
        match calendars {
            Some(calendars) => caldav::spawn_sync_for_calendars(
                &self.engine,
                &self.out,
                &calendars.iter().map(String::as_str).collect::<Vec<_>>(),
            ),
            None => caldav::spawn_sync(self.engine.clone(), self.out.clone(), None),
        }
    }
    fn sync_google_tasks(&self) {
        google_tasks::spawn_sync(self.engine.clone(), self.out.clone());
    }
    fn calendar_changed(&self, command: &str) {
        let out = self.out.clone();
        let detail = serde_json::json!({ "method": command });
        tokio::spawn(async move { crate::emit(&out, "calendar.changed", detail).await });
    }
    fn serves_many_frontends(&self) -> bool {
        crate::sidecar::worker::enabled()
    }
    fn folder_notify_changed(&self, account: &str, folder: &str, enabled: bool) {
        use crate::sidecar::idle::{start_notify_folder_watches, stop_idle_watch, view_watches};
        // INBOX is always watched, whatever the flag says; a folder a view
        // (a kanban column showing it) still wants stays watched too.
        if !enabled && !folder.eq_ignore_ascii_case("INBOX") && !view_watches(account, folder) {
            stop_idle_watch(&self.engine, account, folder);
        }
        // The first few opted in are watched over IDLE and the rest polled
        // (`store::notify_folder_plan`); a change may move one between them.
        if !self.engine.is_paused(account) {
            start_notify_folder_watches(&self.engine, &self.out, account);
        }
    }
    fn folders_gone(&self, account: &str, folders: &[String]) {
        use crate::sidecar::idle::{set_view_watch, start_notify_folder_watches, stop_idle_watch};
        // A watcher would only fail to SELECT a folder that is gone and
        // reconnect forever.
        for folder in folders {
            set_view_watch(account, folder, false);
            stop_idle_watch(&self.engine, account, folder);
        }
        // One opted in may have freed a live slot.
        if !folders.is_empty() && !self.engine.is_paused(account) {
            start_notify_folder_watches(&self.engine, &self.out, account);
        }
    }
    fn account_resumed(&self, account: &str) {
        use crate::sidecar::idle::{start_idle_watch, start_notify_folder_watches};
        // A worker watches no folder: its mail syncs when the user asks.
        if crate::sidecar::worker::enabled() {
            return;
        }
        // Restart the IDLE watcher (deduped) and warm the inbox.
        if start_idle_watch(
            self.engine.clone(),
            self.out.clone(),
            account.to_string(),
            "INBOX".to_string(),
        ) {
            meron_core::engine::spawn_body_prefetch(
                self.engine.clone(),
                account.to_string(),
                "INBOX".to_string(),
            );
        }
        start_notify_folder_watches(&self.engine, &self.out, account);
    }
    fn reads_local_files(&self) -> bool {
        // A worker's requests come from a browser through the gateway; the
        // desktop's from its own bridge, which resolves the composer's files.
        !crate::sidecar::worker::enabled()
    }
    fn thread_bodies_fetched(&self, account: &str) -> meron_core::thread_read::BodiesFetchedHook {
        // The desktop frontend already answers `mail.synced` by re-reading the
        // open thread.
        let out = self.out.clone();
        let account = account.to_string();
        Box::new(move || {
            let out = out.clone();
            let account = account.clone();
            tokio::spawn(async move {
                crate::emit(
                    &out,
                    "mail.synced",
                    serde_json::json!({ "account": account, "folder": "inbox", "synced": 0 }),
                )
                .await;
            });
        })
    }
}

#[cfg(test)]
mod contract_tests;

#[cfg(test)]
mod contention_tests {
    use super::*;
    use meron_core::{engine::EngineHost, imap, secrets, store};
    use std::time::{Duration, Instant};

    struct Host;
    impl EngineHost for Host {
        fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
            store::open_at(":memory:")
        }
        fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut imap::Creds) {}
        fn store_secret(
            &self,
            _: &rusqlite::Connection,
            _: &str,
            _: &secrets::Secrets,
        ) -> anyhow::Result<()> {
            Ok(())
        }
    }

    // One runtime worker makes any synchronous DB wait observable. The holder
    // has a fallback deadline so a regression fails rather than deadlocking.
    #[tokio::test(flavor = "current_thread")]
    async fn cached_startup_reads_do_not_block_ping_or_responses() {
        let engine = Arc::new(Engine::new(Box::new(Host)).unwrap());
        let db = engine.db.clone();
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            let _guard = db.lock().unwrap();
            locked_tx.send(()).unwrap();
            let _ = release_rx.recv_timeout(Duration::from_secs(2));
        });
        locked_rx.recv().unwrap();
        let out = Arc::new(tokio::sync::Mutex::new(tokio::io::stdout()));
        let mut reads = Vec::new();
        let started = Instant::now();
        // Refresh scheduling must also return immediately while the DB is held.
        crate::sidecar::spawn::spawn_message_sync(
            engine.clone(),
            out.clone(),
            "test".into(),
            "INBOX".into(),
            50,
        );
        crate::sidecar::spawn::spawn_rss_sync(engine.clone(), out.clone(), "test".into());
        crate::sidecar::spawn::spawn_folder_sync(engine.clone(), out.clone(), "test".into());
        for (method, params) in [
            ("tasks.lists", serde_json::json!({})),
            ("tasks.items", serde_json::json!({"list_id":"test"})),
            (
                "folders.list",
                serde_json::json!({"account":"test", "refresh":true}),
            ),
            (
                "messages.recent",
                serde_json::json!({"account":"test", "refresh":true}),
            ),
            ("account.list", serde_json::json!({})),
            ("reminders.list", serde_json::json!({})),
        ] {
            let engine = engine.clone();
            let out = out.clone();
            reads.push(tokio::spawn(async move {
                dispatch(
                    &engine,
                    &Request {
                        id: 1,
                        method: method.into(),
                        params,
                    },
                    &out,
                )
                .await
            }));
        }
        tokio::task::yield_now().await;
        let ping = dispatch(
            &engine,
            &Request {
                id: 2,
                method: "ping".into(),
                params: serde_json::json!({}),
            },
            &out,
        )
        .await
        .unwrap();
        crate::respond(&out, 2, ping).await;
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "DB waits stalled the runtime"
        );
        assert!(reads.iter().all(|read| !read.is_finished()));
        release_tx.send(()).unwrap();
        for read in reads {
            read.await.unwrap().unwrap();
        }
        holder.join().unwrap();
    }
}
