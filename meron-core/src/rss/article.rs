use super::{fetch::http_get_article, now_unix};
use anyhow::Result;
use rusqlite::{Connection, params};
use scraper::{ElementRef, Html, Selector};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

// Keep a slow or broken publisher from monopolizing a sync. Unattempted items
// go first on subsequent syncs, including when the feed itself returns 304.
const ARTICLE_BATCH: i64 = 20;
const MAX_ARTICLE_ATTEMPTS: i64 = 3;

pub(super) fn cache_articles(db: &Mutex<Connection>, account: &str, sub_id: &str, feed_url: &str) {
    if let Err(error) = try_cache_articles(db, account, sub_id, feed_url) {
        crate::mlog!(
            crate::log::Level::Warn,
            "rss.article",
            "cache failed for {sub_id}: {error:#}"
        );
    }
}

fn try_cache_articles(
    db: &Mutex<Connection>,
    account: &str,
    sub_id: &str,
    feed_url: &str,
) -> Result<()> {
    let items = {
        let conn = db.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT m.msg_id, json_extract(m.json, '$.link')
               FROM messages m JOIN subscriptions s ON s.account = m.account AND s.id = m.folder
              WHERE m.account = ?1 AND m.folder = ?2
                AND json_extract(s.json, '$.settings.fetch_full_article') = 1
                AND json_extract(m.json, '$.offline_article') IS NULL
                AND json_extract(m.json, '$.link') <> ''
                AND COALESCE(json_extract(m.json, '$.article_attempt'), 0) < ?3
                AND COALESCE(json_extract(m.json, '$.article_attempt_count'), 0) < ?4
              ORDER BY COALESCE(json_extract(m.json, '$.article_attempt'), 0), m.date DESC, m.rowid DESC LIMIT ?5",
        )?;
        stmt.query_map(
            params![
                account,
                sub_id,
                now_unix() - 3600,
                MAX_ARTICLE_ATTEMPTS,
                ARTICLE_BATCH
            ],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let base = url::Url::parse(feed_url)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    for (key, link) in items {
        if Instant::now() >= deadline {
            break;
        }
        let text = base
            .join(&link)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .and_then(|url| http_get_article(url.as_str()).ok())
            .and_then(|html| extract_article(&html));
        let conn = db.lock().unwrap();
        conn.execute(
            "UPDATE messages SET json = json_set(json, '$.offline_article', ?5, '$.article_attempt', ?6,
                 '$.article_attempt_count', COALESCE(json_extract(json, '$.article_attempt_count'), 0) + 1)
             WHERE account = ?1 AND folder = ?2 AND msg_id = ?3
               AND json_extract(json, '$.link') = ?4
               AND json_extract(json, '$.offline_article') IS NULL
               AND COALESCE(json_extract(json, '$.article_attempt'), 0) < ?7
               AND EXISTS (SELECT 1 FROM subscriptions WHERE id = ?2 AND account = ?1
                           AND json_extract(json, '$.settings.fetch_full_article') = 1)",
            params![account, sub_id, key, link, text, now_unix(), now_unix() - 3600],
        )?;
    }
    Ok(())
}

pub(super) fn extract_article(html: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let blocks = Selector::parse("h1, h2, h3, h4, h5, h6, p, pre, li, blockquote").unwrap();
    let noise = Selector::parse(
        "nav, aside, footer, form, script, style, noscript, template, [hidden], [aria-hidden=true]",
    )
    .unwrap();
    // Prefer article markup, then the main region. Use substantial text blocks
    // in the body as a fallback for sites with no semantic article markup.
    for region in [
        "[itemprop=articleBody]",
        "article",
        "main, [role=main]",
        "body",
    ] {
        let minimum_length = if region == "body" { 80 } else { 1 };
        let region = Selector::parse(region).unwrap();
        let best = doc
            .select(&region)
            .map(|root| {
                root.select(&blocks)
                    .filter(|block| {
                        !block
                            .ancestors()
                            .filter_map(ElementRef::wrap)
                            .any(|ancestor| noise.matches(&ancestor) || blocks.matches(&ancestor))
                    })
                    .map(|block| {
                        let text: String = block
                            .descendants()
                            .filter(|node| {
                                !node
                                    .ancestors()
                                    .filter_map(ElementRef::wrap)
                                    .any(|el| noise.matches(&el))
                            })
                            .filter_map(|node| node.value().as_text().map(|text| &**text))
                            .collect();
                        if block.value().name() == "pre" {
                            text.trim_matches('\n').to_string()
                        } else {
                            text.split_whitespace().collect::<Vec<_>>().join(" ")
                        }
                    })
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n")
            })
            .max_by_key(String::len);
        if let Some(text) = best.filter(|text| text.chars().count() >= minimum_length) {
            return Some(text);
        }
    }
    None
}
