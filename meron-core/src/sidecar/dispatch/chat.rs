//! Runs the chat accounts, and tells the frontend what happens in them. Their
//! commands are the shared ones (`meron_core::commands`).

use serde_json::json;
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
    let (news, mut incoming) = tokio::sync::mpsc::unbounded_channel();
    let writer = out.clone();
    let db = engine.db.clone();
    tokio::spawn(async move {
        while let Some(news) = incoming.recv().await {
            let (name, detail) = match news {
                News::Changed { account, chats } => (
                    "chat.changed",
                    json!({ "account_id": account, "chat_ids": chats }),
                ),
                News::Arrived {
                    account,
                    chat,
                    title,
                    count,
                    message,
                    sender,
                    text,
                    kind,
                } => (
                    "chat.arrived",
                    json!({
                        "account_id": account, "chat_id": chat, "title": title, "count": count,
                        "message_id": message, "sender": sender, "text": text, "kind": kind,
                        "quiet": meron_core::quiet_hours::active(&db.lock().unwrap()),
                    }),
                ),
                News::Settled {
                    account,
                    chat,
                    left,
                } => (
                    "chat.settled",
                    json!({ "account_id": account, "chat_id": chat, "left": left }),
                ),
                News::Typing {
                    account,
                    chat,
                    name,
                } => (
                    "chat.typing",
                    json!({ "account_id": account, "chat_id": chat, "name": name }),
                ),
                News::Refused {
                    account,
                    chat,
                    text,
                    reason,
                } => (
                    "chat.refused",
                    json!({
                        "account_id": account, "chat_id": chat, "text": text, "reason": reason,
                    }),
                ),
            };
            crate::emit(&writer, name, detail).await;
        }
    });
    let listener = Arc::new(move |event| {
        let _ = news.send(event);
    });
    let chats = Chats::start(accounts, Box::new(BuiltIn), listener.clone()).await?;
    let _ = engine.chats.set(chats);
    // A window that asked before now was told there are none.
    listener(News::Changed {
        account: String::new(),
        chats: Vec::new(),
    });
    Ok(())
}
