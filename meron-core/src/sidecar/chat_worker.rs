//! Chat mode of a worker (`MERON_WORKER=1`, `MERON_WORKER_CHAT=1`): one user's
//! chat accounts on a multi-user server. Unlike a mail worker it stays for as
//! long as the user has chat accounts, as their services only tell what is new
//! to who is connected. It has the folder `chat` beside the user's mail store to
//! itself, and of its bootstrap takes the store's key and the guard.
//!
//! It answers `chat.*` alone, and offers only the services whose connections
//! all go through the host (`net_broker`): a sandbox lets it make none.

use std::sync::Arc;
use std::time::Duration;

use meron_core::chat::accounts::Accounts;
use meron_core::chat::service::{BuiltIn, Chats, News, Only};
use meron_core::protocol::{Request, ready_event};
use meron_core::store;

use crate::{StdinLines, Writer, emit, respond, respond_error};

/// What it was asked may take this long to finish once stdin closes. What is
/// still to be sent is kept, and goes when the next one starts.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// A sign-in nobody went on with for this long is given up. Whoever closed the
/// page couldn't say so, and the process stays while there is one.
const SIGN_IN_IDLE: Duration = Duration::from_secs(30 * 60);

pub(super) fn enabled() -> bool {
    std::env::var_os("MERON_WORKER_CHAT").is_some_and(|value| value == "1")
}

pub(super) async fn run(out: Writer, mut lines: StdinLines, key: Option<String>) {
    let chats = match start(&out, key).await {
        Ok(chats) => chats,
        Err(err) => return super::worker::fatal(&out, &format!("chat: {err:#}")).await,
    };
    emit(&out, "ready", ready_event()).await;
    let signing_in = chats.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            signing_in.expire_sign_ins(SIGN_IN_IDLE).await;
        }
    });
    let mut tasks = tokio::task::JoinSet::new();
    while let Ok(Some(line)) = lines.next_line().await {
        while tasks.try_join_next().is_some() {}
        let Ok(request) = serde_json::from_str::<Request>(&line) else {
            continue;
        };
        let (chats, out) = (chats.clone(), out.clone());
        tasks.spawn(async move {
            if !request.method.starts_with("chat.") {
                return respond_error(&out, request.id, "not available in a chat worker").await;
            }
            match meron_core::commands::run_chat(&chats, &request.method, &request.params).await {
                Ok(value) => respond(&out, request.id, value).await,
                Err(err) => respond_error(&out, request.id, &format!("{err:#}")).await,
            }
        });
    }
    let _ = tokio::time::timeout(DRAIN_TIMEOUT, async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
    // Its connections would keep the runtime from ending.
    std::process::exit(0);
}

async fn start(out: &Writer, key: Option<String>) -> anyhow::Result<Arc<Chats>> {
    let key = key.ok_or_else(|| anyhow::anyhow!("needs an encrypted store"))?;
    // What came while the server was down is still news.
    let accounts = Accounts::open(store::app_dir().join("chat"), key.clone())?.with_late_news();
    // One task, so that events keep their order.
    let (news, mut incoming) = tokio::sync::mpsc::unbounded_channel::<News>();
    let writer = out.clone();
    tokio::spawn(async move {
        while let Some(news) = incoming.recv().await {
            let (name, detail) = news.event(|| in_quiet_hours(&key));
            emit(&writer, name, detail).await;
        }
    });
    let listener = Arc::new(move |event| {
        let _ = news.send(event);
    });
    let services = Only(BuiltIn, &[meron_core::chat::matrix::SERVICE]);
    Chats::start(accounts, Box::new(services), listener).await
}

/// Whether the user's quiet hours are on, as their mail store has them. Only
/// read, and opened anew: the store is the mail worker's.
fn in_quiet_hours(key: &str) -> bool {
    let active = || -> rusqlite::Result<bool> {
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        let conn = rusqlite::Connection::open_with_flags(store::store_path(), flags)?;
        conn.busy_timeout(Duration::from_secs(2))?;
        conn.pragma_update(None, "key", format!("x'{key}'"))?;
        Ok(meron_core::quiet_hours::active(&conn))
    };
    active().unwrap_or(false)
}
