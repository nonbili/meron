use serde_json::Value;
use std::sync::Arc;

use meron_core::engine::Engine;
use meron_core::protocol::Request;

use crate::Writer;

/// Handle message flag and placement changes: read, starred, delete, move, copy.
pub(crate) async fn dispatch(
    engine: &Arc<Engine>,
    req: &Request,
    _out: &Writer,
) -> anyhow::Result<Value> {
    let p = &req.params;
    match req.method.as_str() {
        // The shared marks under the core's own parameter names.
        "messages.markRead" => meron_core::commands::mark_read(engine, p).await,
        "messages.markStarred" => meron_core::commands::mark_starred(engine, p).await,

        "messages.setTags" => meron_core::commands::set_tags(engine, p).await,
        "tags.replace" => meron_core::commands::replace_tag(engine, p),

        "messages.delete" => meron_core::commands::delete_messages(engine, p).await,

        "messages.move" => meron_core::commands::move_messages(engine, p).await,

        "messages.archive" => meron_core::commands::archive_messages(engine, p).await,

        "messages.copy" => meron_core::commands::copy_messages(engine, p).await,

        "messages.markAllRead" => meron_core::commands::mark_all_read(engine, p).await,

        "messages.markAllReadUnified" => {
            meron_core::commands::mark_all_read_unified(engine, p).await
        }

        other => Err(anyhow::anyhow!("unknown method: {other}")),
    }
}
