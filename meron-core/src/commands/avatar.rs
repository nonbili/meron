//! `avatar.resolve`: a sender's picture (`email`, at `size` pixels), from
//! Gravatar or else their domain's icon, kept in the host's attachment
//! folder. No picture is an empty `src`.

use serde_json::Value;
use std::sync::Arc;

use crate::engine::Engine;

pub(super) async fn resolve(engine: &Arc<Engine>, params: &Value) -> anyhow::Result<Value> {
    let params = params.clone();
    let media_root = engine.host.media_root();
    // Downloads block: off the async threads.
    let image =
        tokio::task::spawn_blocking(move || crate::avatar::resolve_in(&params, &media_root))
            .await?;
    Ok(serde_json::to_value(image)?)
}
