//! Runs the chat accounts, and tells the frontend what happens in them. Their
//! commands are the shared ones (`meron_core::commands`).

use std::sync::Arc;

use meron_core::chat::accounts::Accounts;
use meron_core::chat::service::{BuiltIn, Chats, News};
use meron_core::engine::Engine;

use crate::Writer;

/// Start every chat account. Mail goes on without them if that fails.
pub(crate) async fn start(engine: Arc<Engine>, out: Writer) {
    if let Err(err) = try_start(&engine, &out).await {
        meron_core::elog!("chat: {err:#}");
    }
}

async fn try_start(engine: &Engine, out: &Writer) -> anyhow::Result<()> {
    // Waits for the keychain.
    let accounts = tokio::task::spawn_blocking(Accounts::open_profile).await??;
    // One task, so that events keep their order.
    let (news, mut incoming) = tokio::sync::mpsc::unbounded_channel::<News>();
    let writer = out.clone();
    let db = engine.db.clone();
    tokio::spawn(async move {
        while let Some(news) = incoming.recv().await {
            let is_quiet = || meron_core::quiet_hours::active(&db.lock().unwrap());
            let (name, detail) = news.event(is_quiet);
            crate::emit(&writer, name, detail).await;
        }
    });
    let listener = Arc::new(move |event| {
        let _ = news.send(event);
    });
    let proxy = meron_core::proxy::changes();
    let chats = Chats::start(accounts, Box::new(BuiltIn), listener.clone()).await?;
    chats.follow_proxy(proxy);
    let _ = engine.chats.set(chats);
    // A window that asked before now was told there are none.
    listener(News::Changed {
        account: String::new(),
        chats: Vec::new(),
    });
    Ok(())
}
