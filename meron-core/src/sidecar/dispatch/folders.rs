use serde_json::{Value, json};
use std::sync::Arc;

use meron_core::engine::Engine;
use meron_core::mail_model;
use meron_core::protocol::Request;

use crate::Writer;
use crate::sidecar::params::*;
use crate::sidecar::spawn::*;

/// Handle folder listing and management: `folders.*`, `messages.emptyFolder`.
pub(crate) async fn dispatch(
    engine: &Arc<Engine>,
    req: &Request,
    out: &Writer,
) -> anyhow::Result<Value> {
    let p = &req.params;
    let host = super::CommandHost::new(engine, out);
    match req.method.as_str() {
        // Cache-only (instant). When refresh != false, also kicks a background
        // sync that emits mail.synced; event-driven reloads pass refresh:false to
        // avoid a sync→event→reload loop.
        // Mail and feed accounts answer alike, routed by the account's engine.
        "folders.list" => {
            let account = req_str(p, "account")?;
            let (folders, rss_account) =
                meron_core::commands::read_folders(engine, &account).await?;
            if !rss_account && p.get("refresh").and_then(Value::as_bool).unwrap_or(true) {
                spawn_folder_sync(engine.clone(), out.clone(), account);
            }
            Ok(json!(mail_model::FolderList { folders }))
        }

        "folders.create" => meron_core::commands::create_folder(engine, p).await,
        "folders.setNotify" => meron_core::commands::set_folder_notify(engine, &host, p),
        "folders.delete" => meron_core::commands::delete_folder(engine, &host, p).await,
        "folders.rename" => meron_core::commands::rename_folder(engine, &host, p).await,
        "messages.emptyFolder" => meron_core::commands::empty_folder(engine, p).await,

        other => Err(anyhow::anyhow!("unknown method: {other}")),
    }
}
