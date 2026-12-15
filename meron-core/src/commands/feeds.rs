//! A feed account's subscriptions: adding one (`rss.addFeed`), taking it
//! away (`rss.removeFeed`), moving it to another feed account
//! (`rss.moveFeed`), and its name (`rss.renameFeed`), folder
//! (`rss.setFeedFolder`) and settings (`rss.feedSettings`). A missing
//! string reads as an empty one, which each says it can't use.

use serde_json::Value;
use std::sync::Arc;

use super::str_param;
use crate::engine::Engine;
use crate::rss;

pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    command: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    let thread_id = str_param(p, "thread_id");
    match command {
        "rss.addFeed" => {
            let account = str_param(p, "account_id").to_string();
            let feed_url = str_param(p, "feed_url").to_string();
            // The folder to file it in; absent keeps a re-added feed's own.
            let folder = p.get("folder").and_then(Value::as_str).map(str::to_string);
            let settings = rss::FeedSettings::from_params(p)?;
            let engine = engine.clone();
            // It fetches the feed first, which takes a while.
            tokio::task::spawn_blocking(move || {
                rss::add_feed(&engine.db, &account, &feed_url, folder.as_deref(), settings)
            })
            .await?
        }
        "rss.removeFeed" => rss::remove_feed(&engine.db.lock().unwrap(), thread_id),
        "rss.moveFeed" => {
            let target = match str_param(p, "target_account_id") {
                "" => str_param(p, "target_account"),
                target => target,
            };
            // Absent: the feed keeps its folder within the account, and has
            // none in another.
            let folder = p.get("folder").and_then(Value::as_str);
            rss::move_feed(&engine.db.lock().unwrap(), thread_id, target, folder)
        }
        // An empty title restores the feed's own.
        "rss.renameFeed" => {
            rss::rename_feed(&engine.db.lock().unwrap(), thread_id, str_param(p, "title"))
        }
        // An empty folder files it in none.
        "rss.setFeedFolder" => rss::set_feed_folder(
            &engine.db.lock().unwrap(),
            thread_id,
            str_param(p, "folder"),
        ),
        // Without `settings`, the feed's own are read.
        "rss.feedSettings" => rss::feed_settings(&engine.db.lock().unwrap(), p),
        other => Err(anyhow::anyhow!("unknown command: {other}")),
    }
}
