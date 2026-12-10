use anyhow::{Result, anyhow};
use quick_xml::Reader;
use quick_xml::events::Event;
use rusqlite::{Connection, OptionalExtension, params};
use std::sync::Mutex;

use crate::store;

use super::{
    DEFAULT_RSS_ACCOUNT_TITLE, feed_host_label, filed_folder, keep_feed_folder, normalize_feed_url,
    now_unix, rss_subscription_id,
};

// ---- OPML import / export ---------------------------------------------------

/// The `<head><title>` exports before feed folders carried, over a single
/// outline named after the account that held every feed.
const LEGACY_EXPORT_TITLE: &str = "Meron Feeds";
/// The `<opml>` attribute exports with feed folders carry, so one titled like
/// a legacy export is not read as one.
const FOLDERS_MARKER: &str = "meron:folders";

/// Serialize a single RSS account's feeds to an OPML 2.0 document titled after
/// the account: a folder `<outline>` per feed folder, holding an
/// `<outline type="rss">` per enabled subscription filed in it, then the
/// feeds in no folder. Round-trips with [`import_opml`].
pub fn export_opml(conn: &Connection, account: &str) -> Result<String> {
    let display_name: String = match conn
        .query_row(
            "SELECT display_name FROM accounts WHERE id = ?1 AND engine = 'rss'",
            params![account],
            |row| row.get(0),
        )
        .optional()?
    {
        Some(name) => name,
        None => return Err(anyhow!("unknown RSS account: {account}")),
    };

    let title = if display_name.trim().is_empty() {
        DEFAULT_RSS_ACCOUNT_TITLE
    } else {
        display_name.trim()
    };

    // Folders first, by name, then the feeds in none.
    let mut sub_stmt = conn.prepare(
        "SELECT folder, title, feed_title, url, site_url FROM subscriptions
         WHERE account = ?1 AND enabled = 1
         ORDER BY folder = '', folder COLLATE NOCASE, folder, title COLLATE NOCASE, url",
    )?;
    let feeds = sub_stmt
        .query_map(params![account], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut body = String::new();
    let mut open_folder: Option<String> = None;
    for (folder, title, feed_title, url, site_url) in feeds {
        if open_folder.as_deref() != Some(folder.as_str()) {
            if open_folder.take().is_some_and(|open| !open.is_empty()) {
                body.push_str("    </outline>\n");
            }
            if !folder.is_empty() {
                body.push_str(&format!(
                    "    <outline text=\"{0}\" title=\"{0}\">\n",
                    xml_escape(&folder)
                ));
            }
            open_folder = Some(folder.clone());
        }
        let indent = if folder.is_empty() { "    " } else { "      " };
        let label = [title.trim(), feed_title.trim()]
            .into_iter()
            .find(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| feed_host_label(&url));
        body.push_str(&format!(
            "{indent}<outline type=\"rss\" text=\"{0}\" title=\"{0}\" xmlUrl=\"{1}\"",
            xml_escape(&label),
            xml_escape(url.trim()),
        ));
        if !site_url.trim().is_empty() {
            body.push_str(&format!(" htmlUrl=\"{}\"", xml_escape(site_url.trim())));
        }
        body.push_str("/>\n");
    }
    if open_folder.is_some_and(|open| !open.is_empty()) {
        body.push_str("    </outline>\n");
    }

    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <opml version=\"2.0\" xmlns:meron=\"https://meron.nonbili.jp/opml\" {FOLDERS_MARKER}=\"1\">\n  \
         <head>\n    <title>{}</title>\n  </head>\n  \
         <body>\n{body}  </body>\n</opml>\n",
        xml_escape(title)
    ))
}

/// Import an OPML document into an existing RSS account. Every feed in the
/// document is added to `account`, filed in the folder `<outline>` that holds
/// it (the innermost, as Meron's folders do not nest), or in none. An export
/// from before feed folders, all of whose feeds sit in one outline named after
/// the account, comes back with them in no folder. Subscriptions are inserted
/// without fetching (deduped by URL across all accounts) — the next sync pulls
/// their items. Returns the number of feeds actually added (existing feeds are
/// skipped and keep their folder).
pub fn import_opml(db: &Mutex<Connection>, opml: &str, account: &str) -> Result<u32> {
    let feeds = parse_opml(opml)?;
    let conn = db.lock().unwrap();

    // The target account must exist and be RSS.
    match store::account_engine(&conn, account)?.as_deref() {
        Some("rss") => {}
        Some(other) => return Err(anyhow!("account {account} is not RSS (engine={other})")),
        None => return Err(anyhow!("unknown account: {account}")),
    }

    let tx = conn.unchecked_transaction()?;
    let mut imported = 0u32;
    let now = now_unix();

    for feed in feeds {
        let Ok(url) = normalize_feed_url(&feed.xml_url) else {
            continue;
        };
        let sub_id = rss_subscription_id(&url);
        let title = feed.title.trim();
        let folder = filed_folder(&tx, account, &feed.folder)?;
        // INSERT OR IGNORE: the `url` column is UNIQUE, so a feed already
        // subscribed (in this or any account) is skipped, not duplicated.
        let added = tx.execute(
            "INSERT OR IGNORE INTO subscriptions
               (id, account, url, title, site_url, feed_title, enabled, created_at, updated_at,
                folder)
             VALUES(?1, ?2, ?3, ?4, ?5, ?4, 1, ?6, ?6, ?7)",
            params![
                sub_id,
                account,
                url,
                title,
                feed.html_url.trim(),
                now,
                folder
            ],
        )?;
        if added > 0 {
            keep_feed_folder(&tx, account, &folder)?;
        }
        imported += added as u32;
    }

    tx.commit()?;
    Ok(imported)
}

struct OpmlFeed {
    /// The title of the innermost folder outline holding the feed, or empty.
    folder: String,
    title: String,
    xml_url: String,
    html_url: String,
}

/// A frame on the outline-nesting stack: a folder carries its title; a feed
/// carries nothing.
enum OpmlFrame {
    Folder(String),
    Feed,
}

/// Parse an OPML document into its feeds, each with the folder holding it.
fn parse_opml(xml: &str) -> Result<Vec<OpmlFeed>> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut feeds: Vec<OpmlFeed> = Vec::new();
    let mut stack: Vec<OpmlFrame> = Vec::new();
    // For recognizing an export from before feed folders.
    let mut head_title: Option<String> = None;
    let mut in_head_title = false;
    let mut top_level: Vec<bool> = Vec::new();
    let mut has_folders = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(Event::Start(e)) if e.name().as_ref() == "outline" => {
                let (label, xml_url, html_url) = parse_outline_attrs(&e)?;
                if stack.is_empty() {
                    top_level.push(xml_url.is_empty());
                }
                if !xml_url.is_empty() {
                    feeds.push(OpmlFeed {
                        folder: enclosing_folder(&stack),
                        title: label,
                        xml_url,
                        html_url,
                    });
                    stack.push(OpmlFrame::Feed);
                } else {
                    stack.push(OpmlFrame::Folder(label));
                }
            }
            Ok(Event::Empty(e)) if e.name().as_ref() == "outline" => {
                let (label, xml_url, html_url) = parse_outline_attrs(&e)?;
                if stack.is_empty() {
                    top_level.push(false);
                }
                // Self-closing outlines are feeds; an empty folder has no feeds.
                if !xml_url.is_empty() {
                    feeds.push(OpmlFeed {
                        folder: enclosing_folder(&stack),
                        title: label,
                        xml_url,
                        html_url,
                    });
                }
            }
            Ok(Event::End(e)) if e.name().as_ref() == "outline" => {
                stack.pop();
            }
            Ok(Event::Start(e)) if e.name().as_ref() == "opml" => {
                has_folders = e
                    .attributes()
                    .flatten()
                    .any(|attr| attr.key.as_ref() == FOLDERS_MARKER);
            }
            Ok(Event::Start(e)) if e.name().as_ref() == "title" && stack.is_empty() => {
                in_head_title = head_title.is_none();
                if in_head_title {
                    head_title = Some(String::new());
                }
            }
            Ok(Event::Text(text)) if in_head_title => {
                if let Some(title) = &mut head_title {
                    title.push_str(&text.into_inner());
                }
            }
            Ok(Event::GeneralRef(r)) if in_head_title => {
                if let Some(title) = &mut head_title {
                    title.push_str(
                        &crate::xml_ref::resolve(&r).map_err(|e| anyhow!("invalid OPML: {e}"))?,
                    );
                }
            }
            Ok(Event::End(e)) if e.name().as_ref() == "title" => {
                in_head_title = false;
            }
            Ok(_) => {}
            Err(e) => return Err(anyhow!("invalid OPML: {e}")),
        }
        buf.clear();
    }
    // Before feed folders, an export held one folder outline named after the
    // account, which is no folder of the feeds in it.
    if !has_folders
        && head_title.as_deref().map(str::trim) == Some(LEGACY_EXPORT_TITLE)
        && top_level == [true]
    {
        for feed in &mut feeds {
            feed.folder.clear();
        }
    }
    Ok(feeds)
}

/// The title of the innermost folder outline on `stack`.
fn enclosing_folder(stack: &[OpmlFrame]) -> String {
    stack
        .iter()
        .rev()
        .find_map(|frame| match frame {
            OpmlFrame::Folder(title) => Some(title.clone()),
            OpmlFrame::Feed => None,
        })
        .unwrap_or_default()
}

/// Pull the display label (`text`, falling back to `title`) and feed/site URLs
/// off an `<outline>` element, with XML entities decoded.
fn parse_outline_attrs(e: &quick_xml::events::BytesStart) -> Result<(String, String, String)> {
    let mut text = String::new();
    let mut title = String::new();
    let mut xml_url = String::new();
    let mut html_url = String::new();
    for attr in e.attributes() {
        let attr = attr.map_err(|err| anyhow!("invalid OPML attribute: {err}"))?;
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|err| anyhow!("invalid OPML attribute value: {err}"))?
            .to_string();
        match attr.key.as_ref() {
            "xmlUrl" | "xmlurl" => xml_url = value,
            "htmlUrl" | "htmlurl" => html_url = value,
            "text" => text = value,
            "title" => title = value,
            _ => {}
        }
    }
    let label = if !text.trim().is_empty() { text } else { title };
    Ok((label.trim().to_string(), xml_url, html_url))
}

/// Escape a string for inclusion in an XML attribute value.
fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}
