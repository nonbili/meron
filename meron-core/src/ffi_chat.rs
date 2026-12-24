//! The chat accounts of a mobile app. They are connected while it is on screen,
//! while its host keeps it alive to receive messages, and for as long as a
//! command from a notification takes. At other times the system would only
//! freeze the connections.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::OnceCell;

use crate::chat::accounts::Accounts;
use crate::chat::service::{BuiltIn, Chats, News};
use crate::commands::chat::run as run_command;
use crate::ffi::emit_event;
use crate::log::Level;

/// How long messages may take to go out once the app has left the screen.
const FINISH: Duration = Duration::from_secs(20);
/// Nothing new for this long means that an account has caught up.
const QUIET: Duration = Duration::from_secs(5);
const CATCH_UP_AT_MOST: u64 = 60;

/// A process has one store, so it has one set of accounts.
static CHATS: OnceCell<Arc<Chats>> = OnceCell::const_new();
/// Held while they are told to sleep or wake, which takes a moment.
static SETTLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static WANTED: Mutex<Wanted> = Mutex::new(Wanted {
    foreground: false,
    watched: false,
});
/// Commands under way.
static VISITS: AtomicUsize = AtomicUsize::new(0);
static LAST_NEWS: Mutex<Option<Instant>> = Mutex::new(None);

struct Wanted {
    foreground: bool,
    /// Whether the host keeps the app alive for messages.
    watched: bool,
}

fn awake() -> bool {
    let wanted = WANTED.lock().unwrap_or_else(|err| err.into_inner());
    wanted.foreground || wanted.watched || VISITS.load(Ordering::SeqCst) > 0
}

/// Keeps the accounts connected for as long as it is there.
struct Visit;

impl Visit {
    fn new() -> Self {
        VISITS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        VISITS.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn chats(data_dir: &str) -> Result<&'static Arc<Chats>> {
    CHATS
        .get_or_try_init(|| async {
            let key = crate::protocol::mobile_db_key().context("chat needs an encrypted store")?;
            let accounts = Accounts::open(Path::new(data_dir).join("chat"), key)?.with_late_news();
            let data_dir = data_dir.to_string();
            // One thread, so that events keep their order: a host may take its
            // time with one.
            let (news, incoming) = std::sync::mpsc::channel::<News>();
            std::thread::Builder::new()
                .name("meron-chat-news".into())
                .spawn(move || {
                    for news in incoming {
                        let is_quiet = || {
                            let db = crate::ffi::mobile_db(&data_dir);
                            db.is_ok_and(|db| crate::quiet_hours::active(&db))
                        };
                        let (name, detail) = news.event(is_quiet);
                        emit_event(name, detail);
                    }
                })?;
            let listener = Arc::new(move |event| {
                *LAST_NEWS.lock().unwrap_or_else(|err| err.into_inner()) = Some(Instant::now());
                let _ = news.send(event);
            });
            Chats::start_as(accounts, Box::new(BuiltIn), listener, !awake()).await
        })
        .await
}

/// Connect or let go, whichever is wanted by now.
async fn settle(chats: &Chats) {
    let _settling = SETTLING.lock().await;
    chats.set_asleep(!awake()).await;
}

/// Sleep unless something wants the accounts awake, once what the user sent is
/// out.
async fn wind_down(chats: &Chats) {
    if !awake() {
        chats.sends_done(FINISH).await;
        settle(chats).await;
    }
}

/// The app came on screen, or left it.
pub(crate) fn set_foreground(runtime: &tokio::runtime::Runtime, data_dir: &str, foreground: bool) {
    WANTED
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .foreground = foreground;
    let data_dir = data_dir.to_string();
    runtime.spawn(async move {
        if !foreground {
            if let Some(chats) = CHATS.get() {
                wind_down(chats).await;
            }
            return;
        }
        let started = CHATS.initialized();
        match chats(&data_dir).await {
            Ok(chats) => settle(chats).await,
            Err(err) => crate::mlog!(Level::Warn, "chat", "{err:#}"),
        }
        if !started {
            // A window that asked before now may have been told there are none.
            emit_event("chat.changed", json!({ "account_id": "", "chat_ids": [] }));
        }
    });
}

/// The `chat.*` commands, and two that only a mobile host has: `chat.watch`
/// (`{"on": bool}`) keeps the accounts connected while the app isn't on screen,
/// and `chat.catchUp` (`{"seconds": n}`) connects them until they have what is
/// new.
pub(crate) async fn run(data_dir: &str, command: &str, params: &Value) -> Result<Value> {
    if command == "chat.watch" {
        let on = params.get("on").and_then(Value::as_bool).unwrap_or(false);
        WANTED.lock().unwrap_or_else(|err| err.into_inner()).watched = on;
        match on {
            true => settle(chats(data_dir).await?).await,
            false => {
                if let Some(chats) = CHATS.get() {
                    settle(chats).await;
                }
            }
        }
        return Ok(json!({ "ok": true }));
    }
    let visit = Visit::new();
    let chats = match chats(data_dir).await {
        Ok(chats) => chats,
        // As where chat isn't available.
        Err(err) if command == "chat.accounts" => {
            crate::mlog!(Level::Warn, "chat", "{err:#}");
            let none = crate::chat::view::ChatAccounts::default();
            return Ok(serde_json::to_value(none)?);
        }
        Err(err) => return Err(err),
    };
    // What is only read needs no connection.
    let reads = matches!(
        command,
        "chat.accounts" | "chat.list" | "chat.messages" | "chat.search"
    );
    if !reads {
        settle(chats).await;
    }
    let done = match command {
        "chat.catchUp" => {
            let seconds = params.get("seconds").and_then(Value::as_u64).unwrap_or(25);
            catch_up(chats, Duration::from_secs(seconds.min(CATCH_UP_AT_MOST))).await?;
            Ok(json!({ "ok": true }))
        }
        _ => run_command(chats, command, params).await,
    };
    drop(visit);
    if !reads {
        wind_down(chats).await;
    }
    done
}

async fn catch_up(chats: &Chats, limit: Duration) -> Result<()> {
    let accounts = chats.accounts().await?;
    if accounts.iter().all(|account| account.paused) {
        return Ok(());
    }
    let began = Instant::now();
    while began.elapsed() < limit {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let last = *LAST_NEWS.lock().unwrap_or_else(|err| err.into_inner());
        // Connecting takes a moment before anything comes.
        let quiet = last.map_or(began, |last| last.max(began)).elapsed();
        if quiet >= QUIET && began.elapsed() >= QUIET * 2 {
            break;
        }
    }
    Ok(())
}
