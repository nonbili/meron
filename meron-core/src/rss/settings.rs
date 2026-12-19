use super::{ParsedItem, now_unix, parse_feed_thread_id};
use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// A feed's own settings.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct FeedSettings {
    /// Keep only articles whose title has one of these words (comma or
    /// line separated); none keeps all.
    pub title_allowlist: String,
    /// Drop articles whose title has one of these words.
    pub title_blocklist: String,
    /// Fetch each article's page for its full text.
    pub fetch_full_article: bool,
    /// How many of the newest articles the feed keeps; 0 keeps all, and none
    /// follows the account's default (see [`account_retention_limit`]).
    pub retention_limit: Option<u32>,
}

impl FeedSettings {
    /// The limit in force: the feed's own, else the account's. 0 keeps all.
    pub(super) fn retention(&self, account_default: u32) -> u32 {
        self.retention_limit.unwrap_or(account_default)
    }

    pub fn from_params(params: &Value) -> Result<Option<Self>> {
        params
            .get("settings")
            .map(|value| serde_json::from_value(value.clone()).map_err(Into::into))
            .transpose()
    }

    pub(super) fn from_metadata(metadata: &str) -> Self {
        let value = serde_json::from_str::<Value>(metadata).unwrap_or_default();
        Self::from_params(&value).ok().flatten().unwrap_or_default()
    }

    pub(super) fn filter(&self, items: &mut Vec<ParsedItem>) {
        fn keywords(value: &str) -> Vec<String> {
            value
                .split([',', '\n'])
                .map(str::trim)
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect()
        }
        let allow = keywords(&self.title_allowlist);
        let block = keywords(&self.title_blocklist);
        if allow.is_empty() && block.is_empty() {
            return;
        }
        items.retain(|item| {
            let title = super::parse::clean_feed_text(&item.title).to_lowercase();
            (allow.is_empty() || allow.iter().any(|word| title.contains(word)))
                && !block.iter().any(|word| title.contains(word))
        });
    }
}

/// Shared desktop/mobile settings command. Omit settings to read the current values.
pub fn feed_settings(conn: &Connection, params: &Value) -> Result<Value> {
    let thread_id = params["thread_id"]
        .as_str()
        .ok_or_else(|| anyhow!("thread_id required"))?;
    feed_settings_of(conn, thread_id, FeedSettings::from_params(params)?)
}

/// [`feed_settings`] of feed `thread_id`: its settings, after writing
/// `settings` when there are some.
pub fn feed_settings_of(
    conn: &Connection,
    thread_id: &str,
    settings: Option<FeedSettings>,
) -> Result<Value> {
    let (account, sub_id) = parse_feed_thread_id(thread_id)?;
    let behavior = if settings.is_some() {
        TransactionBehavior::Immediate
    } else {
        TransactionBehavior::Deferred
    };
    let tx = Transaction::new_unchecked(conn, behavior)?;
    let metadata = read_metadata(&tx, &account, &sub_id)?
        .ok_or_else(|| anyhow!("unknown feed: {thread_id}"))?;
    let previous = FeedSettings::from_metadata(&metadata);
    let settings = settings.unwrap_or_else(|| previous.clone());
    if settings != previous {
        let account_default = account_retention_limit(&tx, &account)?;
        write_settings(
            &tx,
            &account,
            &sub_id,
            &settings,
            &previous,
            account_default,
            Some(now_unix()),
        )?;
        retain_feed_items(
            &tx,
            &account,
            &sub_id,
            settings.retention(account_default),
            None,
        )?;
    }
    tx.commit()?;
    Ok(serde_json::to_value(settings)?)
}

/// The account's default limit for feeds without their own; 0 keeps all.
pub fn account_retention_limit(conn: &Connection, account: &str) -> Result<u32> {
    let limit: Option<i64> = conn
        .query_row(
            "SELECT json_extract(prefs, '$.rss_retention_limit') FROM accounts WHERE id = ?1",
            params![account],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(limit.unwrap_or(0).clamp(0, i64::from(u32::MAX)) as u32)
}

/// Sets the account's default limit and applies it at once to the feeds that
/// follow it. Returns how many articles that removed.
pub fn set_account_retention(conn: &Connection, account: &str, limit: u32) -> Result<usize> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let previous = account_retention_limit(&tx, account)?;
    crate::store::set_account_pref_u64(&tx, account, "rss_retention_limit", u64::from(limit))?;
    let feeds = tx
        .prepare("SELECT id, json FROM subscriptions WHERE account = ?1")?
        .query_map(params![account], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut removed = 0;
    for (sub_id, metadata) in feeds {
        if FeedSettings::from_metadata(&metadata)
            .retention_limit
            .is_some()
        {
            continue;
        }
        if retains_more(previous, limit) {
            // Entries pruned before may come back: refetch in full, as backfill.
            tx.execute(
                "UPDATE subscriptions SET
                     json = json_set(json_remove(json, '$.pruned_items'), '$.settings_backfill_at', ?3),
                     etag = '', last_modified = ''
                 WHERE id = ?1 AND account = ?2",
                params![sub_id, account, now_unix()],
            )?;
        }
        removed += retain_feed_items(&tx, account, &sub_id, limit, None)?.len();
    }
    tx.commit()?;
    Ok(removed)
}

fn retains_more(previous: u32, next: u32) -> bool {
    previous > 0 && (next == 0 || next > previous)
}

pub(super) fn read_metadata(
    conn: &Connection,
    account: &str,
    sub_id: &str,
) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT json FROM subscriptions WHERE id = ?1 AND account = ?2",
            params![sub_id, account],
            |row| row.get(0),
        )
        .optional()?)
}

pub(super) fn write_settings(
    conn: &Connection,
    account: &str,
    sub_id: &str,
    settings: &FeedSettings,
    previous: &FeedSettings,
    account_default: u32,
    backfill_at: Option<i64>,
) -> Result<()> {
    if settings == previous {
        return Ok(());
    }
    let retain_more = retains_more(
        previous.retention(account_default),
        settings.retention(account_default),
    );
    let refetch = retain_more
        || settings.title_allowlist != previous.title_allowlist
        || settings.title_blocklist != previous.title_blocklist;
    // Clear validators when unchanged feeds may now admit more entries.
    conn.execute(
        "UPDATE subscriptions SET
             json = json_set(
                 CASE WHEN ?4 THEN json_remove(json, '$.pruned_items') ELSE json END,
                 '$.settings', json(?3),
                 '$.settings_backfill_at',
                 CASE WHEN ?5 THEN ?6 ELSE json_extract(json, '$.settings_backfill_at') END
             ),
             etag = CASE WHEN ?5 THEN '' ELSE etag END,
             last_modified = CASE WHEN ?5 THEN '' ELSE last_modified END
         WHERE id = ?1 AND account = ?2",
        params![
            sub_id,
            account,
            serde_json::to_string(settings)?,
            retain_more,
            refetch,
            backfill_at,
        ],
    )?;
    if previous.fetch_full_article && !settings.fetch_full_article {
        conn.execute(
            "UPDATE messages SET json = json_remove(json, '$.offline_article', '$.article_attempt', '$.article_attempt_count')
             WHERE account = ?1 AND folder = ?2
                AND (json_type(json, '$.offline_article') IS NOT NULL
                     OR json_type(json, '$.article_attempt') IS NOT NULL)",
            params![account, sub_id],
        )?;
    }
    Ok(())
}

// Remember evicted entries while they are still in the publisher's snapshot.
// In particular, undated entries would otherwise return with a new fetch date
// and repeatedly evict newer items or notify again.
pub(super) fn skip_pruned_items(
    conn: &Connection,
    account: &str,
    sub_id: &str,
    items: &mut Vec<ParsedItem>,
    limit: u32,
) -> Result<Option<HashSet<String>>> {
    if limit == 0 {
        return Ok(None);
    }
    let keys = items.iter().map(|item| item.item_key.clone()).collect();
    let previous = pruned_keys(conn, account, sub_id)?;
    items.retain(|item| !previous.contains(&item.item_key));
    // Rows with the same timestamp are retained newest insertion first. Feed
    // order usually has the newest entries first, so insert oldest first.
    items.reverse();
    Ok(Some(keys))
}

fn pruned_keys(conn: &Connection, account: &str, sub_id: &str) -> Result<HashSet<String>> {
    let metadata: Value =
        serde_json::from_str(&read_metadata(conn, account, sub_id)?.unwrap_or_default())
            .unwrap_or_default();
    Ok(serde_json::from_value(metadata["pruned_items"].clone()).unwrap_or_default())
}

pub(super) fn retain_feed_items(
    conn: &Connection,
    account: &str,
    sub_id: &str,
    limit: u32,
    snapshot: Option<&HashSet<String>>,
) -> Result<HashSet<String>> {
    if limit == 0 {
        return Ok(HashSet::new());
    }
    let mut pruned = pruned_keys(conn, account, sub_id)?;
    if let Some(snapshot) = snapshot {
        pruned.retain(|key| snapshot.contains(key));
    }
    // Starred articles are the reader's to keep: never removed, and not
    // counted against the limit.
    let mut stmt = conn.prepare(
        "DELETE FROM messages WHERE rowid IN (
           SELECT rowid FROM messages WHERE account = ?1 AND folder = ?2 AND starred = 0
           ORDER BY date DESC, rowid DESC LIMIT -1 OFFSET ?3
         ) RETURNING msg_id",
    )?;
    let deleted = stmt
        .query_map(params![account, sub_id, limit], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    pruned.extend(
        deleted
            .iter()
            .filter(|key| snapshot.is_none_or(|keys| keys.contains(*key)))
            .cloned(),
    );
    let mut pruned: Vec<_> = pruned.into_iter().collect();
    pruned.sort_unstable();
    conn.execute(
        "UPDATE subscriptions SET json = json_set(json, '$.pruned_items', json(?3))
         WHERE id = ?1 AND account = ?2",
        params![sub_id, account, serde_json::to_string(&pruned)?],
    )?;
    Ok(deleted)
}
