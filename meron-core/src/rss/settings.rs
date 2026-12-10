use super::{ParsedItem, now_unix, parse_feed_thread_id};
use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct FeedSettings {
    pub title_allowlist: String,
    pub title_blocklist: String,
    pub fetch_full_article: bool,
    pub retention_limit: u32,
}

impl FeedSettings {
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
    let (account, sub_id) = parse_feed_thread_id(thread_id)?;
    let settings = FeedSettings::from_params(params)?;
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
        write_settings(
            &tx,
            &account,
            &sub_id,
            &settings,
            &previous,
            Some(now_unix()),
        )?;
        retain_feed_items(&tx, &account, &sub_id, settings.retention_limit, None)?;
    }
    tx.commit()?;
    Ok(serde_json::to_value(settings)?)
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
    backfill_at: Option<i64>,
) -> Result<()> {
    if settings == previous {
        return Ok(());
    }
    let retain_more = previous.retention_limit > 0
        && (settings.retention_limit == 0 || settings.retention_limit > previous.retention_limit);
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
    let mut stmt = conn.prepare(
        "DELETE FROM messages WHERE rowid IN (
           SELECT rowid FROM messages WHERE account = ?1 AND folder = ?2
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
