//! A feed account's subscriptions: adding one (`rss.addFeed`), taking it
//! away (`rss.removeFeed`), moving it to another feed account
//! (`rss.moveFeed`), and its name (`rss.renameFeed`), folder
//! (`rss.setFeedFolder`) and settings (`rss.feedSettings`). A missing
//! string reads as an empty one, which each says it can't use.

use serde_json::Value;
use std::sync::Arc;

use super::{
    RssAddFeedParams, RssFeedParams, RssFeedSettingsParams, RssMoveFeedParams, RssRenameFeedParams,
    RssSetFeedFolderParams, parse,
};
use crate::engine::Engine;
use crate::rss;

pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    command: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    match command {
        "rss.addFeed" => {
            let p: RssAddFeedParams = parse(command, p)?;
            let engine = engine.clone();
            // It fetches the feed first, which takes a while.
            tokio::task::spawn_blocking(move || {
                rss::add_feed(
                    &engine.db,
                    &p.account_id,
                    &p.feed_url,
                    p.folder.as_deref(),
                    p.settings,
                )
            })
            .await?
        }
        "rss.removeFeed" => {
            let p: RssFeedParams = parse(command, p)?;
            rss::remove_feed(&engine.db.lock().unwrap(), &p.thread_id)
        }
        "rss.moveFeed" => {
            let p: RssMoveFeedParams = parse(command, p)?;
            let target = match p.target_account_id.as_str() {
                "" => &p.target_account,
                target => target,
            };
            rss::move_feed(
                &engine.db.lock().unwrap(),
                &p.thread_id,
                target,
                p.folder.as_deref(),
            )
        }
        "rss.renameFeed" => {
            let p: RssRenameFeedParams = parse(command, p)?;
            rss::rename_feed(&engine.db.lock().unwrap(), &p.thread_id, &p.title)
        }
        "rss.setFeedFolder" => {
            let p: RssSetFeedFolderParams = parse(command, p)?;
            rss::set_feed_folder(&engine.db.lock().unwrap(), &p.thread_id, &p.folder)
        }
        "rss.feedSettings" => {
            let p: RssFeedSettingsParams = parse(command, p)?;
            if p.thread_id.is_empty() {
                anyhow::bail!("thread_id required");
            }
            rss::feed_settings_of(&engine.db.lock().unwrap(), &p.thread_id, p.settings)
        }
        other => Err(anyhow::anyhow!("unknown command: {other}")),
    }
}
