//! RSS/Atom engine: feed fetch (blocking `ureq`), parsing (`feed-rs`), HTML feed
//! discovery + text cleaning (`scraper`), and persistence into the shared unified
//! tables (`accounts`, `subscriptions`, `messages`).
//!
//! Ported from the bridge's former Go `RSSStore`. Identity hashing (account id,
//! subscription id, item key) mirrors the Go implementation byte-for-byte —
//! sha256, first 12 bytes, URL-safe base64 without padding — so feeds and items
//! imported from the old `rss.sqlite` keep stable keys and don't duplicate on the
//! next sync.
//!
//! Read paths return final bridge-shaped `Message`/`Folder` JSON (the desktop
//! bridge passes them straight through), unlike the mail path which returns raw
//! rows the bridge formats.

use anyhow::{Result, anyhow};
use base64::Engine as _;
use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Instant;

use crate::mail_model::ThreadCard;
use crate::search_query::{SearchQuery, local_midnight};
use crate::store::{self, RssItemExtra};
use crate::thread_read::ThreadMessage;

mod article;
mod settings;
pub use settings::{
    FeedSettings, account_retention_limit, feed_settings, feed_settings_of, set_account_retention,
};
use settings::{read_metadata, retain_feed_items, skip_pruned_items, write_settings};

mod fetch;
#[cfg(test)]
use fetch::discover_feed_url;
use fetch::fetch_feed;
mod parse;
#[cfg(test)]
use parse::{clean_feed_text, extract_image_urls, extract_video_urls, parse_item};
use parse::{image_filename, image_mime, parse_items, text_content, video_mime};
mod icon;
mod media;
#[cfg(test)]
use media::sniff_image_ext;
use media::{cache_feed_images, keeps_images, key_is_image, prune_feed_media};

const RSS_FOLDER_ID: &str = "inbox";
const DEFAULT_RSS_ACCOUNT_TITLE: &str = "RSS";
/// The subscription id of an account's Inbox "All" thread: one timeline of the
/// items of every feed of the account, in any folder, listed above those
/// feeds. Real subscription ids are `feed-<hash>`, so this never names a feed.
const ALL_FEEDS_SUB_ID: &str = "all";
/// Which feeds an "All" thread holds: the enabled feeds of account `?1` in
/// folder `?2`, or in any folder (the Inbox's) when `?2` is NULL. Over
/// `messages m` joined to `subscriptions s`; the join leaves out any account
/// that is not RSS.
const ALL_FEEDS_SCOPE_SQL: &str =
    "m.account = ?1 AND s.enabled = 1 AND (?2 IS NULL OR s.folder = ?2)";
/// The rows of an "All" thread, bound as [`ALL_FEEDS_SCOPE_SQL`].
const ALL_FEEDS_ITEMS_SQL: &str = "SELECT m.rowid FROM messages m
     JOIN subscriptions s ON s.account = m.account AND s.id = m.folder
    WHERE m.account = ?1 AND s.enabled = 1 AND (?2 IS NULL OR s.folder = ?2)";

/// A subscription as needed for sync and presentation.
struct Subscription {
    id: String,
    account: String,
    url: String,
    etag: String,
    last_modified: String,
}

struct ParsedItem {
    item_key: String,
    title: String,
    unread: bool,
    /// Raw HTML body of the entry (content, else summary), for the reader's HTML
    /// mode. `None` when the feed gave no HTML. Stored in message `json`.
    content_html: Option<String>,
    extra: RssItemExtra,
}

/// A feed entry that landed in the store for the first time during a sync.
/// Carries everything a "new items" notification needs, so callers never have to
/// guess from the store which item triggered the sync — an item's `date` is its
/// *published* date, so the newest arrival is often not the newest-dated row.
pub struct NewItem {
    /// Subscription id, which is both the item's `folder` and the feed thread's
    /// key (`<account>#rss#<sub>`) that a notification tap should open.
    pub subscription_id: String,
    /// The entry's stable key (its guid/link hash). A feed is one thread, so the
    /// subscription id does not tell two of its entries apart — this does, and
    /// it is what keeps two same-titled arrivals from sharing a notification.
    pub item_key: String,
    /// The feed's display title, used as the notification's "sender".
    pub feed_title: String,
    pub title: String,
    /// Body snippet for the notification, empty when the entry carried no text.
    pub preview: String,
    /// Item date as epoch seconds, matching the stored `date` column.
    pub date: i64,
}

// ---- Public API -------------------------------------------------------------

/// Create a new RSS account (fresh stable id) and, if a feed URL is supplied,
/// add it as the account's first feed. Returns the bridge `Account` JSON. Each
/// call creates a *distinct* account — no name-based grouping — so users can have
/// multiple RSS accounts (even same-named) and rename them later.
pub fn add(
    db: &Mutex<Connection>,
    feed_url: &str,
    display_name: &str,
    settings: Option<FeedSettings>,
) -> Result<Value> {
    let account_title = {
        let t = display_name.trim();
        if t.is_empty() {
            DEFAULT_RSS_ACCOUNT_TITLE.to_string()
        } else {
            t.to_string()
        }
    };
    let account_id = new_account_id();
    let feed_url = feed_url.trim();
    // Fetch the first feed (if any) *before* writing, so a bad URL doesn't leave
    // an empty account behind.
    let parsed = if feed_url.is_empty() {
        None
    } else {
        Some(fetch_parsed(feed_url)?)
    };
    // A fresh RSS account defaults to images-on; we defer caching images to the
    // background sync so the account addition is fast and doesn't block/timeout.

    let now = now_unix();
    let conn = db.lock().unwrap();
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config, created_at, updated_at, sort_order)
         VALUES(?1, 'rss', 'rss', ?2, '{}', ?3, ?3, COALESCE((SELECT MAX(sort_order) + 1 FROM accounts), 0))
         ON CONFLICT(id) DO UPDATE SET display_name = excluded.display_name, updated_at = excluded.updated_at",
        params![account_id, account_title, now],
    )?;
    if let Some(parsed) = parsed {
        store_parsed_feed(&tx, &account_id, parsed, settings)?;
    }
    tx.commit()?;
    Ok(account_json(&account_id, &account_title))
}

/// Add a feed to an existing RSS account. Fetches + parses (with HTML discovery
/// fallback) before writing the subscription and its items. Returns the resolved
/// feed title.
/// Subscribe `account` to `feed_url`, filed in `folder` when given (empty or
/// "Inbox": in none); without one, a feed added again keeps its folder.
pub fn add_feed(
    db: &Mutex<Connection>,
    account: &str,
    feed_url: &str,
    folder: Option<&str>,
    settings: Option<FeedSettings>,
) -> Result<Value> {
    {
        let conn = db.lock().unwrap();
        match store::account_engine(&conn, account)?.as_deref() {
            Some("rss") => {}
            Some(other) => return Err(anyhow!("account {account} is not RSS (engine={other})")),
            None => return Err(anyhow!("unknown account: {account}")),
        }
    }
    let parsed = fetch_parsed(feed_url)?;
    let feed_title = parsed.feed_title.clone();
    // Defer caching images to the background sync so the feed addition is fast
    // and doesn't block/timeout.
    let conn = db.lock().unwrap();
    let tx = conn.unchecked_transaction()?;
    let sub_id = rss_subscription_id(&parsed.resolved_url);
    store_parsed_feed(&tx, account, parsed, settings)?;
    if let Some(folder) = folder {
        let folder = filed_folder(&tx, account, folder)?;
        tx.execute(
            "UPDATE subscriptions SET folder = ?3 WHERE id = ?1 AND account = ?2",
            params![sub_id, account, folder],
        )?;
        keep_feed_folder(&tx, account, &folder)?;
    }
    tx.commit()?;
    Ok(json!({ "ok": true, "feed_title": feed_title }))
}

/// Remove a single feed (subscription) and its cached items from an RSS account.
/// Takes the subscription's thread id ("<account>#rss#<sub>"), the same id the
/// UI carries for the feed's thread row. The account itself is left in place.
pub fn remove_feed(conn: &Connection, thread_id: &str) -> Result<Value> {
    let (account, sub_id) = parse_feed_thread_id(thread_id)?;
    let tx = conn.unchecked_transaction()?;
    let removed = tx.execute(
        "DELETE FROM subscriptions WHERE id = ?1 AND account = ?2",
        params![sub_id, account],
    )?;
    // RSS items are stored with the subscription id as their `folder`: with no
    // such feed, it may be a mailbox's.
    if removed > 0 {
        tx.execute(
            "DELETE FROM messages WHERE account = ?1 AND folder = ?2",
            params![account, sub_id],
        )?;
    }
    tx.commit()?;
    Ok(json!({ "ok": true }))
}

/// Move a feed subscription and its cached items to another RSS account. This is
/// a metadata reassignment, not a delete/re-add, so read/starred item state and
/// sync metadata stay intact.
/// Move a feed to `target_account`, filed in `folder` there: the folder it is
/// in is kept within the account and dropped in another, when `None`.
pub fn move_feed(
    conn: &Connection,
    thread_id: &str,
    target_account: &str,
    folder: Option<&str>,
) -> Result<Value> {
    let (source_account, sub_id) = parse_feed_thread_id(thread_id)?;
    let target_account = target_account.trim();
    if target_account.is_empty() {
        return Err(anyhow!("target account required"));
    }

    match store::account_engine(conn, target_account)?.as_deref() {
        Some("rss") => {}
        Some(other) => {
            return Err(anyhow!(
                "account {target_account} is not RSS (engine={other})"
            ));
        }
        None => return Err(anyhow!("unknown account: {target_account}")),
    }

    let exists = conn
        .query_row(
            "SELECT 1 FROM subscriptions WHERE id = ?1 AND account = ?2",
            params![sub_id, source_account],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !exists {
        return Err(anyhow!("unknown feed: {thread_id}"));
    }
    let folder = folder
        .map(|folder| filed_folder(conn, target_account, folder))
        .transpose()?;

    if source_account == target_account {
        if let Some(folder) = &folder {
            conn.execute(
                "UPDATE subscriptions SET folder = ?3, updated_at = ?4 WHERE id = ?1 AND account = ?2",
                params![sub_id, source_account, folder, now_unix()],
            )?;
            keep_feed_folder(conn, &source_account, folder)?;
        }
        return Ok(json!({
            "ok": true,
            "moved": 0,
            "thread_id": thread_id,
            "source_account_id": source_account,
            "target_account_id": target_account
        }));
    }

    let tx = conn.unchecked_transaction()?;
    let now = now_unix();
    // The folders of one account mean nothing in another: unless it is given
    // one, the feed arrives in none. One write, so a move never lands half done.
    tx.execute(
        "UPDATE subscriptions SET account = ?3, folder = ?5, updated_at = ?4
          WHERE id = ?1 AND account = ?2",
        params![
            sub_id,
            source_account,
            target_account,
            now,
            folder.clone().unwrap_or_default()
        ],
    )?;
    let moved = tx.execute(
        "UPDATE messages SET account = ?3 WHERE account = ?1 AND folder = ?2",
        params![source_account, sub_id, target_account],
    )?;
    if let Some(folder) = &folder {
        keep_feed_folder(&tx, target_account, folder)?;
    }
    tx.commit()?;

    Ok(json!({
        "ok": true,
        "moved": moved,
        "thread_id": format_thread_id(target_account, &sub_id),
        "source_account_id": source_account,
        "target_account_id": target_account
    }))
}

/// Give a feed the name it is listed under, or with an empty `title` hand the
/// name back to the feed's own. A sync only fills in a missing title, so the
/// name set here stays until it is changed again.
pub fn rename_feed(conn: &Connection, thread_id: &str, title: &str) -> Result<Value> {
    let (account, sub_id) = parse_feed_thread_id(thread_id)?;
    // One line: the name is a list label, and a pasted line break would
    // otherwise end up in notifications and OPML exports.
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let (url, feed_title): (String, String) = conn
        .query_row(
            "SELECT url, feed_title FROM subscriptions WHERE id = ?1 AND account = ?2",
            params![sub_id, account],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("unknown feed: {thread_id}"))?;
    // Restoring falls back to the host label, as adding a feed does, so a feed
    // with no title of its own is never left without a name.
    let title = if !title.is_empty() {
        title
    } else if !feed_title.trim().is_empty() {
        feed_title.trim().to_string()
    } else {
        feed_host_label(&url)
    };
    conn.execute(
        "UPDATE subscriptions SET title = ?3, updated_at = ?4 WHERE id = ?1 AND account = ?2",
        params![sub_id, account, title, now_unix()],
    )?;
    Ok(json!({ "ok": true, "title": title }))
}

mod opml;

pub use opml::{export_opml, import_opml};

/// A fetched + parsed feed, ready to persist (no DB lock held during the fetch).
struct FetchedParsed {
    resolved_url: String,
    feed_title: String,
    site_url: String,
    /// The icon and logo the feed declares. Stored in the subscription `json`.
    declared: icon::Declared,
    items: Vec<ParsedItem>,
}

/// Serialize a new subscription's `json` extras column: the pictures the feed
/// declares, none of them downloaded yet. New per-feed metadata can be added as
/// fields here without a schema migration.
fn subscription_json(declared: &icon::Declared) -> String {
    json!({ "icon_url": declared.icon, "logo_url": declared.logo, "icon_key": "" }).to_string()
}

fn fetch_parsed(feed_url: &str) -> Result<FetchedParsed> {
    let normalized = normalize_feed_url(feed_url)?;
    let fetched = fetch_feed(&normalized, "", "")?;
    let feed = fetched
        .feed
        .ok_or_else(|| anyhow!("feed returned no content"))?;
    let resolved = fetched.resolved_url;
    let feed_title = {
        let t = text_content(&feed.title);
        if t.trim().is_empty() {
            feed_host_label(&resolved)
        } else {
            t.trim().to_string()
        }
    };
    let site_url = icon::site_link(&feed);
    let declared = icon::Declared::of(&feed);
    let items = parse_items(&feed, now_unix());
    Ok(FetchedParsed {
        resolved_url: resolved,
        feed_title,
        site_url,
        declared,
        items,
    })
}

fn store_parsed_feed(
    tx: &Connection,
    account: &str,
    mut parsed: FetchedParsed,
    settings: Option<FeedSettings>,
) -> Result<()> {
    let sub_id = rss_subscription_id(&parsed.resolved_url);
    let now = now_unix();
    tx.execute(
        "INSERT INTO subscriptions(id, account, url, title, site_url, feed_title, json, enabled, created_at, updated_at, last_sync_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?8, ?8)
         ON CONFLICT(id) DO UPDATE SET
           account = excluded.account,
           url = excluded.url,
           -- A name the user gave the feed survives adding it again; a title
           -- that was only ever the feed's own follows the fresh one.
           title = CASE WHEN subscriptions.title = '' OR subscriptions.title = subscriptions.feed_title
                        THEN excluded.title ELSE subscriptions.title END,
           site_url = excluded.site_url,
           feed_title = excluded.feed_title,
           json = json_set(subscriptions.json, '$.icon_url', ?9, '$.logo_url', ?10),
           enabled = 1,
           updated_at = excluded.updated_at,
           last_sync_at = excluded.last_sync_at",
        params![
            sub_id,
            account,
            parsed.resolved_url,
            parsed.feed_title,
            parsed.site_url,
            parsed.feed_title,
            subscription_json(&parsed.declared),
            now,
            parsed.declared.icon,
            parsed.declared.logo,
        ],
    )?;
    let previous =
        FeedSettings::from_metadata(&read_metadata(tx, account, &sub_id)?.unwrap_or_default());
    let settings = settings.unwrap_or_else(|| previous.clone());
    let account_default = account_retention_limit(tx, account)?;
    let retention = settings.retention(account_default);
    write_settings(
        tx,
        account,
        &sub_id,
        &settings,
        &previous,
        account_default,
        None,
    )?;
    settings.filter(&mut parsed.items);
    let keys = skip_pruned_items(tx, account, &sub_id, &mut parsed.items, retention)?;
    for item in &parsed.items {
        // Initial feed load: store items, but don't treat them as "new" arrivals.
        store::upsert_rss_item(
            tx,
            account,
            &sub_id,
            &item.item_key,
            &item.title,
            item.unread,
            item.content_html.as_deref(),
            &item.extra,
        )?;
    }
    retain_feed_items(tx, account, &sub_id, retention, keys.as_ref())?;
    Ok(())
}

/// Re-fetch every enabled subscription of an account (conditional GET via
/// stored ETag / Last-Modified), upserting new items and refreshing sub state.
/// Returns the genuinely new items stored across all of the account's feeds,
/// newest first, so the caller can raise a "new items" notification that names
/// the entries that actually arrived.
pub fn sync_account(db: &Mutex<Connection>, account: &str) -> Result<Vec<NewItem>> {
    let mut new_items = Vec::new();
    sync_account_with(db, account, &mut |items| new_items.extend(items))?;
    new_items.sort_by_key(|item| std::cmp::Reverse(item.date));
    Ok(new_items)
}

/// [`sync_account`], giving `on_new` each feed's new items once they are stored:
/// a sync cut short has then told of all it stored.
pub fn sync_account_with(
    db: &Mutex<Connection>,
    account: &str,
    on_new: &mut dyn FnMut(Vec<NewItem>),
) -> Result<()> {
    let subs = {
        let conn = crate::log::timed_db_lock(db, "rss.sync.load_subscriptions");
        load_subscriptions(&conn, account)?
    };
    sync_subscriptions(db, subs, None, on_new);
    Ok(())
}

/// Fetch the feeds of `subs` in turn, the rest left for another time once
/// `until` has passed.
fn sync_subscriptions(
    db: &Mutex<Connection>,
    subs: Vec<Subscription>,
    until: Option<Instant>,
    on_new: &mut dyn FnMut(Vec<NewItem>),
) {
    for sub in subs {
        if until.is_some_and(|until| Instant::now() >= until) {
            break;
        }
        match sync_subscription(db, &sub) {
            Ok(items) if items.is_empty() => {}
            Ok(items) => on_new(items),
            Err(e) => {
                let conn = crate::log::timed_db_lock(db, "rss.sync.save_error");
                let _ = conn.execute(
                    "UPDATE subscriptions SET last_error = ?2, last_sync_at = ?3, updated_at = ?3 WHERE id = ?1 AND account = ?4",
                    params![sub.id, format!("{e:#}"), now_unix(), sub.account],
                );
            }
        }
    }
    prune_feed_media(&crate::parse::media_root());
}

/// When a feed was last tried, whether or not that went well, for the queries
/// below: 0 for one never tried (just imported), or tried at a time to come
/// (`?1` is now), the clock having been set back. Not `updated_at`, which a
/// new name or folder moves too.
const LAST_TRIED: &str = "CASE WHEN last_sync_at > ?1 THEN 0 ELSE last_sync_at END";

/// Each feed account that is checked by itself, with when its feeds are due
/// next, by its sync interval; the soonest first. None for a paused account,
/// or one without feeds. For a server, which has no timers of an app's.
pub fn accounts_due(conn: &Connection, now: i64) -> Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT account, MIN({LAST_TRIED}) FROM subscriptions
         WHERE enabled = 1 AND account IN (SELECT id FROM accounts WHERE engine = 'rss')
         GROUP BY account"
    ))?;
    let tried = stmt
        .query_map(params![now], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(String, i64)>>>()?;
    let mut due = Vec::new();
    for (account, tried) in tried {
        if !store::account_paused(conn, &account)? {
            let interval = store::rss_sync_interval_secs(conn, &account)?;
            due.push((account, tried + interval));
        }
    }
    due.sort_by_key(|(_, at)| *at);
    Ok(due)
}

/// Like [`sync_account_with`], for the account's feeds that are due, or will be
/// before long, so that those fetched at different times come together;
/// `until` ends it, the feeds left staying due.
pub fn sync_due_feeds(
    db: &Mutex<Connection>,
    account: &str,
    now: i64,
    until: Instant,
    on_new: &mut dyn FnMut(Vec<NewItem>),
) -> Result<()> {
    let subs = {
        let conn = crate::log::timed_db_lock(db, "rss.sync.load_due");
        let interval = store::rss_sync_interval_secs(&conn, account)?;
        let due: HashSet<String> = conn
            .prepare(&format!(
                "SELECT id FROM subscriptions
                 WHERE account = ?2 AND enabled = 1 AND {LAST_TRIED} <= ?1 - ?3"
            ))?
            .query_map(params![now, account, interval - interval / 4], |row| {
                row.get(0)
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut subs = load_subscriptions(&conn, account)?;
        subs.retain(|sub| due.contains(&sub.id));
        subs
    };
    sync_subscriptions(db, subs, Some(until), on_new);
    Ok(())
}

/// The `mail.newMessages` payload for a batch of feed arrivals, shaped exactly
/// like the mail one ([`crate::mail_model::new_messages_detail`]): the top-level
/// `from`/`subject`/`preview`/`threadKey` describe the newest arrival for
/// single-notification clients (desktop), and `messages` carries one entry per
/// arrival for clients that post a notification each. `items` must be newest
/// first, as [`sync_account`] returns them.
pub fn new_items_detail(
    account: &str,
    account_name: &str,
    muted: bool,
    quiet: bool,
    items: &[NewItem],
) -> Option<Value> {
    let latest = items.first()?;
    let messages: Vec<Value> = items
        .iter()
        .take(crate::mail_model::NEW_MESSAGES_DETAIL_MAX)
        .map(|item| {
            json!({
                // RSS rows carry no IMAP uid; `itemKey` is what identifies one,
                // since a feed's entries all share its thread key.
                "uid": 0,
                "itemKey": item.item_key,
                "from": item.feed_title,
                "subject": item.title,
                "preview": item.preview,
                "threadKey": item.subscription_id,
                "date": item.date,
            })
        })
        .collect();
    Some(json!({
        "account": account,
        "accountName": account_name,
        "folder": RSS_FOLDER_ID,
        "count": items.len(),
        "muted": muted,
        "quiet": quiet,
        "from": latest.feed_title,
        "subject": latest.title,
        "preview": latest.preview,
        // The subscription id: a feed is one thread, so this opens the feed the
        // newest arrival landed in.
        "threadKey": latest.subscription_id,
        "messages": messages,
    }))
}

/// Notification snippet for an item: its summary, else its content body.
fn item_preview(extra: &RssItemExtra) -> String {
    if !extra.summary.trim().is_empty() {
        first_line(&extra.summary)
    } else {
        first_line(&extra.content)
    }
}

/// Read an account's resolved "load remote images" preference under a short lock.
fn db_load_remote_images(db: &Mutex<Connection>, account: &str) -> bool {
    let conn = db.lock().unwrap();
    store::load_remote_images(&conn, account).unwrap_or(false)
}

/// Look for the picture of a feed that has none, or whose media dir lost it
/// (pruned, or a server's cache emptied), which an unchanged feed would
/// otherwise never bring.
fn restore_feed_icon(db: &Mutex<Connection>, sub: &Subscription, now: i64) {
    let row = db.lock().unwrap().query_row(
        "SELECT json, site_url FROM subscriptions WHERE id = ?1 AND account = ?2",
        params![sub.id, sub.account],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    );
    let Ok((metadata, site_url)) = row else {
        return;
    };
    let metadata: Value = serde_json::from_str(&metadata).unwrap_or_default();
    let had = metadata["icon_key"].as_str().unwrap_or_default();
    // One that never could be found isn't asked for each time.
    if had.is_empty() && !icon::is_due(&metadata, now)
        || !had.is_empty() && crate::parse::media_root().join(had).exists()
    {
        return;
    }
    let (key, site_icon) = icon::find(
        &sub.account,
        &sub.id,
        &icon::Declared::of_metadata(&metadata),
        (&sub.url, &site_url),
        &metadata,
        now,
    );
    // A lost one keeps its key, to be asked for again.
    let key = if key.is_empty() { had } else { &key };
    let _ = db.lock().unwrap().execute(
        "UPDATE subscriptions SET json = json_set(json, '$.icon_key', ?3, '$.site_icon', json(?4))
         WHERE id = ?1 AND account = ?2",
        params![sub.id, sub.account, key, site_icon.to_string()],
    );
}

fn sync_subscription(db: &Mutex<Connection>, sub: &Subscription) -> Result<Vec<NewItem>> {
    let now = now_unix();
    let fetched = fetch_feed(&sub.url, &sub.etag, &sub.last_modified)?;
    if fetched.not_modified {
        article::cache_articles(db, &sub.account, &sub.id, &sub.url);
        restore_feed_icon(db, sub, now);
        let conn = crate::log::timed_db_lock(db, "rss.sync.not_modified");
        conn.execute(
            "UPDATE subscriptions SET last_sync_at = ?2, last_error = '', updated_at = ?2 WHERE id = ?1 AND account = ?3",
            params![sub.id, now, sub.account],
        )?;
        return Ok(Vec::new());
    }
    let feed = fetched
        .feed
        .ok_or_else(|| anyhow!("feed returned no content"))?;
    let mut items = parse_items(&feed, now);
    let (settings, retention, known) = {
        let conn = db.lock().unwrap();
        let Some(metadata) = read_metadata(&conn, &sub.account, &sub.id)? else {
            return Ok(Vec::new());
        };
        let settings = FeedSettings::from_metadata(&metadata);
        let retention = settings.retention(account_retention_limit(&conn, &sub.account)?);
        let known: Value = serde_json::from_str(&metadata).unwrap_or_default();
        (settings, retention, known)
    };
    settings.filter(&mut items);
    // Download inline images (off the DB lock) for image-enabled accounts so they
    // render from disk and never re-fetch from the origin on each open.
    if keeps_images() && db_load_remote_images(db, &sub.account) {
        cache_feed_images(&sub.account, &sub.id, &mut items);
    }
    // The host label stands in for a missing feed title, as when the feed was
    // added, so restoring a renamed feed's own name never leaves it blank.
    let feed_title = match text_content(&feed.title).trim() {
        "" => feed_host_label(&fetched.resolved_url),
        t => t.to_string(),
    };
    let site_url = icon::site_link(&feed);
    let declared = icon::Declared::of(&feed);
    // Cache the feed's picture to disk (off the DB lock) so the avatar renders
    // from /media with no remote fetch. Unconditional: it's first-party branding,
    // not the third-party content the remote-images gate is meant to hold back.
    let (icon_key, site_icon) = icon::find(
        &sub.account,
        &sub.id,
        &declared,
        (&fetched.resolved_url, &site_url),
        &known,
        now,
    );
    let conn = crate::log::timed_db_lock(db, "rss.sync.persist_items");
    let tx = Transaction::new_unchecked(&conn, TransactionBehavior::Immediate)?;
    // A concurrent settings edit clears validators. Leave them cleared and
    // let the next sync apply the new settings to an unconditional response.
    let Some(metadata) = read_metadata(&tx, &sub.account, &sub.id)? else {
        return Ok(Vec::new());
    };
    // The account's default may have changed too, for a feed that follows it.
    if FeedSettings::from_metadata(&metadata) != settings
        || settings.retention(account_retention_limit(&tx, &sub.account)?) != retention
    {
        return Ok(Vec::new());
    }
    let backfill_at = serde_json::from_str::<Value>(&metadata)?["settings_backfill_at"].as_i64();
    let keys = skip_pruned_items(&tx, &sub.account, &sub.id, &mut items, retention)?;
    // Only a missing title is filled in. The row's current title is kept as it
    // is, not the copy read before the fetch, so a rename made while this sync
    // was fetching is not written over.
    let Some(title): Option<String> = tx
        .query_row(
            "UPDATE subscriptions
         SET title = CASE WHEN title = '' THEN ?2 ELSE title END, url = ?3, site_url = ?4,
             feed_title = ?2, json = json_set(json_remove(json, '$.settings_backfill_at'),
                                             '$.icon_url', ?5, '$.icon_key', ?9,
                                             '$.logo_url', ?11, '$.site_icon', json(?12)),
             etag = ?6, last_modified = ?7, last_sync_at = ?8,
             last_error = '', updated_at = ?8
         WHERE id = ?1 AND account = ?10
         RETURNING title",
            params![
                sub.id,
                feed_title,
                fetched.resolved_url,
                site_url,
                declared.icon,
                fetched.etag,
                fetched.last_modified,
                now,
                icon_key,
                sub.account,
                declared.logo,
                site_icon.to_string(),
            ],
            |row| row.get(0),
        )
        .optional()?
    else {
        // Removed while it was being fetched: nothing left to store items under.
        return Ok(Vec::new());
    };
    let mut new_items = Vec::new();
    for item in &items {
        // A settings change can expose older entries still in the feed. Treat
        // those as backfill, while reporting items dated after the edit normally.
        let unread = item.unread
            && backfill_at.is_none_or(|cutoff| {
                store::item_date_epoch(item.extra.published_at, item.extra.updated_at, 0) > cutoff
            });
        if store::upsert_rss_item(
            &tx,
            &sub.account,
            &sub.id,
            &item.item_key,
            &item.title,
            unread,
            item.content_html.as_deref(),
            &item.extra,
        )? && unread
        {
            new_items.push(NewItem {
                subscription_id: sub.id.clone(),
                item_key: item.item_key.clone(),
                // The user's own title for the feed when they renamed it, so the
                // notification matches the thread row they will land on.
                feed_title: title.clone(),
                title: item.title.clone(),
                preview: item_preview(&item.extra),
                date: store::item_date_epoch(
                    item.extra.published_at,
                    item.extra.updated_at,
                    item.extra.fetched_at,
                ),
            });
        }
    }
    let pruned = retain_feed_items(&tx, &sub.account, &sub.id, retention, keys.as_ref())?;
    new_items.retain(|item| !pruned.contains(&item.item_key));
    tx.commit()?;
    drop(conn);
    article::cache_articles(db, &sub.account, &sub.id, &fetched.resolved_url);
    Ok(new_items)
}

/// One bridge `Message` per subscription (subscription = thread), newest first.
/// `filter` mirrors the mail thread list: "unread" keeps feeds with an unread
/// item, "starred" keeps feeds with a starred item, anything else keeps all.
///
/// `query` keeps feeds with an item that matches it, operators included, as
/// they read for a feed: `from:` is the feed or the item's author, `subject:`
/// the item's title. A feed item is addressed to no one, so `to:` matches none.
pub fn recent(
    conn: &Connection,
    account: &str,
    folder: &str,
    query: &str,
    filter: &str,
    limit: i64,
) -> Result<Vec<ThreadCard>> {
    let limit = if limit <= 0 { 50 } else { limit };
    // A folder lists the feeds filed in it; the Inbox ("All feeds"), every
    // feed of the account.
    let folder = feed_folder_of_list(folder);
    // The "All" card leads the list, but not search results: those are the
    // feeds that match.
    let all_feeds = if query.trim().is_empty() {
        all_feeds_thread(conn, account, folder, filter)?
    } else {
        None
    };
    let query = SearchQuery::parse(query);
    let mut sql = String::from(
        "SELECT s.id, s.account, s.url, s.title,
           COALESCE(MAX(NULLIF(json_extract(m.json,'$.published_at'),0)),
                    MAX(NULLIF(json_extract(m.json,'$.updated_at'),0)),
                    MAX(json_extract(m.json,'$.fetched_at')), 0) AS latest_at,
           COALESCE(SUM(CASE WHEN m.seen = 0 THEN 1 ELSE 0 END), 0) AS unread_count,
           EXISTS(SELECT 1 FROM messages sm
                    WHERE sm.account = s.account AND sm.folder = s.id AND sm.starred <> 0)
             AS has_starred_items,
           COALESCE((SELECT subject FROM messages lm WHERE lm.account = s.account AND lm.folder = s.id
              ORDER BY COALESCE(NULLIF(json_extract(lm.json,'$.published_at'),0),
                                NULLIF(json_extract(lm.json,'$.updated_at'),0),
                                json_extract(lm.json,'$.fetched_at')) DESC LIMIT 1), '') AS latest_title,
           COALESCE((SELECT json_extract(lm.json,'$.summary') FROM messages lm WHERE lm.account = s.account AND lm.folder = s.id
              ORDER BY COALESCE(NULLIF(json_extract(lm.json,'$.published_at'),0),
                                NULLIF(json_extract(lm.json,'$.updated_at'),0),
                                json_extract(lm.json,'$.fetched_at')) DESC LIMIT 1), '') AS latest_summary,
           s.json AS sub_json, s.folder AS sub_folder
         FROM subscriptions s
         LEFT JOIN messages m ON m.account = s.account AND m.folder = s.id
         WHERE s.account = ?1 AND s.enabled = 1",
    );
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(account.to_string())];
    if let Some(folder) = folder {
        sql.push_str(" AND s.folder = ?");
        args.push(Box::new(folder.to_string()));
    }
    // Each text condition: any of `columns` holds any of `values`.
    let mut like = |columns: &[&str], values: &[String]| {
        let mut clauses = Vec::new();
        for value in values {
            let pattern = format!("%{}%", value.to_lowercase());
            for column in columns {
                args.push(Box::new(pattern.clone()));
                clauses.push(format!("lower({column}) LIKE ?"));
            }
        }
        sql.push_str(&format!(" AND ({})", clauses.join(" OR ")));
    };
    for text in &query.text {
        like(
            &["s.title", "m.subject", "json_extract(m.json,'$.summary')"],
            std::slice::from_ref(text),
        );
    }
    for from in &query.from {
        like(&["s.title", "m.from_name"], from);
    }
    for subject in &query.subject {
        like(&["m.subject"], subject);
    }
    if !query.to.is_empty() {
        sql.push_str(" AND 0");
    }
    if query.read {
        sql.push_str(" AND m.seen <> 0");
    }
    if query.unread {
        sql.push_str(" AND m.seen = 0");
    }
    if query.starred {
        sql.push_str(" AND m.starred <> 0");
    }
    // Tags are for mail: no feed item carries one.
    if !query.tags.is_empty() {
        sql.push_str(" AND 0");
    }
    // What an item's `has_attachments` counts: its inline images and videos.
    if query.has_attachment {
        sql.push_str(
            " AND (json_array_length(m.json,'$.images') > 0
                   OR json_array_length(m.json,'$.videos') > 0)",
        );
    }
    if let Some(after) = query.after {
        sql.push_str(" AND m.date >= ?");
        args.push(Box::new(local_midnight(after)));
    }
    if let Some(before) = query.before {
        sql.push_str(" AND m.date < ?");
        args.push(Box::new(local_midnight(before)));
    }
    sql.push_str(" GROUP BY s.id");
    match filter {
        "unread" => sql.push_str(" HAVING unread_count > 0"),
        "starred" => sql.push_str(" HAVING has_starred_items"),
        _ => {}
    }
    // The "All" card is one of the `limit` rows, so a page that fills up still
    // reads as one that may have more.
    let feed_limit = if all_feeds.is_some() {
        limit - 1
    } else {
        limit
    };
    sql.push_str(" ORDER BY latest_at DESC, s.title COLLATE NOCASE LIMIT ");
    sql.push_str(&feed_limit.to_string());

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(args.iter().map(|b| b.as_ref())), |row| {
        Ok((
            row.get::<_, String>(0)?,                             // sub id
            row.get::<_, String>(1)?,                             // account
            row.get::<_, String>(2)?,                             // url
            row.get::<_, String>(3)?,                             // title
            row.get::<_, i64>(4)?,                                // latest_at
            row.get::<_, i64>(5)?,                                // unread_count
            row.get::<_, i64>(6)? != 0,                           // has starred items
            row.get::<_, String>(7)?,                             // latest_title
            row.get::<_, Option<String>>(8)?.unwrap_or_default(), // latest_summary
            row.get::<_, Option<String>>(9)?.unwrap_or_default(), // sub json extras
            row.get::<_, String>(10)?,                            // folder
        ))
    })?;

    let mut out: Vec<ThreadCard> = all_feeds.into_iter().collect();
    for row in rows {
        let (
            sub_id,
            acct,
            url,
            title,
            latest_at,
            unread,
            has_starred_items,
            latest_title,
            latest_summary,
            sub_json,
            sub_folder,
        ) = row?;
        let icon_key = serde_json::from_str::<Value>(&sub_json)
            .ok()
            .and_then(|v| v["icon_key"].as_str().map(str::to_string))
            .unwrap_or_default();
        let mut thread = feed_card(
            &acct,
            &sub_id,
            &title,
            &url,
            latest_at,
            unread,
            has_starred_items,
            &latest_title,
            &latest_summary,
            &icon_key,
        );
        // Where the feed is filed, so moving its card says where from.
        if !sub_folder.is_empty() {
            thread.folder_id = sub_folder;
        }
        out.push(thread);
    }
    Ok(out)
}

/// The "All" card of the Inbox, every feed of the account, or with `folder`
/// of that folder: its feeds' items as one thread, listed only when there is more than one feed
/// (with one, it would repeat that feed's card). `filter` drops it like a
/// feed: "unread" without an unread item, "starred" without a starred one.
fn all_feeds_thread(
    conn: &Connection,
    account: &str,
    folder: Option<&str>,
    filter: &str,
) -> Result<Option<ThreadCard>> {
    let feeds: i64 = conn.query_row(
        "SELECT COUNT(*) FROM subscriptions
          WHERE account = ?1 AND enabled = 1 AND (?2 IS NULL OR folder = ?2)",
        params![account, folder],
        |r| r.get(0),
    )?;
    if feeds < 2 {
        return Ok(None);
    }
    let (unread, has_starred): (i64, bool) = conn.query_row(
        &format!(
            "SELECT COALESCE(SUM(m.seen = 0), 0), COALESCE(MAX(m.starred <> 0), 0)
               FROM messages m
               JOIN subscriptions s ON s.account = m.account AND s.id = m.folder
              WHERE {ALL_FEEDS_SCOPE_SQL}"
        ),
        params![account, folder],
        |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
    )?;
    match filter {
        "unread" if unread == 0 => return Ok(None),
        "starred" if !has_starred => return Ok(None),
        _ => {}
    }
    let (latest_at, latest_title, latest_summary) = conn
        .query_row(
            &format!(
                "SELECT COALESCE(NULLIF(json_extract(m.json,'$.published_at'),0),
                                 NULLIF(json_extract(m.json,'$.updated_at'),0),
                                 json_extract(m.json,'$.fetched_at'), 0) AS sort_ts,
                        m.subject, COALESCE(json_extract(m.json,'$.summary'), '')
                   FROM messages m
                   JOIN subscriptions s ON s.account = m.account AND s.id = m.folder
                  WHERE {ALL_FEEDS_SCOPE_SQL}
                  ORDER BY sort_ts DESC, m.folder DESC, m.msg_id DESC
                  LIMIT 1"
            ),
            params![account, folder],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?
        .unwrap_or_default();
    let mut thread = feed_card(
        account,
        &all_feeds_sub_id(folder),
        "All",
        "",
        latest_at,
        unread,
        has_starred,
        &latest_title,
        &latest_summary,
        "",
    );
    // Clients show their own localized name for it, and keep feed-only actions
    // (edit, rename, move, delete) off it.
    thread.all_feeds = true;
    if let Some(folder) = folder {
        thread.folder_id = folder.to_string();
    }
    Ok(Some(thread))
}

/// Paginated newest-first slice of an RSS thread, returned ascending by
/// (sort_ts, item_key). `before_cursor` is `Some((ts, item_key))` to fetch the
/// next older page; `None` returns the most recent page. When `limit` is
/// `None`, the full thread is returned (caller did not opt into pagination).
pub fn read_thread_page(
    conn: &Connection,
    thread_id: &str,
    before_cursor: Option<(i64, String)>,
    limit: Option<u32>,
) -> Result<(Vec<ThreadMessage>, Option<String>)> {
    let (account, sub_id) =
        parse_thread_id(thread_id).ok_or_else(|| anyhow!("invalid RSS thread id: {thread_id}"))?;
    let load_remote_images = store::load_remote_images(conn, &account).unwrap_or(false);

    // The "All" thread reads every enabled feed of the account or folder. Item
    // keys are only unique within a feed, so its cursor key carries the feed id
    // too. `?2` is the folder there, and the feed elsewhere.
    let all_scope = all_feeds_scope(&sub_id);
    let (scope, cursor_key_sql, second) = match &all_scope {
        Some(folder) => (
            ALL_FEEDS_SCOPE_SQL,
            "m.folder || '#' || m.msg_id",
            folder.clone(),
        ),
        None => (
            "m.account = ?1 AND m.folder = ?2",
            "m.msg_id",
            Some(sub_id.clone()),
        ),
    };
    // Newest-first when paginating so the cursor walks backwards in time;
    // unpaginated callers still want oldest-first to preserve old behavior.
    let (order, ascending) = match limit {
        Some(_) => ("DESC LIMIT ?5", false),
        None => ("ASC", true),
    };
    let sql = format!(
        "SELECT * FROM (
           SELECT m.msg_id, m.subject, m.seen, m.json,
                  COALESCE(NULLIF(json_extract(m.json,'$.published_at'),0),
                           NULLIF(json_extract(m.json,'$.updated_at'),0),
                           json_extract(m.json,'$.fetched_at')) AS sort_ts,
                  m.starred, m.folder, COALESCE(s.title, ''), {cursor_key_sql} AS cursor_key
             FROM messages m
             LEFT JOIN subscriptions s ON s.account = m.account AND s.id = m.folder
            WHERE {scope})
          WHERE ?3 IS NULL OR sort_ts < ?3 OR (sort_ts = ?3 AND cursor_key < ?4)
          ORDER BY sort_ts {dir}, cursor_key {order}",
        dir = if ascending { "ASC" } else { "DESC" },
    );

    let mut stmt = conn.prepare(&sql)?;
    let cursor_ts = before_cursor.as_ref().map(|(t, _)| *t);
    let cursor_key = before_cursor
        .as_ref()
        .map(|(_, k)| k.as_str())
        .unwrap_or("");
    let probe_limit = limit
        .map(|n| n.saturating_add(1) as i64)
        .unwrap_or(i64::MAX);

    let mut map_row = |row: &rusqlite::Row<'_>| {
        Ok(ThreadRow {
            item_key: row.get(0)?,
            subject: row.get(1)?,
            seen: row.get::<_, i64>(2)? != 0,
            json: row.get(3)?,
            sort_ts: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
            starred: row.get::<_, i64>(5)? != 0,
            sub_id: row.get(6)?,
            sub_title: row.get(7)?,
            cursor_key: row.get(8)?,
        })
    };
    let rows = match limit {
        Some(_) => stmt.query_map(
            params![account, second, cursor_ts, cursor_key, probe_limit],
            &mut map_row,
        )?,
        None => stmt.query_map(
            params![account, second, cursor_ts, cursor_key],
            &mut map_row,
        )?,
    };

    let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let has_more = match limit {
        Some(n) if rows.len() > n as usize => {
            rows.truncate(n as usize);
            true
        }
        _ => false,
    };

    // After truncation, the oldest item in this newest-first page is the
    // cursor for the next (older) page.
    let next_cursor = if has_more {
        rows.last()
            .map(|row| format!("ts:{}:{}", row.sort_ts, row.cursor_key))
    } else {
        None
    };

    if !ascending {
        rows.reverse();
    }

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let body_html = serde_json::from_str::<Value>(&row.json)
            .ok()
            .and_then(|value| value["body_html"].as_str().map(str::to_string));
        out.push(item_message(
            &account,
            &sub_id,
            &row.sub_id,
            &row.sub_title,
            &row.item_key,
            &row.subject,
            !row.seen,
            row.starred,
            &row.json,
            body_html.as_deref(),
            load_remote_images,
        ));
    }
    Ok((out, next_cursor))
}

/// One item row of [`read_thread_page`].
struct ThreadRow {
    item_key: String,
    subject: String,
    seen: bool,
    json: String,
    sort_ts: i64,
    starred: bool,
    sub_id: String,
    sub_title: String,
    cursor_key: String,
}

/// Final bridge-shaped `Message` for every starred RSS item across all
/// accounts/subscriptions, newest first (same sort_ts ordering as
/// `read_thread_page`).
pub fn starred_items(conn: &Connection, limit: i64) -> Result<Vec<ThreadMessage>> {
    let limit = if limit <= 0 { 200 } else { limit };
    let mut stmt = conn.prepare(
        "SELECT m.account, m.folder, s.title, m.msg_id, m.subject, m.seen, m.json
           FROM messages m
           JOIN subscriptions s ON s.account = m.account AND s.id = m.folder
          WHERE m.starred <> 0
          ORDER BY COALESCE(NULLIF(json_extract(m.json,'$.published_at'),0),
                            NULLIF(json_extract(m.json,'$.updated_at'),0),
                            json_extract(m.json,'$.fetched_at')) DESC, m.msg_id DESC
          LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit], |row| {
        Ok((
            row.get::<_, String>(0)?, // account
            row.get::<_, String>(1)?, // sub id
            row.get::<_, String>(2)?, // sub title
            row.get::<_, String>(3)?, // item key
            row.get::<_, String>(4)?, // subject
            row.get::<_, i64>(5)?,    // seen
            row.get::<_, String>(6)?, // json
        ))
    })?;

    let mut remote_images: std::collections::HashMap<String, bool> = Default::default();
    let mut out = Vec::new();
    for row in rows {
        let (account, sub_id, sub_title, item_key, subject, seen, json) = row?;
        let load_remote_images = *remote_images
            .entry(account.clone())
            .or_insert_with(|| store::load_remote_images(conn, &account).unwrap_or(false));
        let body_html = serde_json::from_str::<Value>(&json)
            .ok()
            .and_then(|value| value["body_html"].as_str().map(str::to_string));
        out.push(item_message(
            &account,
            &sub_id,
            &sub_id,
            &sub_title,
            &item_key,
            &subject,
            seen == 0,
            true,
            &json,
            body_html.as_deref(),
            load_remote_images,
        ));
    }
    Ok(out)
}

pub fn mark_thread_read(conn: &Connection, thread_id: &str, seen: bool) -> Result<()> {
    let (account, sub_id) =
        parse_thread_id(thread_id).ok_or_else(|| anyhow!("invalid RSS thread id: {thread_id}"))?;
    if let Some(folder) = all_feeds_scope(&sub_id) {
        let sql = if seen {
            format!("UPDATE messages SET seen = 1 WHERE rowid IN ({ALL_FEEDS_ITEMS_SQL})")
        } else {
            // As for a feed: bring back the newest item, of any feed, the one
            // the timeline shows last.
            format!(
                "UPDATE messages SET seen = 0 WHERE rowid = (
                   {ALL_FEEDS_ITEMS_SQL}
                   ORDER BY COALESCE(NULLIF(json_extract(m.json,'$.published_at'),0),
                                     NULLIF(json_extract(m.json,'$.updated_at'),0),
                                     json_extract(m.json,'$.fetched_at')) DESC,
                            m.folder || '#' || m.msg_id DESC
                   LIMIT 1)"
            )
        };
        conn.execute(&sql, params![account, folder])?;
        return Ok(());
    }
    if !seen {
        // Marking a feed unread flags its newest item only — see
        // store::update_rss_newest_item_seen.
        return store::update_rss_newest_item_seen(conn, &account, &sub_id, seen);
    }
    store::update_rss_thread_seen(conn, &account, &sub_id, seen)
}

pub fn mark_items_read(
    conn: &Connection,
    thread_id: &str,
    item_keys: &[String],
    seen: bool,
) -> Result<()> {
    for (account, sub_id, item_key) in resolve_item_keys(conn, thread_id, item_keys)? {
        store::update_rss_item_seen(conn, &account, &sub_id, &item_key, seen)?;
    }
    Ok(())
}

pub fn mark_account_read(conn: &Connection, account: &str) -> Result<usize> {
    if !account.starts_with("rss-") {
        return Err(anyhow!("invalid RSS account id: {account}"));
    }
    Ok(conn.execute(
        "UPDATE messages SET seen = 1 WHERE account = ?1 AND seen = 0",
        params![account],
    )?)
}

pub fn mark_thread_starred(conn: &Connection, thread_id: &str, starred: bool) -> Result<()> {
    let (account, sub_id) =
        parse_thread_id(thread_id).ok_or_else(|| anyhow!("invalid RSS thread id: {thread_id}"))?;
    if all_feeds_scope(&sub_id).is_some() {
        // Starring every item of every feed at once is no gesture anyone makes,
        // and its undo could not tell the stars it set from those already there.
        return Err(anyhow!("not a feed: {thread_id}"));
    }
    store::update_rss_thread_starred(conn, &account, &sub_id, starred)
}

pub fn mark_items_starred(
    conn: &Connection,
    thread_id: &str,
    item_keys: &[String],
    starred: bool,
) -> Result<()> {
    for (account, sub_id, item_key) in resolve_item_keys(conn, thread_id, item_keys)? {
        store::update_rss_item_starred(conn, &account, &sub_id, &item_key, starred)?;
    }
    Ok(())
}

/// The (account, subscription, item key) each of `item_keys` names within
/// `thread_id`: an item key of the thread's feed, or in the "All" thread, which
/// holds every feed's items, `<sub>#<item>`, of one of the account's enabled
/// feeds as the timeline lists them. A key that names no item of the thread is
/// skipped.
fn resolve_item_keys(
    conn: &Connection,
    thread_id: &str,
    item_keys: &[String],
) -> Result<Vec<(String, String, String)>> {
    let (account, sub_id) =
        parse_thread_id(thread_id).ok_or_else(|| anyhow!("invalid RSS thread id: {thread_id}"))?;
    // An item read in a folder's "All" thread stays its own even if its feed
    // has since been filed elsewhere, so only the account is checked.
    let all_feeds = all_feeds_scope(&sub_id).is_some();
    let mut out = Vec::with_capacity(item_keys.len());
    for key in item_keys {
        let (item_sub, item) = if all_feeds {
            match key.split_once('#') {
                Some((sub, item)) => (sub, item),
                None => continue,
            }
        } else {
            (sub_id.as_str(), key.as_str())
        };
        if item_sub.is_empty() || all_feeds_scope(item_sub).is_some() || item.is_empty() {
            continue;
        }
        if all_feeds {
            let listed = conn
                .query_row(
                    "SELECT 1 FROM subscriptions WHERE account = ?1 AND id = ?2 AND enabled = 1",
                    params![account, item_sub],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !listed {
                continue;
            }
        }
        out.push((account.clone(), item_sub.to_string(), item.to_string()));
    }
    Ok(out)
}

/// What an RSS account's Inbox is called. It lists every feed of the account,
/// so it cannot be renamed; clients show it in their own language.
const FEED_INBOX_NAME: &str = "All feeds";

/// An RSS account's folders: the Inbox ("All feeds"), which lists every feed
/// of the account, then each folder by name. A folder lasts
/// until it is deleted, with or without feeds in it. Its id is its name.
pub fn folders(conn: &Connection, account: &str) -> Result<Vec<Value>> {
    let mut out = vec![json!({
        "id": RSS_FOLDER_ID,
        "account_id": account,
        "name": FEED_INBOX_NAME,
        "role": "inbox",
        "unread": list_unread_count(conn, account, RSS_FOLDER_ID)?,
    })];
    for folder in feed_folder_names(conn, account)? {
        out.push(json!({
            "id": folder,
            "account_id": account,
            "name": folder,
            "role": "folder",
            "unread": list_unread_count(conn, account, &folder)?,
        }));
    }
    Ok(out)
}

/// The folders kept in an RSS account's prefs: every folder made or filed in,
/// until it is deleted.
fn kept_feed_folders(conn: &Connection, account: &str) -> Result<Vec<String>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT json_extract(prefs, '$.feed_folders') FROM accounts WHERE id = ?1",
            params![account],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(raw
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default())
}

fn set_kept_feed_folders(conn: &Connection, account: &str, folders: &[String]) -> Result<()> {
    store::set_account_pref_json(conn, account, "feed_folders", Some(json!(folders)))
}

/// Every folder of an RSS account, in name order: those kept, and any a feed
/// is filed in (one filed before folders were kept), each once in any case.
fn feed_folder_names(conn: &Connection, account: &str) -> Result<Vec<String>> {
    let mut stmt = conn
        .prepare("SELECT DISTINCT folder FROM subscriptions WHERE account = ?1 AND folder <> ''")?;
    let filed = stmt
        .query_map(params![account], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out: Vec<String> = Vec::new();
    for folder in kept_feed_folders(conn, account)?.into_iter().chain(filed) {
        let folder = feed_folder_name(&folder);
        if !folder.is_empty()
            && !out
                .iter()
                .any(|seen| seen.to_lowercase() == folder.to_lowercase())
        {
            out.push(folder);
        }
    }
    out.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    Ok(out)
}

/// Whether another folder of `account` than `except` has `name` in any case,
/// the Inbox's "All feeds" included: two folders listed under one name could
/// not be told apart.
fn feed_folder_taken(
    conn: &Connection,
    account: &str,
    name: &str,
    except: Option<&str>,
) -> Result<bool> {
    let lower = name.to_lowercase();
    if FEED_INBOX_NAME.to_lowercase() == lower {
        return Ok(true);
    }
    Ok(feed_folder_names(conn, account)?
        .iter()
        .any(|other| Some(other.as_str()) != except && other.to_lowercase() == lower))
}

/// Keep `folder` among the account's folders, so it outlasts its feeds.
pub(crate) fn keep_feed_folder(conn: &Connection, account: &str, folder: &str) -> Result<()> {
    if folder.is_empty() {
        return Ok(());
    }
    let mut kept = kept_feed_folders(conn, account)?;
    if kept.iter().any(|other| other == folder) {
        return Ok(());
    }
    kept.retain(|other| other.to_lowercase() != folder.to_lowercase());
    kept.push(folder.to_string());
    set_kept_feed_folders(conn, account, &kept)
}

/// The folder a feed is filed under for `name`: on one line, and none (the
/// empty name) for a blank one or one that would stand for the Inbox.
pub(crate) fn feed_folder_name(name: &str) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.eq_ignore_ascii_case(RSS_FOLDER_ID) {
        return String::new();
    }
    name
}

/// The folder of `account` that `name` (as [`feed_folder_name`] reads it)
/// files a feed in: one of the account's own when it has one of that name in
/// any case, so "news" joins "News" instead of starting a second folder.
/// Nothing is kept: the caller keeps it ([`keep_feed_folder`]) once a feed is
/// filed in it.
pub(crate) fn filed_folder(conn: &Connection, account: &str, name: &str) -> Result<String> {
    let name = feed_folder_name(name);
    if name.is_empty() {
        return Ok(name);
    }
    let lower = name.to_lowercase();
    if let Some(folder) = feed_folder_names(conn, account)?
        .into_iter()
        .find(|folder| folder.to_lowercase() == lower)
    {
        return Ok(folder);
    }
    // The name the Inbox is shown under files a feed in no folder: no folder
    // may be listed under it too.
    if FEED_INBOX_NAME.to_lowercase() == lower {
        return Ok(String::new());
    }
    Ok(name)
}

/// Make an empty folder in an RSS account, named `name`, which no other folder
/// may have in any case. Returns it as [`folders`] lists it.
pub fn create_feed_folder(conn: &Connection, account: &str, name: &str) -> Result<Value> {
    let name = feed_folder_name(name);
    if name.is_empty() {
        return Err(anyhow!("Folder name is required"));
    }
    if feed_folder_taken(conn, account, &name, None)? {
        return Err(anyhow!("A folder named {name} already exists"));
    }
    keep_feed_folder(conn, account, &name)?;
    Ok(json!({
        "id": name,
        "account_id": account,
        "name": name,
        "role": "folder",
        "unread": 0,
    }))
}

/// File the feed `thread_id` under the folder `folder`, or with an empty one
/// (or "Inbox") in none. Returns the folder it is in now.
pub fn set_feed_folder(conn: &Connection, thread_id: &str, folder: &str) -> Result<Value> {
    let (account, sub_id) = parse_feed_thread_id(thread_id)?;
    let folder = filed_folder(conn, &account, folder)?;
    let changed = conn.execute(
        "UPDATE subscriptions SET folder = ?3, updated_at = ?4 WHERE id = ?1 AND account = ?2",
        params![sub_id, account, folder, now_unix()],
    )?;
    if changed == 0 {
        return Err(anyhow!("unknown feed: {thread_id}"));
    }
    keep_feed_folder(conn, &account, &folder)?;
    Ok(json!({ "ok": true, "folder": folder }))
}

/// Rename an RSS account's folder to `name`, which no other folder may have,
/// moving its feeds along. The Inbox ("All feeds") keeps its name. Returns the
/// new name, and the move as `renamed` (`[old, new]` pairs, as for a mail
/// folder).
pub fn rename_feed_folder(
    conn: &Connection,
    account: &str,
    folder: &str,
    name: &str,
) -> Result<Value> {
    let Some(folder) = feed_folder_of_list(folder) else {
        return Err(anyhow!("{FEED_INBOX_NAME} cannot be renamed"));
    };
    let name = feed_folder_name(name);
    if name.is_empty() {
        return Err(anyhow!("Folder name is required"));
    }
    if name == folder {
        return Ok(json!({ "ok": true, "folder": name, "renamed": [] }));
    }
    let names = feed_folder_names(conn, account)?;
    if !names.iter().any(|other| other == folder) {
        return Err(anyhow!("unknown folder: {folder}"));
    }
    // Another folder of that name in any case would be the same folder; this
    // one may change its own case.
    if feed_folder_taken(conn, account, &name, Some(folder))? {
        return Err(anyhow!("A folder named {name} already exists"));
    }
    conn.execute(
        "UPDATE subscriptions SET folder = ?3, updated_at = ?4 WHERE account = ?1 AND folder = ?2",
        params![account, folder, name, now_unix()],
    )?;
    let mut kept = kept_feed_folders(conn, account)?;
    kept.retain(|other| other != folder);
    kept.push(name.clone());
    set_kept_feed_folders(conn, account, &kept)?;
    Ok(json!({ "ok": true, "folder": name, "renamed": [[folder, name]] }))
}

/// Remove an RSS account's folder. Its feeds stay, in no folder.
pub fn delete_feed_folder(conn: &Connection, account: &str, folder: &str) -> Result<Value> {
    let folder = feed_folder_of_list(folder).ok_or_else(|| anyhow!("not a folder: {folder}"))?;
    let moved = conn.execute(
        "UPDATE subscriptions SET folder = '', updated_at = ?3 WHERE account = ?1 AND folder = ?2",
        params![account, folder, now_unix()],
    )?;
    let mut kept = kept_feed_folders(conn, account)?;
    kept.retain(|other| other != folder);
    set_kept_feed_folders(conn, account, &kept)?;
    Ok(json!({ "ok": true, "feeds": moved }))
}

pub fn unread_count(conn: &Connection, account: &str) -> Result<i64> {
    Ok(conn
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE account = ?1 AND seen = 0",
            params![account],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

/// The unread items of the feeds the list of `folder` shows: those of the
/// folder's enabled feeds, or in the Inbox of every enabled feed.
pub fn list_unread_count(conn: &Connection, account: &str, folder: &str) -> Result<i64> {
    let folder = feed_folder_of_list(folder);
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM messages m
           JOIN subscriptions s ON s.account = m.account AND s.id = m.folder
          WHERE m.account = ?1 AND m.seen = 0 AND s.enabled = 1
            AND (?2 IS NULL OR s.folder = ?2)",
        params![account, folder],
        |r| r.get(0),
    )?)
}

/// Bridge `Account` JSON for an RSS account.
pub fn account_json(id: &str, title: &str) -> Value {
    json!({
        "id": id,
        "email": format!("{id}.local"),
        "display_name": title,
        "provider": "rss",
        "auth_type": "rss",
        "imap_host": "",
        "imap_port": 0,
        "smtp_host": "",
        "smtp_port": 0,
        "tls": false,
    })
}

// ---- Persistence helpers ----------------------------------------------------

/// The feeds to fetch, those left longest first: a sync cut short (a closing
/// worker, a timeout) goes on with the rest the next time.
fn load_subscriptions(conn: &Connection, account: &str) -> Result<Vec<Subscription>> {
    let mut stmt = conn.prepare(
        "SELECT id, account, url, etag, last_modified FROM subscriptions
         WHERE account = ?1 AND enabled = 1 ORDER BY last_sync_at, title COLLATE NOCASE, url",
    )?;
    let rows = stmt.query_map(params![account], |row| {
        Ok(Subscription {
            id: row.get(0)?,
            account: row.get(1)?,
            url: row.get(2)?,
            etag: row.get(3)?,
            last_modified: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

// ---- Presentation (final bridge JSON) ---------------------------------------

/// A feed's card in its account's thread list.
#[allow(clippy::too_many_arguments)]
fn feed_card(
    account: &str,
    sub_id: &str,
    title: &str,
    url: &str,
    latest_at: i64,
    unread: i64,
    has_starred_items: bool,
    latest_title: &str,
    latest_summary: &str,
    icon_key: &str,
) -> ThreadCard {
    let mut preview = latest_title.trim().to_string();
    if !latest_summary.is_empty() {
        if !preview.is_empty() {
            preview.push_str(" - ");
        }
        preview.push_str(&first_line(latest_summary));
    }
    let thread_id = format_thread_id(account, sub_id);
    ThreadCard {
        id: thread_id.clone(),
        account_id: account.to_string(),
        folder_id: RSS_FOLDER_ID.to_string(),
        thread_id,
        from_name: title.to_string(),
        from_addr: feed_host_label(url),
        feed_url: Some(url.to_string()),
        feed_icon: Some(icon_key.to_string()),
        subject: title.to_string(),
        preview,
        date: latest_at,
        unread: unread > 0,
        unread_count: u32::try_from(unread).unwrap_or(0),
        has_starred_items,
        ..Default::default()
    }
}

/// An item as a bridge `Message` of the thread `thread_sub_id` names: its own
/// feed's, or the account's "All" thread, which holds every feed's items.
#[allow(clippy::too_many_arguments)]
fn item_message(
    account: &str,
    thread_sub_id: &str,
    sub_id: &str,
    sub_title: &str,
    item_key: &str,
    subject: &str,
    unread: bool,
    starred: bool,
    extra_json: &str,
    body_html: Option<&str>,
    load_remote_images: bool,
) -> ThreadMessage {
    let json: Value = serde_json::from_str(extra_json).unwrap_or_else(|_| json!({}));
    let summary = json["summary"].as_str().unwrap_or_default();
    let content = json["content"].as_str().unwrap_or_default();
    let link = json["link"].as_str().unwrap_or_default();
    // Inline images as attachments. A cached image carries a media `key` (served
    // from disk, no third-party fetch); an uncached one carries only its `url`,
    // which the UI gates on the account's "load remote images" preference.
    let mut attachments: Vec<crate::parse::Attachment> = json["images"]
        .as_array()
        .map(|arr| {
            let root = crate::parse::media_root();
            arr.iter()
                .filter_map(|img| {
                    let url = img["url"].as_str()?;
                    // Trust the cached key only if it's a real image still on disk;
                    // otherwise fall back to the remote URL. Keys persisted before
                    // image validation can point at poison (".plain" error bodies
                    // from expired signed URLs), which would render as broken images.
                    let key = img["key"].as_str().filter(|k| key_is_image(&root, k));
                    Some(crate::parse::Attachment {
                        filename: image_filename(url),
                        mime: image_mime(url).to_string(),
                        size: 0,
                        key: key.map(str::to_string),
                        oversized: false,
                        url: Some(url.to_string()),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    // Inline videos as remote-only attachments (no cached key). The UI keys off
    // the `video/*` mime to render a player instead of an image.
    if let Some(arr) = json["videos"].as_array() {
        for vid in arr {
            let Some(url) = vid["url"].as_str() else {
                continue;
            };
            attachments.push(crate::parse::Attachment {
                filename: image_filename(url),
                mime: video_mime(url).to_string(),
                size: 0,
                key: None,
                oversized: false,
                url: Some(url.to_string()),
            });
        }
    }
    let published = json["published_at"].as_i64().unwrap_or(0);
    let updated = json["updated_at"].as_i64().unwrap_or(0);
    let fetched = json["fetched_at"].as_i64().unwrap_or(0);

    let mut body = body_html
        .map(crate::parse::html_to_text)
        .unwrap_or_default();
    if body.trim().is_empty() {
        body = summary.trim().to_string();
        if !content.trim().is_empty() {
            body = content.to_string();
        }
    }
    let ts = if published != 0 {
        published
    } else if updated != 0 {
        updated
    } else {
        fetched
    };
    // Both reader modes show the cached article when it adds content.
    // Extraction produces text, so escape it before placing it in HTML.
    let article = json["offline_article"].as_str().filter(|article| {
        let feed_length = body.chars().count();
        // Keep the richer feed HTML when the page adds only a byline,
        // caption or other small amount of text to an already long post.
        let extra = if body_html.is_some() {
            feed_length / 4
        } else {
            0
        };
        article.chars().count() > feed_length + extra
    });
    let body_html = if let Some(article) = article {
        body = article.to_string();
        let escaped = article
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let html =
            format!(r#"<div style="white-space:pre-wrap;overflow-wrap:anywhere">{escaped}</div>"#);
        Some(crate::parse::prepare_html(&html, load_remote_images))
    } else {
        body_html
            .filter(|html| !html.trim().is_empty())
            .map(|html| crate::parse::prepare_html(html, load_remote_images))
    };

    // An item's key within its thread: in the "All" thread, item keys of two
    // feeds can be the same, so it is `<sub>#<item>` there.
    let thread_id = format_thread_id(account, thread_sub_id);
    let key = if thread_sub_id == sub_id {
        item_key.to_string()
    } else {
        format!("{sub_id}#{item_key}")
    };
    ThreadMessage {
        id: format!("{thread_id}#{key}"),
        account_id: account.to_string(),
        folder_id: RSS_FOLDER_ID.to_string(),
        feed_thread_id: Some(format_thread_id(account, sub_id)),
        thread_id,
        from_name: sub_title.to_string(),
        from_addr: feed_host_label(link),
        link: Some(link.to_string()),
        subject: subject.to_string(),
        preview: first_line(summary),
        body_links: crate::linkify::plain_body_links(&body),
        body,
        body_html: body_html.unwrap_or_default(),
        date: ts,
        unread,
        starred,
        has_attachments: !attachments.is_empty(),
        attachments,
        ..Default::default()
    }
}

// ---- URL + text helpers (match Go RSSStore) ---------------------------------

pub(crate) fn normalize_feed_url(raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(anyhow!("feed URL required"));
    }
    let with_scheme = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let mut parsed = url::Url::parse(&with_scheme).map_err(|_| anyhow!("invalid feed URL"))?;
    if parsed.host_str().unwrap_or("").is_empty() {
        return Err(anyhow!("invalid feed URL"));
    }
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(anyhow!("feed URL must use http or https"));
    }
    parsed.set_fragment(None);
    Ok(parsed.to_string())
}

/// A fresh, stable, name-independent RSS account id. Carries the "rss-" prefix
/// the bridge routes on, and is random so accounts can be renamed and even share
/// a display name.
fn new_account_id() -> String {
    format!("rss-{}", uuid::Uuid::new_v4().simple())
}

pub(crate) fn rss_subscription_id(feed_url: &str) -> String {
    format!("feed-{}", stable_hash(feed_url))
}

fn format_thread_id(account: &str, sub_id: &str) -> String {
    format!("{account}#rss#{sub_id}")
}

fn parse_thread_id(thread_id: &str) -> Option<(String, String)> {
    let (account, rest) = thread_id.split_once("#rss#")?;
    if account.is_empty() || rest.is_empty() {
        return None;
    }
    let sub_id = rest.split('#').next().unwrap_or("");
    if sub_id.is_empty() {
        return None;
    }
    Some((account.to_string(), sub_id.to_string()))
}

/// A feed's own thread id: one that names a subscription, not the account's
/// "All" thread, which edit, rename, move and delete do not apply to.
fn parse_feed_thread_id(thread_id: &str) -> Result<(String, String)> {
    match parse_thread_id(thread_id) {
        Some((_, sub_id)) if all_feeds_scope(&sub_id).is_some() => {
            Err(anyhow!("not a feed: {thread_id}"))
        }
        Some(ids) => Ok(ids),
        None => Err(anyhow!("invalid RSS thread id: {thread_id}")),
    }
}

/// The subscription id of an "All" thread: the Inbox's (`all`), or one
/// folder's (`all.<base64url folder name>`, which no `#` can break up).
fn all_feeds_sub_id(folder: Option<&str>) -> String {
    match folder {
        None => ALL_FEEDS_SUB_ID.to_string(),
        Some(folder) => format!(
            "{ALL_FEEDS_SUB_ID}.{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(folder)
        ),
    }
}

/// Which feeds the subscription id `sub_id` names if it is an "All" thread's:
/// `Some(None)` for the Inbox's, `Some(Some(folder))` for a folder's, and
/// `None` for a feed.
fn all_feeds_scope(sub_id: &str) -> Option<Option<String>> {
    if sub_id == ALL_FEEDS_SUB_ID {
        return Some(None);
    }
    let encoded = sub_id.strip_prefix(ALL_FEEDS_SUB_ID)?.strip_prefix('.')?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(encoded)
        .ok()?;
    let folder = String::from_utf8(bytes).ok()?;
    (!folder.is_empty()).then_some(Some(folder))
}

/// The feed folder a thread list shows: `None` for the Inbox, which lists
/// every feed (as does a list that names no folder).
fn feed_folder_of_list(folder: &str) -> Option<&str> {
    let folder = folder.trim();
    (!folder.is_empty() && !folder.eq_ignore_ascii_case(RSS_FOLDER_ID)).then_some(folder)
}

fn stable_hash(value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    let sum = hasher.finalize();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&sum[..12])
}

fn first_line(value: &str) -> String {
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut preview: String = collapsed.chars().take(220).collect();
    if collapsed.chars().count() > 220 {
        preview.push_str("...");
    }
    preview
}

fn feed_host_label(raw: &str) -> String {
    url::Url::parse(raw)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_string())
        })
        .unwrap_or_default()
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
