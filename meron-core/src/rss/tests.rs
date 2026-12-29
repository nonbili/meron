use super::*;
use crate::store::RssMedia;

/// Keep these tests' files out of the user's cache. One folder for them all, as
/// they run at the same time and each other's would replace it midway.
fn use_test_media_dir() {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| {
        let media = std::env::temp_dir().join(format!("meron-rss-test-{}", std::process::id()));
        unsafe { std::env::set_var("MERON_MEDIA_DIR", &media) };
    });
}

fn read_thread(conn: &Connection, thread_id: &str) -> Result<Vec<Value>> {
    let (items, _) = read_page_json(conn, thread_id, None, None)?;
    Ok(items)
}

/// [`recent`] with its cards as the JSON the frontends get.
fn recent_json(
    conn: &Connection,
    account: &str,
    folder: &str,
    query: &str,
    filter: &str,
    limit: i64,
) -> Result<Vec<Value>> {
    Ok(recent(conn, account, folder, query, filter, limit)?
        .iter()
        .map(ThreadCard::to_json)
        .collect())
}

/// [`read_thread_page`] with its items as the JSON the frontends get.
fn read_page_json(
    conn: &Connection,
    thread_id: &str,
    before_cursor: Option<(i64, String)>,
    limit: Option<u32>,
) -> Result<(Vec<Value>, Option<String>)> {
    let (items, cursor) = read_thread_page(conn, thread_id, before_cursor, limit)?;
    let items = items
        .into_iter()
        .map(|item| serde_json::to_value(item).unwrap())
        .collect();
    Ok((items, cursor))
}

fn entry(id: &str, link: &str, title: &str, published: i64) -> feed_rs::model::Entry {
    let mut e = feed_rs::model::Entry::default();
    e.id = id.to_string();
    if !link.is_empty() {
        e.links = vec![feed_rs::model::Link {
            href: link.to_string(),
            target: None,
            rel: None,
            media_type: None,
            href_lang: None,
            title: None,
            length: None,
        }];
    }
    if !title.is_empty() {
        e.title = Some(feed_rs::model::Text {
            content_type: "text/plain".parse().unwrap(),
            src: None,
            content: title.to_string(),
        });
    }
    if published != 0 {
        e.published = jiff::Timestamp::from_second(published)
            .ok()
            .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::UTC));
    }
    e
}

#[test]
fn item_identity_prefers_guid_then_link_then_fallback() {
    let with_guid = parse_item(
        &entry("guid-1", "https://example.com/a", "A", 1700000000),
        1,
    );
    let changed_link = parse_item(
        &entry("guid-1", "https://example.com/changed", "A", 1700000000),
        1,
    );
    assert_eq!(
        with_guid.as_ref().unwrap().item_key,
        changed_link.as_ref().unwrap().item_key,
        "GUID should be stable across link changes"
    );

    let link_only = parse_item(&entry("", "https://example.com/a", "A", 0), 1);
    let same_link = parse_item(&entry("", "https://example.com/a", "Different", 0), 1);
    assert_eq!(
        link_only.as_ref().unwrap().item_key,
        same_link.as_ref().unwrap().item_key,
        "link should be stable when GUID is absent"
    );

    let fallback = parse_item(&entry("", "", "A", 1700000000), 1);
    assert!(!fallback.unwrap().item_key.is_empty());
}

#[test]
fn comment_links_do_not_change_article_url_or_existing_item_key() {
    let url = serve_feed(
        r#"<rss version="2.0" xmlns:wfw="http://wellformedweb.org/CommentAPI/">
  <channel>
    <title>Example</title>
    <item>
      <title>Example article</title>
      <wfw:commentRss>https://example.com/article/comments.xml</wfw:commentRss>
      <comments>https://example.com/article#comments</comments>
      <link>https://example.com/article</link>
    </item>
  </channel>
</rss>"#,
    );
    let feed = fetch_feed(&url, "", "").unwrap().feed.unwrap();
    let item = parse_item(&feed.entries[0], 1).unwrap();
    assert_eq!(item.extra.link, "https://example.com/article");
    // This is the ID generated for this entry by feed-rs 2.3.1.
    assert_eq!(
        item.item_key,
        stable_hash("b5a72fff231d0f4983ace0c20748927e")
    );
}

#[test]
fn fractional_feed_timestamps_before_the_epoch_round_down() {
    let feed = parse::parse_feed(
        br#"<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Example</title>
  <entry>
    <id>example-article</id>
    <title>Example article</title>
    <published>1969-12-31T23:59:58.250Z</published>
    <updated>1969-12-31T23:59:59.500Z</updated>
  </entry>
</feed>"#,
    )
    .unwrap();
    let item = parse_item(&feed.entries[0], 1).unwrap();
    assert_eq!(item.extra.published_at, -2);
    assert_eq!(item.extra.updated_at, -1);
}

#[test]
fn import_opml_accepts_inoreader_export() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES('rss-acct', 'rss', 'rss', 'RSS', '{}')",
        [],
    )
    .unwrap();
    let db = Mutex::new(conn);
    let opml = r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="1.0">
  <head>
    <title>Feeds exported from Reader</title>
  </head>
  <body>
    <outline text="Tech" title="Tech">
      <outline text="Feed One" title="Feed One" type="rss" xmlUrl="https://feeds.example.test/one.xml" htmlUrl="https://example.test/one"/>
      <outline text="Feed Two" title="Feed Two" type="rss" xmlUrl="https://feeds.example.test/two.xml" htmlUrl="https://example.test/two"/>
    </outline>
    <outline text="News" title="News">
      <outline text="Feed Three" title="Feed Three" type="rss" xmlUrl="https://feeds.example.test/three.xml" htmlUrl="https://example.test/three"/>
    </outline>
  </body>
</opml>"#;

    assert_eq!(import_opml(&db, opml, "rss-acct").unwrap(), 3);
    // Each feed lands in the folder that held it.
    assert_eq!(
        feed_folders(&db.lock().unwrap(), "rss-acct"),
        [
            ("https://feeds.example.test/one.xml".into(), "Tech".into()),
            ("https://feeds.example.test/three.xml".into(), "News".into()),
            ("https://feeds.example.test/two.xml".into(), "Tech".into()),
        ]
    );
}

fn feed_folders(conn: &Connection, account: &str) -> Vec<(String, String)> {
    let mut stmt = conn
        .prepare("SELECT url, folder FROM subscriptions WHERE account = ?1 ORDER BY url")
        .unwrap();
    stmt.query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

#[test]
fn move_feed_reassigns_subscription_and_preserves_items() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES('rss-one', 'rss', 'rss', 'One', '{}'),
                   ('rss-two', 'rss', 'rss', 'Two', '{}')",
        [],
    )
    .unwrap();
    conn.execute(
            "INSERT INTO subscriptions(id, account, url, title, feed_title, etag, last_modified, enabled)
             VALUES('feed-1', 'rss-one', 'https://example.com/feed', 'Example', 'Example Feed', 'etag-1', 'mod-1', 1)",
            [],
        )
        .unwrap();
    store::upsert_rss_item(
        &conn,
        "rss-one",
        "feed-1",
        "item-1",
        "Post",
        false,
        None,
        &RssItemExtra {
            author: "Author".to_string(),
            link: "https://example.com/post".to_string(),
            summary: "Summary".to_string(),
            content: String::new(),
            images: vec![],
            videos: vec![],
            published_at: 10,
            updated_at: 0,
            fetched_at: 11,
        },
    )
    .unwrap();
    conn.execute(
            "UPDATE messages SET starred = 1 WHERE account = 'rss-one' AND folder = 'feed-1' AND msg_id = 'item-1'",
            [],
        )
        .unwrap();

    set_feed_folder(&conn, "rss-one#rss#feed-1", "News").unwrap();
    let res = move_feed(&conn, "rss-one#rss#feed-1", "rss-two", None).unwrap();
    assert_eq!(res["thread_id"], "rss-two#rss#feed-1");

    // It arrives in no folder: the old account's folders mean nothing there.
    let (sub_account, folder): (String, String) = conn
        .query_row(
            "SELECT account, folder FROM subscriptions WHERE id = 'feed-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(sub_account, "rss-two");
    assert_eq!(folder, "");

    // Moved with a folder, it is filed there in the same write; within the
    // account, too.
    move_feed(&conn, "rss-two#rss#feed-1", "rss-one", Some(" Tech ")).unwrap();
    let folder_now = || -> (String, String) {
        conn.query_row(
            "SELECT account, folder FROM subscriptions WHERE id = 'feed-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
    };
    assert_eq!(folder_now(), ("rss-one".into(), "Tech".into()));
    move_feed(&conn, "rss-one#rss#feed-1", "rss-one", None).unwrap();
    assert_eq!(folder_now(), ("rss-one".into(), "Tech".into()));
    move_feed(&conn, "rss-one#rss#feed-1", "rss-one", Some("inbox")).unwrap();
    assert_eq!(folder_now(), ("rss-one".into(), "".into()));
    move_feed(&conn, "rss-one#rss#feed-1", "rss-two", None).unwrap();

    let (item_account, seen, starred): (String, i64, i64) = conn
            .query_row(
                "SELECT account, seen, starred FROM messages WHERE folder = 'feed-1' AND msg_id = 'item-1'",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .unwrap();
    assert_eq!(item_account, "rss-two");
    assert_eq!(seen, 1);
    assert_eq!(starred, 1);
}

fn feed_named(conn: &Connection, title: &str, feed_title: &str) {
    crate::store::run_migrations(conn).unwrap();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES('rss-one', 'rss', 'rss', 'News', '{}')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, feed_title, enabled)
             VALUES('feed-1', 'rss-one', 'https://example.com/feed', ?1, ?2, 1)",
        params![title, feed_title],
    )
    .unwrap();
}

fn feed_title_now(conn: &Connection) -> String {
    conn.query_row(
        "SELECT title FROM subscriptions WHERE id = 'feed-1'",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

#[test]
fn rename_feed_sets_the_listed_name_and_leaves_the_feeds_own_alone() {
    let conn = Connection::open_in_memory().unwrap();
    feed_named(
        &conn,
        "Reuters: World News | Top Stories",
        "Reuters: World News | Top Stories",
    );

    let res = rename_feed(&conn, "rss-one#rss#feed-1", "  Reuters\n ").unwrap();
    assert_eq!(res["title"], "Reuters");
    assert_eq!(feed_title_now(&conn), "Reuters");
    let feed_title: String = conn
        .query_row(
            "SELECT feed_title FROM subscriptions WHERE id = 'feed-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(feed_title, "Reuters: World News | Top Stories");
    // The name is what the thread list shows.
    let threads = recent_json(&conn, "rss-one", "", "", "", 10).unwrap();
    assert_eq!(threads[0]["subject"], "Reuters");
}

#[test]
fn rename_feed_with_an_empty_name_restores_the_feeds_own() {
    let conn = Connection::open_in_memory().unwrap();
    feed_named(&conn, "Reuters", "Reuters: World News");

    let res = rename_feed(&conn, "rss-one#rss#feed-1", "   ").unwrap();
    assert_eq!(res["title"], "Reuters: World News");
    assert_eq!(feed_title_now(&conn), "Reuters: World News");
}

#[test]
fn rename_feed_rejects_unknown_feeds() {
    let conn = Connection::open_in_memory().unwrap();
    feed_named(&conn, "Reuters", "Reuters");
    assert!(rename_feed(&conn, "rss-one#rss#missing", "X").is_err());
    assert!(rename_feed(&conn, "garbage", "X").is_err());
}

#[test]
fn move_feed_rejects_non_rss_target() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES('rss-one', 'rss', 'rss', 'One', '{}'),
                   ('mail-one', 'mail', 'custom', 'Mail', '{}')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, enabled)
             VALUES('feed-1', 'rss-one', 'https://example.com/feed', 'Example', 1)",
        [],
    )
    .unwrap();

    let err = move_feed(&conn, "rss-one#rss#feed-1", "mail-one", None).unwrap_err();
    assert!(err.to_string().contains("is not RSS"));
}

#[test]
fn normalize_adds_scheme_and_requires_host() {
    assert_eq!(
        normalize_feed_url("example.com/feed").unwrap(),
        "https://example.com/feed"
    );
    assert!(normalize_feed_url("   ").is_err());
    assert!(normalize_feed_url("ftp://example.com").is_err());
}

#[test]
fn discovers_feed_link_from_html_head() {
    let html = r#"<html><head><link rel="alternate" type="application/rss+xml" href="/feed.xml"></head><body></body></html>"#;
    assert_eq!(
        discover_feed_url("https://example.com/", html).as_deref(),
        Some("https://example.com/feed.xml")
    );
}

#[test]
fn new_account_ids_are_unique_and_prefixed() {
    let a = new_account_id();
    let b = new_account_id();
    assert!(a.starts_with("rss-"));
    assert!(b.starts_with("rss-"));
    assert_ne!(a, b, "each account gets a distinct id (no name grouping)");
}

#[test]
fn sniff_image_ext_recognizes_images_and_rejects_error_bodies() {
    assert_eq!(
        sniff_image_ext(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00]),
        Some("jpg")
    );
    assert_eq!(sniff_image_ext(b"\x89PNG\r\n\x1a\n....."), Some("png"));
    assert_eq!(sniff_image_ext(b"GIF89a....."), Some("gif"));
    assert_eq!(
        sniff_image_ext(b"RIFF\x00\x00\x00\x00WEBPVP8 "),
        Some("webp")
    );
    assert_eq!(sniff_image_ext(b"<svg xmlns=\"...\">"), Some("svg"));
    // The HTTP-200 text bodies that previously poisoned the cache.
    assert_eq!(sniff_image_ext(b"URL signature expired"), None);
    assert_eq!(sniff_image_ext(b""), None);
}

#[test]
fn clean_feed_text_strips_html() {
    assert_eq!(
        clean_feed_text("<p>Hello <strong>world</strong>.</p>"),
        "Hello world."
    );
    assert_eq!(
        clean_feed_text("<p>Line 1</p><p>Line 2</p>"),
        "Line 1\nLine 2"
    );
    assert_eq!(clean_feed_text("Hello<br>world"), "Hello\nworld");
}

#[test]
fn extract_image_urls_collects_dedupes_and_skips_data_uris() {
    let html = r#"<p>caption</p>
            <img src="https://cdn.example.com/a/1.jpg">
            <img src="https://cdn.example.com/a/2.png">
            <img src="https://cdn.example.com/a/1.jpg">
            <img src="data:image/png;base64,AAAA">
            <img src="https://cdn.example.com/open/rss" width="1" height="1">
            <img src="https://cdn.example.com/open/rss2" width="0" height="0">
            <img>"#;
    assert_eq!(
        extract_image_urls(html),
        vec![
            "https://cdn.example.com/a/1.jpg".to_string(),
            "https://cdn.example.com/a/2.png".to_string(),
        ]
    );
    assert!(extract_image_urls("  ").is_empty());
}

#[test]
fn read_thread_exposes_inline_images_as_url_attachments() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, enabled)
             VALUES('feed-1', 'rss-acct', 'https://example.com/feed', 'Example Feed', 1)",
        [],
    )
    .unwrap();
    store::upsert_rss_item(
        &conn,
        "rss-acct",
        "feed-1",
        "item-1",
        "Post",
        true,
        None,
        &RssItemExtra {
            author: String::new(),
            link: "https://example.com/post".to_string(),
            summary: "Caption".to_string(),
            content: String::new(),
            images: vec![RssMedia {
                url: "https://cdn.example.com/p/1.jpg".to_string(),
                key: None,
            }],
            videos: Vec::new(),
            published_at: 1_700_000_000,
            updated_at: 0,
            fetched_at: 1_700_000_100,
        },
    )
    .unwrap();

    let items = read_thread(&conn, "rss-acct#rss#feed-1").unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["has_attachments"], true);
    let attachments = items[0]["attachments"].as_array().unwrap();
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0]["url"], "https://cdn.example.com/p/1.jpg");
    assert_eq!(attachments[0]["filename"], "1.jpg");
    assert!(attachments[0]["key"].is_null());
}

#[test]
fn extract_video_urls_handles_src_and_source_children() {
    let html = r#"<p>caption</p>
            <video controls><source src="https://cdn.example.com/v/1.mp4"></video>
            <video src="https://cdn.example.com/v/2.webm" controls></video>
            <video><source src="https://cdn.example.com/v/1.mp4"></video>
            <video><source src="data:video/mp4;base64,AAAA"></video>"#;
    assert_eq!(
        extract_video_urls(html),
        vec![
            "https://cdn.example.com/v/1.mp4".to_string(),
            "https://cdn.example.com/v/2.webm".to_string(),
        ]
    );
    assert!(extract_video_urls("  ").is_empty());
}

#[test]
fn read_thread_exposes_inline_videos_as_remote_attachments() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, enabled)
             VALUES('feed-1', 'rss-acct', 'https://example.com/feed', 'Example Feed', 1)",
        [],
    )
    .unwrap();
    store::upsert_rss_item(
        &conn,
        "rss-acct",
        "feed-1",
        "item-1",
        "Post",
        true,
        None,
        &RssItemExtra {
            author: String::new(),
            link: "https://example.com/post".to_string(),
            summary: "Caption".to_string(),
            content: String::new(),
            images: Vec::new(),
            videos: vec![RssMedia {
                url: "https://media.example.test/link/abc/media/1".to_string(),
                key: None,
            }],
            published_at: 1_700_000_000,
            updated_at: 0,
            fetched_at: 1_700_000_100,
        },
    )
    .unwrap();

    let items = read_thread(&conn, "rss-acct#rss#feed-1").unwrap();
    assert_eq!(items.len(), 1);
    let attachments = items[0]["attachments"].as_array().unwrap();
    assert_eq!(attachments.len(), 1);
    assert_eq!(
        attachments[0]["url"],
        "https://media.example.test/link/abc/media/1"
    );
    assert_eq!(attachments[0]["mime"], "video/mp4");
    assert!(attachments[0]["key"].is_null());
}

#[test]
fn starred_items_returns_only_starred_rows_across_subscriptions() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    for (sub, account, url, title) in [
        ("feed-1", "rss-acct", "https://example.com/feed", "Feed One"),
        (
            "feed-2",
            "rss-other",
            "https://other.example/feed",
            "Feed Two",
        ),
    ] {
        conn.execute(
            "INSERT INTO subscriptions(id, account, url, title, enabled)
                 VALUES(?1, ?2, ?3, ?4, 1)",
            params![sub, account, url, title],
        )
        .unwrap();
    }
    let extra = |published_at: i64| RssItemExtra {
        author: String::new(),
        link: "https://example.com/post".to_string(),
        summary: "Caption".to_string(),
        content: String::new(),
        images: Vec::new(),
        videos: Vec::new(),
        published_at,
        updated_at: 0,
        fetched_at: published_at + 100,
    };
    store::upsert_rss_item(
        &conn,
        "rss-acct",
        "feed-1",
        "item-1",
        "Old starred",
        true,
        None,
        &extra(1_700_000_000),
    )
    .unwrap();
    store::upsert_rss_item(
        &conn,
        "rss-acct",
        "feed-1",
        "item-2",
        "Unstarred",
        true,
        None,
        &extra(1_700_000_500),
    )
    .unwrap();
    store::upsert_rss_item(
        &conn,
        "rss-other",
        "feed-2",
        "item-3",
        "New starred",
        true,
        None,
        &extra(1_700_001_000),
    )
    .unwrap();
    store::update_rss_item_starred(&conn, "rss-acct", "feed-1", "item-1", true).unwrap();
    store::update_rss_item_starred(&conn, "rss-other", "feed-2", "item-3", true).unwrap();

    let items = starred_items(&conn, 10).unwrap();
    assert_eq!(
        items.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        vec!["rss-other#rss#feed-2#item-3", "rss-acct#rss#feed-1#item-1",]
    );
    assert!(items.iter().all(|m| m.starred));
    assert_eq!(items[0].from_name, "Feed Two");
}

#[test]
fn recent_and_read_thread_build_bridge_messages() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, enabled)
             VALUES('feed-1', 'rss-acct', 'https://example.com/feed', 'Example Feed', 1)",
        [],
    )
    .unwrap();
    store::upsert_rss_item(
        &conn,
        "rss-acct",
        "feed-1",
        "item-1",
        "Hello RSS",
        true,
        None,
        &RssItemExtra {
            author: String::new(),
            link: "https://example.com/post".to_string(),
            summary: "Hello world.".to_string(),
            content: String::new(),
            images: Vec::new(),
            videos: Vec::new(),
            published_at: 1_700_000_000,
            updated_at: 0,
            fetched_at: 1_700_000_100,
        },
    )
    .unwrap();

    let threads = recent_json(&conn, "rss-acct", "", "", "", 10).unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0]["subject"], "Example Feed");
    assert_eq!(threads[0]["from_name"], "Example Feed");
    assert_eq!(threads[0]["preview"], "Hello RSS - Hello world.");
    assert_eq!(threads[0]["unread"], true);

    let thread_id = threads[0]["thread_id"].as_str().unwrap().to_string();
    assert!(parse_thread_id(&thread_id).is_some());

    let items = read_thread(&conn, &thread_id).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["subject"], "Hello RSS");
    assert_eq!(items[0]["body"], "Hello world.");
    assert_eq!(items[0]["link"], "https://example.com/post");
    assert_eq!(items[0]["unread"], true);
}

// ---- test helpers for the additions below -------------------------------

fn rss_conn_with_feed(account: &str, sub: &str) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES(?1, 'rss', 'rss', 'RSS', '{}')",
        params![account],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, feed_title, enabled)
             VALUES(?1, ?2, 'https://example.com/feed', 'Example Feed', 'Example Feed', 1)",
        params![sub, account],
    )
    .unwrap();
    conn
}

fn insert_item(conn: &Connection, account: &str, sub: &str, key: &str, published_at: i64) {
    store::upsert_rss_item(
        conn,
        account,
        sub,
        key,
        key,
        true,
        None,
        &RssItemExtra {
            author: String::new(),
            link: "https://example.com/post".to_string(),
            summary: "Caption".to_string(),
            content: String::new(),
            images: Vec::new(),
            videos: Vec::new(),
            published_at,
            updated_at: 0,
            fetched_at: published_at + 100,
        },
    )
    .unwrap();
}

// ---- thread list filters -------------------------------------------------

#[test]
fn recent_filters_feeds_by_unread_and_starred() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, feed_title, enabled)
             VALUES('feed-2', 'rss-acct', 'https://example.com/two', 'Second Feed', 'Second Feed', 1)",
        [],
    )
    .unwrap();
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    insert_item(&conn, "rss-acct", "feed-2", "item-2", 200);
    // feed-2 is fully read but holds the only starred item.
    store::update_rss_item_seen(&conn, "rss-acct", "feed-2", "item-2", true).unwrap();
    store::update_rss_item_starred(&conn, "rss-acct", "feed-2", "item-2", true).unwrap();

    let titles = |filter: &str| {
        recent_json(&conn, "rss-acct", "", "", filter, 10)
            .unwrap()
            .iter()
            .map(|thread| thread["subject"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    // The "All" card leads each list, and filters like a feed.
    assert_eq!(
        titles(""),
        ["All", "Second Feed", "Example Feed"],
        "no filter keeps every feed"
    );
    assert_eq!(titles("unread"), ["All", "Example Feed"]);
    assert_eq!(titles("starred"), ["All", "Second Feed"]);
    let starred = recent_json(&conn, "rss-acct", "", "", "starred", 10).unwrap();
    assert_eq!(starred[1]["starred"], false);
    assert_eq!(starred[1]["has_starred_items"], true);

    mark_account_read(&conn, "rss-acct").unwrap();
    mark_items_starred(&conn, "rss-acct#rss#feed-2", &["item-2".into()], false).unwrap();
    assert!(titles("unread").is_empty());
    assert!(titles("starred").is_empty());
}

#[test]
fn recent_reads_search_operators_against_feed_items() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, feed_title, enabled)
             VALUES('feed-2', 'rss-acct', 'https://example.com/two', 'Second Feed', 'Second Feed', 1)",
        [],
    )
    .unwrap();
    insert_item(&conn, "rss-acct", "feed-1", "launch-notes", 100);
    insert_item(&conn, "rss-acct", "feed-2", "weekly-digest", 1_800_000_000);
    store::update_rss_item_seen(&conn, "rss-acct", "feed-2", "weekly-digest", true).unwrap();
    store::update_rss_item_starred(&conn, "rss-acct", "feed-2", "weekly-digest", true).unwrap();

    let titles = |query: &str| {
        recent_json(&conn, "rss-acct", "", query, "", 10)
            .unwrap()
            .iter()
            .map(|thread| thread["subject"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(titles("launch"), ["Example Feed"]);
    assert_eq!(titles("from:second"), ["Second Feed"]);
    assert_eq!(titles("subject:digest"), ["Second Feed"]);
    assert_eq!(titles("is:unread"), ["Example Feed"]);
    assert_eq!(titles("is:starred"), ["Second Feed"]);
    assert_eq!(titles("after:2020/01/01"), ["Second Feed"]);
    assert_eq!(titles("before:2020/01/01 caption"), ["Example Feed"]);
    assert!(titles("to:me@example.com").is_empty());
    conn.execute(
        "UPDATE messages SET json = json_set(json, '$.images', json('[{\"url\":\"https://x.y/a.png\"}]'))
         WHERE folder = 'feed-2'",
        [],
    )
    .unwrap();
    assert_eq!(titles("has:attachment"), ["Second Feed"]);
}

// ---- read_thread_page pagination ----------------------------------------

#[test]
fn read_thread_page_walks_backwards_with_cursor() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    insert_item(&conn, "rss-acct", "feed-1", "item-2", 200);
    insert_item(&conn, "rss-acct", "feed-1", "item-3", 300);

    // First page (limit 2): the two newest items, ascending within the page,
    // plus a cursor pointing at the oldest item on the page.
    let (page1, cursor1) = read_page_json(&conn, "rss-acct#rss#feed-1", None, Some(2)).unwrap();
    assert_eq!(
        page1
            .iter()
            .map(|m| m["subject"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["item-2", "item-3"],
    );
    let cursor1 = cursor1.expect("more items remain, cursor must be present");
    assert_eq!(cursor1, "ts:200:item-2");

    // Second page from that cursor: the remaining older item, no further cursor.
    let (page2, cursor2) = read_page_json(
        &conn,
        "rss-acct#rss#feed-1",
        Some((200, "item-2".into())),
        Some(2),
    )
    .unwrap();
    assert_eq!(
        page2
            .iter()
            .map(|m| m["subject"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["item-1"],
    );
    assert!(cursor2.is_none(), "last page must not yield a cursor");
}

#[test]
fn read_thread_page_unpaginated_returns_all_ascending() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    insert_item(&conn, "rss-acct", "feed-1", "item-2", 300);
    insert_item(&conn, "rss-acct", "feed-1", "item-3", 200);

    let (items, cursor) = read_page_json(&conn, "rss-acct#rss#feed-1", None, None).unwrap();
    assert!(cursor.is_none());
    assert_eq!(
        items
            .iter()
            .map(|m| m["subject"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["item-1", "item-3", "item-2"], // ts 100, 200, 300 ascending
    );
}

// ---- mark read / starred lifecycle --------------------------------------

fn seen_starred(conn: &Connection, sub: &str, key: &str) -> (i64, i64) {
    conn.query_row(
        "SELECT seen, starred FROM messages WHERE folder = ?1 AND msg_id = ?2",
        params![sub, key],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    )
    .unwrap()
}

#[test]
fn mark_items_then_thread_read() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    insert_item(&conn, "rss-acct", "feed-1", "item-2", 200);

    // Marking one item read leaves the other untouched.
    mark_items_read(&conn, "rss-acct#rss#feed-1", &["item-1".into()], true).unwrap();
    assert_eq!(seen_starred(&conn, "feed-1", "item-1").0, 1);
    assert_eq!(seen_starred(&conn, "feed-1", "item-2").0, 0);

    // Marking the thread read flips the whole feed.
    mark_thread_read(&conn, "rss-acct#rss#feed-1", true).unwrap();
    assert_eq!(seen_starred(&conn, "feed-1", "item-1").0, 1);
    assert_eq!(seen_starred(&conn, "feed-1", "item-2").0, 1);
}

#[test]
fn marking_a_feed_unread_flags_only_its_newest_item() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    insert_item(&conn, "rss-acct", "feed-1", "item-2", 200);
    mark_thread_read(&conn, "rss-acct#rss#feed-1", true).unwrap();

    // "Mark unread" means "bring this feed back", not "I read none of these":
    // the card shows one unread item and opening it lands on that item.
    mark_thread_read(&conn, "rss-acct#rss#feed-1", false).unwrap();

    assert_eq!(seen_starred(&conn, "feed-1", "item-1").0, 1);
    assert_eq!(seen_starred(&conn, "feed-1", "item-2").0, 0);
}

#[test]
fn mark_account_read_clears_every_feed_without_touching_other_accounts() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    insert_item(&conn, "rss-acct", "feed-1", "item-2", 200);

    conn.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES('rss-other', 'rss', 'rss', 'Other', '{}')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, feed_title, etag, last_modified, enabled)
             VALUES('feed-other', 'rss-other', 'https://example.com/other', 'Other', 'Other', '', '', 1)",
        [],
    )
    .unwrap();
    insert_item(&conn, "rss-other", "feed-other", "item-other", 300);

    assert_eq!(mark_account_read(&conn, "rss-acct").unwrap(), 2);
    assert_eq!(unread_count(&conn, "rss-acct").unwrap(), 0);
    assert_eq!(unread_count(&conn, "rss-other").unwrap(), 1);
}

#[test]
fn mark_account_read_rejects_non_rss_account_ids() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);

    assert!(mark_account_read(&conn, "mail-acct").is_err());
    assert_eq!(unread_count(&conn, "rss-acct").unwrap(), 1);
}

#[test]
fn mark_items_then_thread_starred() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    insert_item(&conn, "rss-acct", "feed-1", "item-2", 200);

    mark_items_starred(&conn, "rss-acct#rss#feed-1", &["item-2".into()], true).unwrap();
    assert_eq!(seen_starred(&conn, "feed-1", "item-1").1, 0);
    assert_eq!(seen_starred(&conn, "feed-1", "item-2").1, 1);

    mark_thread_starred(&conn, "rss-acct#rss#feed-1", true).unwrap();
    assert_eq!(seen_starred(&conn, "feed-1", "item-1").1, 1);
    assert_eq!(seen_starred(&conn, "feed-1", "item-2").1, 1);
}

#[test]
fn mark_rejects_invalid_thread_id() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    assert!(mark_thread_read(&conn, "not-an-rss-id", true).is_err());
    assert!(mark_items_read(&conn, "bad", &["x".into()], true).is_err());
}

// ---- remove_feed --------------------------------------------------------

#[test]
fn remove_feed_deletes_subscription_and_items() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    insert_item(&conn, "rss-acct", "feed-1", "item-2", 200);

    remove_feed(&conn, "rss-acct#rss#feed-1").unwrap();

    let subs: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM subscriptions WHERE id = 'feed-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let msgs: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE folder = 'feed-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(subs, 0, "subscription row must be deleted");
    assert_eq!(msgs, 0, "the feed's cached items must be deleted");
}

#[test]
fn remove_feed_rejects_invalid_thread_id() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    assert!(remove_feed(&conn, "garbage").is_err());
    // A folder that is no feed's keeps its messages.
    insert_item(&conn, "mail", "INBOX", "kept", 100);
    remove_feed(&conn, "mail#rss#INBOX").unwrap();
    let kept: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE account = 'mail'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kept, 1);
}

// ---- OPML export round-trips with import --------------------------------

#[test]
fn export_opml_round_trips_through_import() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES('rss-src', 'rss', 'rss', 'My Feeds', '{}')",
        [],
    )
    .unwrap();
    // Two feeds with an XML-special character in a title to exercise escaping.
    conn.execute(
            "INSERT INTO subscriptions(id, account, url, title, feed_title, site_url, enabled, folder)
             VALUES('feed-1', 'rss-src', 'https://a.example/feed.xml', 'News & Co', 'News', 'https://a.example', 1, ''),
                   ('feed-2', 'rss-src', 'https://b.example/feed.xml', 'Tech', 'Tech', '', 1, 'Daily & Weekly'),
                   ('feed-3', 'rss-src', 'https://c.example/feed.xml', 'Blog', 'Blog', '', 1, 'Daily & Weekly')",
            [],
        )
        .unwrap();

    let opml = export_opml(&conn, "rss-src").unwrap();
    assert!(
        opml.contains("News &amp; Co"),
        "title must be XML-escaped: {opml}"
    );
    assert!(opml.contains("xmlUrl=\"https://a.example/feed.xml\""));

    // Import into a *separate* database — the `url` column is globally UNIQUE,
    // so re-importing the same feeds into the same DB is (correctly) a no-op.
    // The real round-trip is export-here, import-on-another-machine.
    let dst = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&dst).unwrap();
    dst.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES('rss-dst', 'rss', 'rss', 'Dest', '{}')",
        [],
    )
    .unwrap();
    let db = Mutex::new(dst);
    let imported = import_opml(&db, &opml, "rss-dst").unwrap();
    assert_eq!(
        imported, 3,
        "every feed must round-trip into the new account"
    );
    assert!(opml.contains("<title>My Feeds</title>"), "{opml}");

    // Folders come back as they were, and a feed in none stays in none.
    assert_eq!(
        feed_folders(&db.lock().unwrap(), "rss-dst"),
        [
            ("https://a.example/feed.xml".into(), "".into()),
            ("https://b.example/feed.xml".into(), "Daily & Weekly".into()),
            ("https://c.example/feed.xml".into(), "Daily & Weekly".into()),
        ]
    );
}

#[test]
fn import_opml_of_an_export_from_before_folders_files_nothing() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES('rss-acct', 'rss', 'rss', 'Elsewhere', '{}')",
        [],
    )
    .unwrap();
    let db = Mutex::new(conn);
    // One outline named after the exporting account held every feed.
    let legacy = r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
  <head>
    <title>Meron Feeds</title>
  </head>
  <body>
    <outline text="My Feeds" title="My Feeds">
      <outline type="rss" text="One" title="One" xmlUrl="https://one.example/feed.xml"/>
    </outline>
  </body>
</opml>"#;
    assert_eq!(import_opml(&db, legacy, "rss-acct").unwrap(), 1);
    // Feeds outside any outline, and in nested ones, which file under the
    // innermost.
    let other = r#"<opml version="2.0"><head><title>Meron Feeds</title></head><body>
    <outline type="rss" text="Two" xmlUrl="https://two.example/feed.xml"/>
    <outline text="Outer"><outline text="Inner">
      <outline type="rss" text="Three" xmlUrl="https://three.example/feed.xml"/>
    </outline></outline>
    <outline text=" inbox "><outline type="rss" text="Four" xmlUrl="https://four.example/feed.xml"/></outline>
    </body></opml>"#;
    assert_eq!(import_opml(&db, other, "rss-acct").unwrap(), 3);
    assert_eq!(
        feed_folders(&db.lock().unwrap(), "rss-acct"),
        [
            ("https://four.example/feed.xml".into(), "".into()),
            ("https://one.example/feed.xml".into(), "".into()),
            ("https://three.example/feed.xml".into(), "Inner".into()),
            ("https://two.example/feed.xml".into(), "".into()),
        ]
    );
}

#[test]
fn export_opml_rejects_unknown_account() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    assert!(export_opml(&conn, "nope").is_err());
}

// ---- small pure helpers -------------------------------------------------

#[test]
fn first_line_collapses_whitespace_and_truncates() {
    assert_eq!(first_line("  hello   world \n again "), "hello world again");
    let long = "x".repeat(300);
    let preview = first_line(&long);
    assert_eq!(preview.chars().count(), 223); // 220 chars + "..."
    assert!(preview.ends_with("..."));
}

#[test]
fn mime_guesses_from_extension() {
    assert_eq!(image_mime("https://x/a.PNG?v=2"), "image/png");
    assert_eq!(image_mime("https://x/a.webp"), "image/webp");
    assert_eq!(image_mime("https://x/a.bin"), "image/jpeg"); // default
    assert_eq!(video_mime("https://x/a.webm"), "video/webm");
    assert_eq!(video_mime("https://x/a"), "video/mp4"); // default
}

#[test]
fn feeds_left_longest_are_fetched_first() {
    let conn = rss_conn_with_feed("rss-a", "feed-1");
    for (id, title, tried_at) in [("feed-2", "Aardvark", 300), ("feed-3", "Zebra", 100)] {
        conn.execute(
            "INSERT INTO subscriptions(id, account, url, title, feed_title, enabled, last_sync_at)
                 VALUES(?1, 'rss-a', 'https://example.com/' || ?1, ?2, ?2, 1, ?3)",
            params![id, title, tried_at],
        )
        .unwrap();
    }
    conn.execute(
        "UPDATE subscriptions SET last_sync_at = 200 WHERE id = 'feed-1'",
        [],
    )
    .unwrap();
    let order: Vec<String> = load_subscriptions(&conn, "rss-a")
        .unwrap()
        .into_iter()
        .map(|sub| sub.id)
        .collect();
    assert_eq!(order, ["feed-3", "feed-1", "feed-2"]);
}

#[test]
fn accounts_are_due_by_their_interval() {
    let conn = rss_conn_with_feed("rss-a", "feed-1");
    let now = 1_000_000;
    // Never tried: at once.
    let due = accounts_due(&conn, now).unwrap();
    assert!(due.len() == 1 && due[0].1 <= now, "{due:?}");
    let tried = |at: i64| {
        conn.execute("UPDATE subscriptions SET last_sync_at = ?1", params![at])
            .unwrap();
    };
    tried(now - 100);
    // A new name isn't a try.
    conn.execute("UPDATE subscriptions SET updated_at = ?1", params![now])
        .unwrap();
    assert_eq!(
        accounts_due(&conn, now).unwrap(),
        [("rss-a".to_string(), now - 100 + 3600)]
    );
    store::set_account_pref_u64(&conn, "rss-a", "rss_sync_interval_minutes", 5).unwrap();
    assert_eq!(accounts_due(&conn, now).unwrap()[0].1, now - 100 + 300);
    // The clock was set back since.
    tried(now + 90_000);
    assert!(accounts_due(&conn, now).unwrap()[0].1 <= now);
    store::set_account_pref(&conn, "rss-a", "paused", true).unwrap();
    assert!(accounts_due(&conn, now).unwrap().is_empty());
}

#[test]
fn a_feed_that_fails_waits_for_its_interval() {
    let conn = rss_conn_with_feed("rss-a", "feed-1");
    // Nothing listens there.
    conn.execute("UPDATE subscriptions SET url = 'http://127.0.0.1:9/'", [])
        .unwrap();
    let db = Mutex::new(conn);
    let before = store::now_unix();
    sync_account(&db, "rss-a").unwrap();
    let due = accounts_due(&db.lock().unwrap(), store::now_unix()).unwrap();
    assert!(due[0].1 >= before + 3600, "{due:?}");
}

#[test]
fn only_feeds_due_are_fetched() {
    let conn = rss_conn_with_feed("rss-a", "feed-1");
    let url = serve_feed(
        r#"<?xml version="1.0"?><rss version="2.0"><channel><title>Tides</title>
<item><title>High water</title><guid>tide-1</guid></item></channel></rss>"#,
    );
    let now = store::now_unix();
    // The first long due, the second soon enough to come along, the third not.
    conn.execute(
        "UPDATE subscriptions SET url = ?1 || '?1', updated_at = ?2, last_sync_at = ?2",
        params![url, now - 4000],
    )
    .unwrap();
    for (id, tried) in [("feed-2", now - 3000), ("feed-3", now - 600)] {
        conn.execute(
            "INSERT INTO subscriptions(id, account, url, title, enabled, updated_at, last_sync_at)
                 VALUES(?1, 'rss-a', ?2 || '?' || ?1, ?1, 1, ?3, ?3)",
            params![id, url, tried],
        )
        .unwrap();
    }
    let db = Mutex::new(conn);
    let fetch = |until: Instant| {
        let mut fetched: Vec<String> = Vec::new();
        sync_due_feeds(&db, "rss-a", now, until, &mut |items| {
            fetched.extend(items.into_iter().map(|item| item.subscription_id));
        })
        .unwrap();
        fetched
    };
    // Out of time, all stay due.
    assert!(fetch(Instant::now()).is_empty());
    let mut fetched = fetch(Instant::now() + std::time::Duration::from_secs(60));
    fetched.sort();
    assert_eq!(fetched, ["feed-1", "feed-2"]);
    // Asked now, after the fetches: a clock that has ticked past `now` since
    // would make those look tried in the future, and so never.
    assert_eq!(
        accounts_due(&db.lock().unwrap(), store::now_unix()).unwrap()[0].1,
        now - 600 + 3600
    );
}

// ---- end-to-end feed fetch over a real HTTP server ----------------------

/// Spawn a throwaway HTTP/1.1 server that replies to every request with the
/// same body. Returns the feed URL. The thread is detached (dies with the
/// test process). Exercises the real `ureq` fetch path without any network.
fn serve_feed(body: &'static str) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf); // drain the request line/headers
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/rss+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    format!("http://{addr}/feed.xml")
}

const SAMPLE_RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>Sample Feed</title>
    <link>https://example.com</link>
    <item>
      <title>First post</title>
      <link>https://example.com/1</link>
      <guid>guid-1</guid>
      <description>Hello from the first post.</description>
    </item>
    <item>
      <title>Second post</title>
      <link>https://example.com/2</link>
      <guid>guid-2</guid>
      <description>And the second.</description>
    </item>
  </channel>
</rss>"#;

#[test]
fn add_fetches_parses_and_syncs_over_http() {
    // Keep prune_feed_media (called by sync_account) confined to a temp dir
    // instead of the real media cache.
    use_test_media_dir();

    let url = serve_feed(SAMPLE_RSS);
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);

    // add() fetches the feed, creates the account, and stores both items.
    let account = add(&db, &url, "Sample Feed", None).unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();
    assert!(account_id.starts_with("rss-"));

    let (subs, msgs): (i64, i64) = {
        let conn = db.lock().unwrap();
        let subs = conn
            .query_row(
                "SELECT COUNT(*) FROM subscriptions WHERE account = ?1",
                params![account_id],
                |r| r.get(0),
            )
            .unwrap();
        let msgs = conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE account = ?1",
                params![account_id],
                |r| r.get(0),
            )
            .unwrap();
        (subs, msgs)
    };
    assert_eq!(subs, 1, "one subscription created");
    assert_eq!(msgs, 2, "both feed items stored");

    // The parsed items surface as a thread with the feed's titles.
    let threads = {
        let conn = db.lock().unwrap();
        recent_json(&conn, &account_id, "", "", "", 10).unwrap()
    };
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0]["from_name"], "Sample Feed");

    // A re-sync of the unchanged feed finds no new items (guids dedupe).
    let new_items = sync_account(&db, &account_id).unwrap();
    assert!(
        new_items.is_empty(),
        "unchanged feed yields no new items on re-sync"
    );
}

#[test]
fn a_renamed_feed_keeps_its_name_through_sync_and_adding_it_again() {
    use_test_media_dir();

    let url = serve_feed(SAMPLE_RSS);
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);
    let account = add(&db, &url, "Sample Feed", None).unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();
    let thread_id = {
        let conn = db.lock().unwrap();
        recent_json(&conn, &account_id, "", "", "", 10).unwrap()[0]["thread_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let listed = |db: &Mutex<Connection>| {
        let conn = db.lock().unwrap();
        recent_json(&conn, &account_id, "", "", "", 10).unwrap()[0]["from_name"]
            .as_str()
            .unwrap()
            .to_string()
    };

    rename_feed(&db.lock().unwrap(), &thread_id, "Mine").unwrap();
    sync_account(&db, &account_id).unwrap();
    assert_eq!(listed(&db), "Mine");
    add_feed(&db, &account_id, &url, None, None).unwrap();
    assert_eq!(listed(&db), "Mine");

    rename_feed(&db.lock().unwrap(), &thread_id, "").unwrap();
    assert_eq!(listed(&db), "Sample Feed");

    // Added from a folder's column, it is filed there; added again without one,
    // it stays; added from the Inbox's, it leaves the folder.
    let filed = |db: &Mutex<Connection>| -> String {
        db.lock()
            .unwrap()
            .query_row("SELECT folder FROM subscriptions", [], |r| r.get(0))
            .unwrap()
    };
    add_feed(&db, &account_id, &url, Some("News"), None).unwrap();
    assert_eq!(filed(&db), "News");
    add_feed(&db, &account_id, &url, None, None).unwrap();
    assert_eq!(filed(&db), "News");
    add_feed(&db, &account_id, &url, Some("inbox"), None).unwrap();
    assert_eq!(filed(&db), "");
}

const UNTITLED_RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <link>https://example.com</link>
    <item>
      <title>A post</title>
      <link>https://example.com/1</link>
      <guid>untitled-1</guid>
    </item>
  </channel>
</rss>"#;

#[test]
fn restoring_an_untitled_feeds_name_falls_back_to_its_host() {
    use_test_media_dir();

    let url = serve_feed(UNTITLED_RSS);
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);
    let account = add(&db, &url, "", None).unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();
    sync_account(&db, &account_id).unwrap();
    let thread_id = {
        let conn = db.lock().unwrap();
        recent_json(&conn, &account_id, "", "", "", 10).unwrap()[0]["thread_id"]
            .as_str()
            .unwrap()
            .to_string()
    };

    rename_feed(&db.lock().unwrap(), &thread_id, "Mine").unwrap();
    let res = rename_feed(&db.lock().unwrap(), &thread_id, "").unwrap();
    assert_eq!(res["title"], "127.0.0.1");
}

#[test]
fn restoring_a_feed_that_never_synced_falls_back_to_its_host() {
    let conn = Connection::open_in_memory().unwrap();
    feed_named(&conn, "Mine", "");
    let res = rename_feed(&conn, "rss-one#rss#feed-1", "").unwrap();
    assert_eq!(res["title"], "example.com");
}

/// Spawn a throwaway HTTP/1.1 server that serves `bodies` in order, one per
/// request, repeating the last body once the list runs out. Lets a test fetch a
/// feed, then re-fetch it after a new entry appeared.
fn serve_feed_sequence(bodies: Vec<&'static str>) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut served = 0usize;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf); // drain the request line/headers
            let body = bodies[served.min(bodies.len() - 1)];
            served += 1;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/rss+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    format!("http://{addr}/feed.xml")
}

/// A feed whose only entry is dated *later* than the arrival the other feed
/// publishes below, so it wins any "newest stored item" ordering.
const LATE_DATED_RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>Late Dated Feed</title>
    <link>https://late.example.com</link>
    <item>
      <title>Published yesterday</title>
      <link>https://late.example.com/1</link>
      <guid>late-1</guid>
      <pubDate>Tue, 25 Aug 2026 12:00:00 GMT</pubDate>
      <description>Already seen, already read.</description>
    </item>
  </channel>
</rss>"#;

const SLOW_FEED_BEFORE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>Slow Feed</title>
    <link>https://slow.example.com</link>
    <item>
      <title>An older post</title>
      <link>https://slow.example.com/1</link>
      <guid>slow-1</guid>
      <pubDate>Thu, 20 Aug 2026 12:00:00 GMT</pubDate>
      <description>Nothing new here.</description>
    </item>
  </channel>
</rss>"#;

/// The same feed after publishing an entry dated *before* the other feed's
/// entry — the arrival a notification must name.
const SLOW_FEED_AFTER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>Slow Feed</title>
    <link>https://slow.example.com</link>
    <item>
      <title>The actual arrival</title>
      <link>https://slow.example.com/2</link>
      <guid>slow-2</guid>
      <pubDate>Mon, 24 Aug 2026 12:00:00 GMT</pubDate>
      <description>This is what just landed.</description>
    </item>
    <item>
      <title>An older post</title>
      <link>https://slow.example.com/1</link>
      <guid>slow-1</guid>
      <pubDate>Thu, 20 Aug 2026 12:00:00 GMT</pubDate>
      <description>Nothing new here.</description>
    </item>
  </channel>
</rss>"#;

/// A sync reports the entries that actually arrived, not the account's
/// newest-dated stored row. The two differ whenever a feed publishes with a
/// timestamp older than something another feed already stored, which used to
/// make the notification name the wrong feed and open the wrong thread.
#[test]
fn sync_reports_arrivals_not_the_newest_stored_item() {
    use_test_media_dir();

    let late_url = serve_feed(LATE_DATED_RSS);
    let slow_url = serve_feed_sequence(vec![SLOW_FEED_BEFORE, SLOW_FEED_AFTER]);
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);

    let account = add(&db, &late_url, "Feeds", None).unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();
    add_feed(&db, &account_id, &slow_url, None, None).unwrap();

    // Both feeds are re-fetched; only the slow feed gained an entry, and its
    // date sorts below the late feed's already-stored (and read) entry.
    let new_items = sync_account(&db, &account_id).unwrap();
    assert_eq!(new_items.len(), 1, "one genuine arrival");
    assert_eq!(new_items[0].title, "The actual arrival");
    assert_eq!(new_items[0].feed_title, "Slow Feed");
    assert_eq!(new_items[0].preview, "This is what just landed.");
    assert_eq!(
        new_items[0].subscription_id,
        rss_subscription_id(&normalize_feed_url(&slow_url).unwrap()),
        "tapping the notification opens the feed the entry landed in"
    );

    // The trap: the account's newest-dated row belongs to the *other* feed, so
    // anything that picks the notification's subject by date lands on it.
    let newest_stored: String = {
        let conn = db.lock().unwrap();
        conn.query_row(
            "SELECT subject FROM messages WHERE account = ?1 ORDER BY date DESC, id DESC LIMIT 1",
            params![account_id],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(newest_stored, "Published yesterday");

    let stored_key: String = {
        let conn = db.lock().unwrap();
        conn.query_row(
            "SELECT msg_id FROM messages WHERE account = ?1 AND subject = ?2",
            params![account_id, "The actual arrival"],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(
        new_items[0].item_key, stored_key,
        "the arrival carries the key its stored row is identified by"
    );

    let detail = new_items_detail(&account_id, "Feeds", false, false, &new_items).unwrap();
    assert_eq!(detail["from"], "Slow Feed");
    assert_eq!(detail["subject"], "The actual arrival");
    assert_eq!(detail["count"], 1);
    assert_eq!(detail["threadKey"], new_items[0].subscription_id);
}

fn new_item(feed: &str, title: &str, date: i64) -> NewItem {
    NewItem {
        subscription_id: format!("sub-{feed}"),
        item_key: format!("key-{feed}-{title}"),
        feed_title: feed.to_string(),
        title: title.to_string(),
        preview: format!("{title} preview"),
        date,
    }
}

/// The detail describes the newest arrival at the top level (what the desktop
/// bridge reads) and every arrival in `messages` (what per-message clients read).
#[test]
fn new_items_detail_describes_every_arrival() {
    let items = vec![
        new_item("Feed A", "Newest", 300),
        new_item("Feed B", "Middle", 200),
        new_item("Feed A", "Oldest", 100),
    ];
    let detail = new_items_detail("rss-1", "My Feeds", false, false, &items).unwrap();

    assert_eq!(detail["account"], "rss-1");
    assert_eq!(detail["accountName"], "My Feeds");
    assert_eq!(detail["folder"], "inbox");
    assert_eq!(detail["count"], 3);
    assert_eq!(detail["muted"], false);
    assert_eq!(detail["from"], "Feed A");
    assert_eq!(detail["subject"], "Newest");
    assert_eq!(detail["preview"], "Newest preview");
    assert_eq!(detail["threadKey"], "sub-Feed A");

    let messages = detail["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[1]["from"], "Feed B");
    assert_eq!(messages[1]["subject"], "Middle");
    assert_eq!(messages[1]["preview"], "Middle preview");
    assert_eq!(messages[1]["threadKey"], "sub-Feed B");
    assert_eq!(messages[1]["date"], 200);
    assert_eq!(messages[1]["itemKey"], "key-Feed B-Middle");
}

/// Two entries of one feed that happen to share a title are still told apart.
/// A feed is a single thread, so the thread key cannot separate them, and a
/// client keying a notification on thread + subject would have the second
/// arrival silently replace the first.
#[test]
fn new_items_detail_identifies_same_titled_arrivals_separately() {
    let mut first = new_item("Feed A", "Daily digest", 200);
    first.item_key = "key-monday".to_string();
    let mut second = new_item("Feed A", "Daily digest", 100);
    second.item_key = "key-tuesday".to_string();
    let detail = new_items_detail("rss-1", "My Feeds", false, false, &[first, second]).unwrap();

    let messages = detail["messages"].as_array().unwrap();
    assert_eq!(messages[0]["subject"], messages[1]["subject"]);
    assert_eq!(messages[0]["threadKey"], messages[1]["threadKey"]);
    assert_eq!(messages[0]["itemKey"], "key-monday");
    assert_eq!(messages[1]["itemKey"], "key-tuesday");
}

/// A batch bigger than the per-message cap still reports its true size, and the
/// muted flag rides along so the bridge can suppress the OS notification.
#[test]
fn new_items_detail_caps_listed_messages_and_carries_muted_and_quiet() {
    let items: Vec<NewItem> = (0..crate::mail_model::NEW_MESSAGES_DETAIL_MAX + 3)
        .map(|i| new_item("Feed", &format!("Item {i}"), 1000 - i as i64))
        .collect();
    let detail = new_items_detail("rss-1", "My Feeds", true, true, &items).unwrap();

    assert_eq!(detail["count"], items.len());
    assert_eq!(
        detail["messages"].as_array().unwrap().len(),
        crate::mail_model::NEW_MESSAGES_DETAIL_MAX
    );
    assert_eq!(detail["muted"], true);
    assert_eq!(detail["quiet"], true);
}

/// No arrivals means no notification at all — the caller falls back to a silent
/// `mail.synced` refresh.
#[test]
fn new_items_detail_is_none_without_arrivals() {
    assert!(new_items_detail("rss-1", "My Feeds", false, false, &[]).is_none());
}

/// The mobile `rss.sync` response carries the same `new_messages` detail
/// `mail.sync` does. Android's periodic worker notifies from the response alone
/// — it has no live event listener, and periodic refresh is the only thing that
/// syncs feeds in the background (an RSS account has nothing to IDLE on), so
/// without this feeds refreshed silently and never raised a notification.
#[test]
fn mobile_rss_sync_response_carries_new_arrivals() {
    use_test_media_dir();

    let url = serve_feed_sequence(vec![SLOW_FEED_BEFORE, SLOW_FEED_AFTER]);
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);
    let account = add(&db, &url, "My Feeds", None).unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();

    let conn = db.into_inner().unwrap();
    let response = crate::protocol::sync_mobile_rss_with_conn(conn, account_id.clone()).unwrap();

    assert_eq!(response["synced"], 1);
    let detail = &response["new_messages"];
    assert_eq!(detail["account"], account_id.as_str());
    // An RSS account has no email address, so the label is its display name.
    assert_eq!(detail["accountName"], "My Feeds");
    assert_eq!(detail["from"], "Slow Feed");
    assert_eq!(detail["subject"], "The actual arrival");
    assert_eq!(detail["count"], 1);
    assert_eq!(detail["muted"], false);
    assert_eq!(detail["messages"].as_array().unwrap().len(), 1);
}

/// A muted RSS account still syncs — the feed list refreshes — it just carries
/// the flag the clients read to skip the OS notification.
#[test]
fn mobile_rss_sync_marks_a_muted_account() {
    use_test_media_dir();

    let url = serve_feed_sequence(vec![SLOW_FEED_BEFORE, SLOW_FEED_AFTER]);
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);
    let account = add(&db, &url, "My Feeds", None).unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();

    let conn = db.into_inner().unwrap();
    crate::store::set_account_pref(&conn, &account_id, "muted", true).unwrap();
    let response = crate::protocol::sync_mobile_rss_with_conn(conn, account_id).unwrap();

    assert_eq!(response["synced"], 1);
    assert_eq!(response["new_messages"]["muted"], true);
}

/// Nothing new means no `new_messages` at all, so a background refresh over
/// unchanged feeds stays silent.
#[test]
fn mobile_rss_sync_omits_new_messages_without_arrivals() {
    use_test_media_dir();

    let url = serve_feed(SLOW_FEED_BEFORE);
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);
    let account = add(&db, &url, "My Feeds", None).unwrap();
    let account_id = account["id"].as_str().unwrap().to_string();

    let conn = db.into_inner().unwrap();
    let response = crate::protocol::sync_mobile_rss_with_conn(conn, account_id).unwrap();

    assert_eq!(response["synced"], 0);
    assert!(
        response.get("new_messages").is_none(),
        "an unchanged feed raises no notification"
    );
}

#[test]
fn item_message_carries_the_plain_body_links() {
    let message = item_json(
        "acct",
        "sub",
        "sub",
        "Feed",
        "item",
        "Title",
        false,
        false,
        r#"{"summary":"see https://x.example/a."}"#,
        None,
        false,
    );
    assert_eq!(message["body"], "see https://x.example/a.");
    assert_eq!(message["body_links"], json!([{ "start": 4, "end": 23 }]));
}

// ---- the "All" thread ----------------------------------------------------

fn add_feed_row(conn: &Connection, account: &str, sub: &str, title: &str) {
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, feed_title, enabled)
             VALUES(?1, ?2, ?3, ?4, ?4, 1)",
        params![sub, account, format!("https://example.com/{sub}"), title],
    )
    .unwrap();
}

#[test]
fn a_feed_list_page_lists_every_feed_whatever_its_limit() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    add_feed_row(&conn, "rss-acct", "feed-2", "Second Feed");
    add_feed_row(&conn, "rss-acct", "feed-3", "Third Feed");
    insert_item(&conn, "rss-acct", "feed-1", "a", 100);
    insert_item(&conn, "rss-acct", "feed-2", "b", 200);
    insert_item(&conn, "rss-acct", "feed-3", "c", 300);
    set_folder(&conn, "rss-acct", "feed-2", "News");
    set_folder(&conn, "rss-acct", "feed-3", "News");

    // The oldest feed, in no folder, has no list but All feeds: no page may
    // leave it out, as none can be read after it.
    let query = crate::thread_list::ThreadListQuery {
        folder: "inbox".into(),
        query: String::new(),
        scope: Default::default(),
        filter: String::new(),
        attachments: false,
        before_cursor: None,
        at_stored_end: false,
        above_shown: 0,
        search_before_cursor: None,
        limit: 2,
    };
    let page = crate::thread_list::rss_page(&conn, "rss-acct", &query).unwrap();
    assert_eq!(
        thread_ids(page["threads"].as_array().unwrap()),
        [
            "rss-acct#rss#all",
            "rss-acct#rss#feed-3",
            "rss-acct#rss#feed-2",
            "rss-acct#rss#feed-1"
        ]
    );
    assert!(page.get("next_cursor").is_none());
}

#[test]
fn all_feeds_card_needs_two_feeds_and_stays_out_of_search() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    let threads = recent_json(&conn, "rss-acct", "", "", "", 10).unwrap();
    assert_eq!(threads.len(), 1, "one feed lists no All card");

    add_feed_row(&conn, "rss-acct", "feed-2", "Second Feed");
    insert_item(&conn, "rss-acct", "feed-2", "item-2", 200);
    store::update_rss_item_starred(&conn, "rss-acct", "feed-1", "item-1", true).unwrap();
    let threads = recent_json(&conn, "rss-acct", "", "", "", 10).unwrap();
    assert_eq!(threads.len(), 3);
    let all = &threads[0];
    assert_eq!(all["thread_id"], "rss-acct#rss#all");
    assert_eq!(all["all_feeds"], true);
    assert_eq!(all["unread_count"], 2);
    assert_eq!(all["has_starred_items"], true);
    assert_eq!(all["date"], 200);
    assert_eq!(all["preview"], "item-2 - Caption");
    assert_eq!(threads[1]["all_feeds"], Value::Null);

    // It is one of the rows the limit allows.
    let limited = recent_json(&conn, "rss-acct", "", "", "", 2).unwrap();
    assert_eq!(limited.len(), 2);
    assert_eq!(limited[0]["all_feeds"], true);

    let searched = recent_json(&conn, "rss-acct", "", "item", "", 10).unwrap();
    assert!(searched.iter().all(|thread| thread["all_feeds"].is_null()));
}

#[test]
fn all_feeds_thread_pages_through_every_feed() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    add_feed_row(&conn, "rss-acct", "feed-2", "Second Feed");
    insert_item(&conn, "rss-acct", "feed-1", "a", 100);
    insert_item(&conn, "rss-acct", "feed-2", "b", 300);
    // Same date and the same item key in both feeds: the cursor still tells
    // them apart.
    insert_item(&conn, "rss-acct", "feed-1", "same", 200);
    insert_item(&conn, "rss-acct", "feed-2", "same", 200);
    // Another account's items stay out.
    add_feed_row(&conn, "rss-other", "feed-3", "Other");
    insert_item(&conn, "rss-other", "feed-3", "c", 250);

    let ids = |items: &[Value]| {
        items
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let (page1, cursor1) = read_page_json(&conn, "rss-acct#rss#all", None, Some(2)).unwrap();
    assert_eq!(
        ids(&page1),
        ["rss-acct#rss#all#feed-2#same", "rss-acct#rss#all#feed-2#b"]
    );
    // Items belong to the "All" thread, and name the feed whose card counts
    // them too.
    assert_eq!(page1[1]["thread_id"], "rss-acct#rss#all");
    assert_eq!(page1[1]["feed_thread_id"], "rss-acct#rss#feed-2");
    assert_eq!(page1[1]["from_name"], "Second Feed");
    let cursor1 = cursor1.unwrap();
    assert_eq!(cursor1, "ts:200:feed-2#same");

    let cursor = Some((200, "feed-2#same".to_string()));
    let (page2, cursor2) = read_page_json(&conn, "rss-acct#rss#all", cursor, Some(2)).unwrap();
    assert_eq!(
        ids(&page2),
        ["rss-acct#rss#all#feed-1#a", "rss-acct#rss#all#feed-1#same"]
    );
    assert_eq!(page2[1]["from_name"], "Example Feed");
    assert!(cursor2.is_none());

    let all = read_thread(&conn, "rss-acct#rss#all").unwrap();
    assert_eq!(all.len(), 4);
}

#[test]
fn all_feeds_thread_marks_items_by_feed_and_key() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    add_feed_row(&conn, "rss-acct", "feed-2", "Second Feed");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    insert_item(&conn, "rss-acct", "feed-2", "item-2", 200);
    insert_item(&conn, "rss-acct", "feed-2", "item-1", 300);

    mark_items_read(
        &conn,
        "rss-acct#rss#all",
        &[
            "feed-2#item-2".into(),
            // A bare key names no feed of the "All" thread: skipped.
            "item-1".into(),
        ],
        true,
    )
    .unwrap();
    assert_eq!(seen_starred(&conn, "feed-2", "item-2").0, 1);
    assert_eq!(seen_starred(&conn, "feed-1", "item-1").0, 0);
    assert_eq!(seen_starred(&conn, "feed-2", "item-1").0, 0);

    // A feed of another account, or no feed at all, is not in the timeline.
    conn.execute(
        "INSERT INTO messages(account, folder, msg_id, uid, subject, seen, json)
             VALUES('rss-acct', 'INBOX', 'mail', 1, 'Hi', 0, '{}')",
        [],
    )
    .unwrap();
    mark_items_read(&conn, "rss-acct#rss#all", &["INBOX#mail".into()], true).unwrap();
    assert_eq!(seen_starred(&conn, "INBOX", "mail").0, 0);
    conn.execute("DELETE FROM messages WHERE folder = 'INBOX'", [])
        .unwrap();

    mark_items_starred(&conn, "rss-acct#rss#all", &["feed-1#item-1".into()], true).unwrap();
    assert_eq!(seen_starred(&conn, "feed-1", "item-1").1, 1);
    assert_eq!(seen_starred(&conn, "feed-2", "item-1").1, 0);

    // The keys the bridges hand over: the item ids with the thread id cut off.
    let (items, _) = read_page_json(&conn, "rss-acct#rss#all", None, None).unwrap();
    let keys = items
        .iter()
        .map(|m| {
            m["id"]
                .as_str()
                .unwrap()
                .strip_prefix("rss-acct#rss#all#")
                .unwrap()
                .to_string()
        })
        .collect::<Vec<_>>();
    mark_items_read(&conn, "rss-acct#rss#all", &keys, true).unwrap();
    assert_eq!(unread_count(&conn, "rss-acct").unwrap(), 0);
}

#[test]
fn all_feeds_thread_marks_the_whole_account() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    add_feed_row(&conn, "rss-acct", "feed-2", "Second Feed");
    insert_item(&conn, "rss-acct", "feed-1", "item-1", 100);
    insert_item(&conn, "rss-acct", "feed-2", "item-2", 200);
    add_feed_row(&conn, "rss-other", "feed-3", "Other");
    insert_item(&conn, "rss-other", "feed-3", "item-3", 300);

    mark_thread_read(&conn, "rss-acct#rss#all", true).unwrap();
    assert_eq!(unread_count(&conn, "rss-acct").unwrap(), 0);
    assert_eq!(unread_count(&conn, "rss-other").unwrap(), 1);

    // Unread brings back the newest item of any feed.
    mark_thread_read(&conn, "rss-acct#rss#all", false).unwrap();
    assert_eq!(seen_starred(&conn, "feed-1", "item-1").0, 1);
    assert_eq!(seen_starred(&conn, "feed-2", "item-2").0, 0);

    // Of two items as new as each other, the one the timeline shows last.
    mark_thread_read(&conn, "rss-acct#rss#all", true).unwrap();
    insert_item(&conn, "rss-acct", "feed-1", "tie-z", 400);
    insert_item(&conn, "rss-acct", "feed-2", "tie-a", 400);
    mark_thread_read(&conn, "rss-acct#rss#all", true).unwrap();
    mark_thread_read(&conn, "rss-acct#rss#all", false).unwrap();
    let (items, _) = read_page_json(&conn, "rss-acct#rss#all", None, None).unwrap();
    let last = items.last().unwrap();
    assert_eq!(last["id"], "rss-acct#rss#all#feed-2#tie-a");
    assert_eq!(last["unread"], true);
    assert_eq!(unread_count(&conn, "rss-acct").unwrap(), 1);

    // A disabled feed is not in the timeline, so marking it leaves its items be.
    conn.execute(
        "UPDATE subscriptions SET enabled = 0 WHERE id = 'feed-1'",
        [],
    )
    .unwrap();
    store::update_rss_item_seen(&conn, "rss-acct", "feed-1", "item-1", false).unwrap();
    mark_thread_read(&conn, "rss-acct#rss#all", true).unwrap();
    assert_eq!(seen_starred(&conn, "feed-1", "item-1").0, 0);
    assert_eq!(seen_starred(&conn, "feed-2", "tie-a").0, 1);

    // Starring every item at once is refused.
    assert!(mark_thread_starred(&conn, "rss-acct#rss#all", true).is_err());
    assert_eq!(seen_starred(&conn, "feed-2", "item-2").1, 0);
    assert_eq!(seen_starred(&conn, "feed-3", "item-3").1, 0);
}

#[test]
fn all_feeds_thread_of_a_mail_account_changes_nothing() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    conn.execute(
        "INSERT INTO messages(account, folder, msg_id, uid, subject, seen, json)
             VALUES('mail-acct', 'INBOX', '<a@x>', 1, 'Hi', 0, '{}')",
        [],
    )
    .unwrap();
    mark_thread_read(&conn, "mail-acct#rss#all", true).unwrap();
    let seen: i64 = conn
        .query_row(
            "SELECT seen FROM messages WHERE account = 'mail-acct'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(seen, 0);
}

#[test]
fn feed_actions_reject_the_all_feeds_thread() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    add_feed_row(&conn, "rss-acct", "feed-2", "Second Feed");
    assert!(remove_feed(&conn, "rss-acct#rss#all").is_err());
    assert!(rename_feed(&conn, "rss-acct#rss#all", "Renamed").is_err());
    assert!(move_feed(&conn, "rss-acct#rss#all", "rss-acct", None).is_err());
}

fn set_folder(conn: &Connection, account: &str, sub: &str, folder: &str) {
    set_feed_folder(conn, &format!("{account}#rss#{sub}"), folder).unwrap();
}

fn thread_ids(threads: &[Value]) -> Vec<String> {
    threads
        .iter()
        .map(|t| t["thread_id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn folders_list_the_inbox_then_each_folder_with_its_unread() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    add_feed_row(&conn, "rss-acct", "feed-2", "Second Feed");
    add_feed_row(&conn, "rss-acct", "feed-3", "Third Feed");
    insert_item(&conn, "rss-acct", "feed-1", "a", 100);
    insert_item(&conn, "rss-acct", "feed-2", "b", 200);
    insert_item(&conn, "rss-acct", "feed-3", "c", 300);
    set_folder(&conn, "rss-acct", "feed-2", "  Tech   News ");
    set_folder(&conn, "rss-acct", "feed-3", "art");

    let listed = folders(&conn, "rss-acct").unwrap();
    let summary: Vec<(String, String, i64)> = listed
        .iter()
        .map(|f| {
            (
                f["id"].as_str().unwrap().into(),
                f["role"].as_str().unwrap().into(),
                f["unread"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("inbox".into(), "inbox".into(), 3),
            ("art".into(), "folder".into(), 1),
            ("Tech News".into(), "folder".into(), 1),
        ]
    );
    assert_eq!(
        list_unread_count(&conn, "rss-acct", "Tech News").unwrap(),
        1
    );
    // The Inbox ("All feeds") counts every feed, filed or not.
    assert_eq!(list_unread_count(&conn, "rss-acct", "inbox").unwrap(), 3);

    // A name in another case files it in the folder already there.
    set_folder(&conn, "rss-acct", "feed-1", "tech news");
    assert_eq!(folders(&conn, "rss-acct").unwrap().len(), 3);
    assert_eq!(
        list_unread_count(&conn, "rss-acct", "Tech News").unwrap(),
        2
    );
    set_folder(&conn, "rss-acct", "feed-1", "");

    // "Inbox" (any case) and a blank name file a feed in no folder. The
    // folders it leaves stay until they are deleted.
    set_folder(&conn, "rss-acct", "feed-3", "INBOX");
    set_folder(&conn, "rss-acct", "feed-2", "  ");
    assert_eq!(list_unread_count(&conn, "rss-acct", "art").unwrap(), 0);
    assert_eq!(
        list_unread_count(&conn, "rss-acct", "Tech News").unwrap(),
        0
    );
    assert_eq!(folders(&conn, "rss-acct").unwrap().len(), 3);
    assert!(set_feed_folder(&conn, "rss-acct#rss#nope", "x").is_err());
    assert!(set_feed_folder(&conn, "rss-acct#rss#all", "x").is_err());
}

#[test]
fn the_inbox_lists_every_feed_of_every_folder() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    add_feed_row(&conn, "rss-acct", "feed-2", "Second Feed");
    add_feed_row(&conn, "rss-acct", "feed-3", "Third Feed");
    insert_item(&conn, "rss-acct", "feed-1", "a", 100);
    insert_item(&conn, "rss-acct", "feed-2", "b", 200);
    insert_item(&conn, "rss-acct", "feed-3", "c", 300);
    set_folder(&conn, "rss-acct", "feed-3", "Art");

    let inbox = recent_json(&conn, "rss-acct", "inbox", "", "", 10).unwrap();
    assert_eq!(
        thread_ids(&inbox),
        [
            "rss-acct#rss#all",
            "rss-acct#rss#feed-3",
            "rss-acct#rss#feed-2",
            "rss-acct#rss#feed-1"
        ]
    );
    assert_eq!(inbox[0]["unread_count"], 3);
    assert_eq!(inbox[0]["folder_id"], "inbox");
    // A filed feed's card still says where it is filed.
    assert_eq!(inbox[1]["folder_id"], "Art");

    // Its All thread holds every feed's items, newest first.
    let items = read_thread(&conn, "rss-acct#rss#all").unwrap();
    assert_eq!(items.len(), 3);
    mark_thread_read(&conn, "rss-acct#rss#all", true).unwrap();
    assert_eq!(seen_starred(&conn, "feed-3", "c").0, 1);
    assert_eq!(list_unread_count(&conn, "rss-acct", "inbox").unwrap(), 0);
}

#[test]
fn a_folder_lists_its_feeds_under_its_own_all_card() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    add_feed_row(&conn, "rss-acct", "feed-2", "Second Feed");
    add_feed_row(&conn, "rss-acct", "feed-3", "Third Feed");
    insert_item(&conn, "rss-acct", "feed-1", "a", 100);
    insert_item(&conn, "rss-acct", "feed-2", "b", 200);
    insert_item(&conn, "rss-acct", "feed-3", "c", 300);
    set_folder(&conn, "rss-acct", "feed-1", "News");
    set_folder(&conn, "rss-acct", "feed-2", "News");
    set_folder(&conn, "rss-acct", "feed-3", "Art");

    // With every feed filed, the Inbox still lists them all, under an All
    // card of its own.
    for list in ["inbox", ""] {
        let inbox = recent_json(&conn, "rss-acct", list, "", "", 10).unwrap();
        assert_eq!(inbox.len(), 4, "{list}");
        assert_eq!(inbox[0]["thread_id"], "rss-acct#rss#all");
    }

    let news = recent_json(&conn, "rss-acct", "News", "", "", 10).unwrap();
    let all_id = "rss-acct#rss#all.TmV3cw";
    assert_eq!(
        thread_ids(&news),
        [all_id, "rss-acct#rss#feed-2", "rss-acct#rss#feed-1"]
    );
    assert_eq!(news[0]["all_feeds"], true);
    assert_eq!(news[0]["unread_count"], 2);
    assert_eq!(news[0]["folder_id"], "News");
    // Each card says where its feed is filed.
    assert_eq!(news[1]["folder_id"], "News");

    // One feed in a folder lists no All card.
    let art = recent_json(&conn, "rss-acct", "Art", "", "", 10).unwrap();
    assert_eq!(thread_ids(&art), ["rss-acct#rss#feed-3"]);

    // The folder's All thread holds its feeds' items only.
    let items = read_thread(&conn, all_id).unwrap();
    let ids: Vec<&str> = items.iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [format!("{all_id}#feed-1#a"), format!("{all_id}#feed-2#b")]
    );
    let (page, cursor) = read_page_json(&conn, all_id, None, Some(1)).unwrap();
    assert_eq!(page[0]["id"], format!("{all_id}#feed-2#b"));
    let cursor = cursor.unwrap();
    let (ts, key) = cursor.strip_prefix("ts:").unwrap().split_once(':').unwrap();
    let (page, cursor) = read_page_json(
        &conn,
        all_id,
        Some((ts.parse().unwrap(), key.into())),
        Some(1),
    )
    .unwrap();
    assert_eq!(page[0]["id"], format!("{all_id}#feed-1#a"));
    assert!(cursor.is_none());

    // Marking it read leaves the other folder's feeds alone.
    mark_thread_read(&conn, all_id, true).unwrap();
    assert_eq!(seen_starred(&conn, "feed-1", "a").0, 1);
    assert_eq!(seen_starred(&conn, "feed-2", "b").0, 1);
    assert_eq!(seen_starred(&conn, "feed-3", "c").0, 0);
    mark_thread_read(&conn, all_id, false).unwrap();
    assert_eq!(seen_starred(&conn, "feed-2", "b").0, 0);
    assert_eq!(seen_starred(&conn, "feed-1", "a").0, 1);
    assert!(mark_thread_starred(&conn, all_id, true).is_err());

    // Items are addressed by feed and key, as in the account's All thread.
    mark_items_starred(&conn, all_id, &["feed-1#a".into()], true).unwrap();
    assert_eq!(seen_starred(&conn, "feed-1", "a").1, 1);
}

#[test]
fn an_all_thread_id_that_names_no_folder_is_no_thread() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    insert_item(&conn, "rss-acct", "feed-1", "a", 100);
    // Not base64url, and an empty folder: neither is an All thread, so they
    // are read as feeds, which do not exist.
    for id in ["rss-acct#rss#all.%%", "rss-acct#rss#all."] {
        assert!(read_thread(&conn, id).unwrap().is_empty(), "{id}");
    }
    assert_eq!(
        all_feeds_scope(&all_feeds_sub_id(Some("a#b/c"))),
        Some(Some("a#b/c".into()))
    );
    assert_eq!(all_feeds_scope("all"), Some(None));
    assert_eq!(all_feeds_scope("allx"), None);
}

#[test]
fn renaming_and_deleting_a_folder_moves_its_feeds() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    add_feed_row(&conn, "rss-acct", "feed-2", "Second Feed");
    add_feed_row(&conn, "rss-acct", "feed-3", "Third Feed");
    add_feed_row(&conn, "rss-other", "feed-4", "Other Feed");
    set_folder(&conn, "rss-acct", "feed-1", "News");
    set_folder(&conn, "rss-acct", "feed-2", "News");
    set_folder(&conn, "rss-acct", "feed-3", "Art");
    set_folder(&conn, "rss-other", "feed-4", "News");

    let res = rename_feed_folder(&conn, "rss-acct", "News", " Daily ").unwrap();
    assert_eq!(res["folder"], "Daily");
    assert_eq!(res["renamed"], json!([["News", "Daily"]]));
    let folder_of = |sub: &str| -> String {
        conn.query_row(
            "SELECT folder FROM subscriptions WHERE id = ?1",
            [sub],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(folder_of("feed-1"), "Daily");
    assert_eq!(folder_of("feed-2"), "Daily");
    assert_eq!(
        folder_of("feed-4"),
        "News",
        "another account's folder stays"
    );

    // No merging into another folder (in any case), no blank name, no folder
    // that isn't; but a folder may change its own case.
    assert!(rename_feed_folder(&conn, "rss-acct", "Daily", "Art").is_err());
    assert!(rename_feed_folder(&conn, "rss-acct", "Daily", "ART").is_err());
    rename_feed_folder(&conn, "rss-acct", "Daily", "DAILY").unwrap();
    rename_feed_folder(&conn, "rss-acct", "DAILY", "Daily").unwrap();
    assert!(rename_feed_folder(&conn, "rss-acct", "Daily", " ").is_err());
    assert!(rename_feed_folder(&conn, "rss-acct", "Nope", "New").is_err());
    assert_eq!(
        rename_feed_folder(&conn, "rss-acct", "Daily", "Daily").unwrap()["renamed"],
        json!([])
    );

    assert_eq!(
        delete_feed_folder(&conn, "rss-acct", "Daily").unwrap()["feeds"],
        2
    );
    assert_eq!(folder_of("feed-1"), "");
    assert_eq!(folder_of("feed-3"), "Art");
    assert!(delete_feed_folder(&conn, "rss-acct", "inbox").is_err());
}

#[test]
fn a_folder_made_empty_lasts_until_deleted_and_the_inbox_keeps_its_name() {
    let conn = rss_conn_with_feed("rss-acct", "feed-1");
    let names = |conn: &Connection| -> Vec<String> {
        folders(conn, "rss-acct")
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(names(&conn), ["All feeds"]);

    let made = create_feed_folder(&conn, "rss-acct", "  Later  Reading ").unwrap();
    assert_eq!(made["id"], "Later Reading");
    assert_eq!(names(&conn), ["All feeds", "Later Reading"]);
    assert!(create_feed_folder(&conn, "rss-acct", "later reading").is_err());
    assert!(create_feed_folder(&conn, "rss-acct", "Inbox").is_err());
    assert!(create_feed_folder(&conn, "rss-acct", " ").is_err());

    // Filing a feed in it in another case joins it; the empty one renames.
    set_folder(&conn, "rss-acct", "feed-1", "LATER READING");
    assert_eq!(names(&conn), ["All feeds", "Later Reading"]);
    set_folder(&conn, "rss-acct", "feed-1", "");
    rename_feed_folder(&conn, "rss-acct", "Later Reading", "Queue").unwrap();
    assert_eq!(names(&conn), ["All feeds", "Queue"]);
    delete_feed_folder(&conn, "rss-acct", "Queue").unwrap();
    assert_eq!(names(&conn), ["All feeds"]);

    // The Inbox lists every feed, so it keeps its name, even one given it
    // before it did.
    assert!(rename_feed_folder(&conn, "rss-acct", "inbox", "Reading List").is_err());
    crate::store::set_account_pref_json(&conn, "rss-acct", "feed_inbox_name", Some(json!("Feed")))
        .unwrap();
    assert_eq!(names(&conn), ["All feeds"]);
    assert_eq!(folders(&conn, "rss-acct").unwrap()[0]["id"], "inbox");

    // No two folders listed under one name: not a folder named like the
    // Inbox; and never "Inbox", which stands for it.
    assert!(create_feed_folder(&conn, "rss-acct", "all FEEDS").is_err());
    create_feed_folder(&conn, "rss-acct", "News").unwrap();
    assert!(rename_feed_folder(&conn, "rss-acct", "News", "All Feeds").is_err());
    // Filing a feed under the Inbox's shown name files it in no folder.
    assert_eq!(
        set_feed_folder(&conn, "rss-acct#rss#feed-1", "ALL FEEDS").unwrap()["folder"],
        ""
    );

    // Filing an unknown feed keeps no folder for it.
    assert!(set_feed_folder(&conn, "rss-acct#rss#nope", "Ghost").is_err());
    assert!(move_feed(&conn, "rss-acct#rss#nope", "rss-acct", Some("Ghost")).is_err());
    assert_eq!(names(&conn), ["All feeds", "News"]);
}

#[test]
fn an_export_titled_like_one_from_before_folders_keeps_its_folder() {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES('rss-src', 'rss', 'rss', 'Meron Feeds', '{}')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, title, feed_title, enabled, folder)
             VALUES('feed-1', 'rss-src', 'https://a.example/feed.xml', 'A', 'A', 1, 'News')",
        [],
    )
    .unwrap();
    let opml = export_opml(&conn, "rss-src").unwrap();

    let dst = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&dst).unwrap();
    dst.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
             VALUES('rss-dst', 'rss', 'rss', 'Dest', '{}')",
        [],
    )
    .unwrap();
    let db = Mutex::new(dst);
    assert_eq!(import_opml(&db, &opml, "rss-dst").unwrap(), 1);
    assert_eq!(
        feed_folders(&db.lock().unwrap(), "rss-dst"),
        [("https://a.example/feed.xml".into(), "News".into())]
    );
}

#[test]
fn feed_settings_filter_initial_add_and_survive_readding_and_sync() {
    let url = serve_feed(SAMPLE_RSS);
    let conn = Connection::open_in_memory().unwrap();
    store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);
    let account = add(&db, "", "News", None).unwrap();
    let account = account["id"].as_str().unwrap();
    let thread = format_thread_id(account, &rss_subscription_id(&url));
    let settings = FeedSettings {
        title_allowlist: " Unrelated, POST ".into(),
        title_blocklist: "second POST".into(),
        ..FeedSettings::default()
    };
    add_feed(&db, account, &url, Some("News"), Some(settings.clone())).unwrap();
    add_feed(&db, account, &url, None, None).unwrap();
    assert!(sync_account(&db, account).unwrap().is_empty());
    let conn = db.lock().unwrap();
    assert_eq!(
        feed_settings(&conn, &json!({"thread_id": thread})).unwrap(),
        json!(settings)
    );
    let (messages, _) = read_page_json(&conn, &thread, None, None).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["subject"], "First post");
    assert!(
        folders(&conn, account)
            .unwrap()
            .iter()
            .any(|folder| folder["name"] == "News")
    );
}

#[test]
fn retention_prunes_immediately_and_does_not_reintroduce_undated_entries_on_sync() {
    let url = serve_feed(SAMPLE_RSS);
    let conn = Connection::open_in_memory().unwrap();
    store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);
    let account = add(&db, &url, "News", None).unwrap();
    let account = account["id"].as_str().unwrap();
    let thread = format_thread_id(account, &rss_subscription_id(&url));
    let remaining_key = {
        let conn = db.lock().unwrap();
        let (initial, _) = read_page_json(&conn, &thread, None, None).unwrap();
        assert_eq!(initial.len(), 2);
        feed_settings(
            &conn,
            &json!({"thread_id": thread, "settings": {"retention_limit": 1}}),
        )
        .unwrap();
        let (remaining, _) = read_page_json(&conn, &thread, None, None).unwrap();
        assert_eq!(remaining.len(), 1);
        remaining[0]["id"].clone()
    };
    assert!(sync_account(&db, account).unwrap().is_empty());
    let conn = db.lock().unwrap();
    let (remaining, _) = read_page_json(&conn, &thread, None, None).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["id"], remaining_key);
    feed_settings(
        &conn,
        &json!({"thread_id": thread, "settings": {"retention_limit": 0}}),
    )
    .unwrap();
    drop(conn);
    assert!(sync_account(&db, account).unwrap().is_empty());
    let (messages, _) = read_page_json(&db.lock().unwrap(), &thread, None, None).unwrap();
    assert_eq!(messages.len(), 2);
    let restored = messages
        .iter()
        .find(|message| message["id"] != remaining_key)
        .unwrap();
    assert_eq!(restored["unread"], false);
}

#[test]
fn account_retention_applies_to_feeds_without_their_own_and_spares_starred() {
    let followed = serve_feed(SAMPLE_RSS);
    let own = serve_feed(SAMPLE_RSS);
    let conn = Connection::open_in_memory().unwrap();
    store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);
    let account = add(&db, &followed, "News", None).unwrap();
    let account = account["id"].as_str().unwrap();
    let keep_all = FeedSettings {
        retention_limit: Some(0),
        ..FeedSettings::default()
    };
    add_feed(&db, account, &own, None, Some(keep_all)).unwrap();
    let followed_sub = rss_subscription_id(&followed);
    let own_sub = rss_subscription_id(&own);
    let count = |conn: &Connection, sub: &str| -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE account = ?1 AND folder = ?2",
            params![account, sub],
            |row| row.get(0),
        )
        .unwrap()
    };
    let star_oldest = |conn: &Connection, starred: bool| {
        conn.execute(
            "UPDATE messages SET starred = ?3 WHERE rowid = (
               SELECT rowid FROM messages WHERE account = ?1 AND folder = ?2 ORDER BY date LIMIT 1)",
            params![account, followed_sub, starred],
        )
        .unwrap();
    };
    {
        let conn = db.lock().unwrap();
        assert_eq!(
            (count(&conn, &followed_sub), count(&conn, &own_sub)),
            (2, 2)
        );
        // A feed added without a limit of its own follows the account.
        let thread = format_thread_id(account, &followed_sub);
        assert_eq!(
            feed_settings(&conn, &json!({"thread_id": thread})).unwrap()["retention_limit"],
            Value::Null
        );

        // Starred articles are neither removed nor counted.
        star_oldest(&conn, true);
        assert_eq!(set_account_retention(&conn, account, 1).unwrap(), 0);
        assert_eq!(count(&conn, &followed_sub), 2);
        star_oldest(&conn, false);
        assert_eq!(set_account_retention(&conn, account, 1).unwrap(), 1);
        assert_eq!(account_retention_limit(&conn, account).unwrap(), 1);
        // The feed with its own "keep all" is left alone.
        assert_eq!(
            (count(&conn, &followed_sub), count(&conn, &own_sub)),
            (1, 2)
        );

        // Raising the default lets the pruned entry back on the next sync.
        assert_eq!(set_account_retention(&conn, account, 0).unwrap(), 0);
    }
    assert!(sync_account(&db, account).unwrap().is_empty());
    let conn = db.lock().unwrap();
    assert_eq!(count(&conn, &followed_sub), 2);
}

#[test]
fn opted_in_articles_are_cached_on_not_modified_and_survive_feed_refresh() {
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let article_requests = Arc::new(AtomicUsize::new(0));
    let requests = article_requests.clone();
    let offline = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopped = offline.clone();
    let feed = SAMPLE_RSS.replace("https://example.com/", &format!("http://{addr}/"));
    let server = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stopped.load(Ordering::Relaxed) {
                break;
            }
            let mut stream = stream.unwrap();
            let headers: Vec<_> = BufReader::new(&stream)
                .lines()
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .collect();
            let (status, mime, body) = if headers[0].starts_with("GET /feed.xml ") {
                if headers
                    .iter()
                    .any(|line| line.to_ascii_lowercase().starts_with("if-none-match:"))
                {
                    ("304 Not Modified", "application/rss+xml", "")
                } else {
                    ("200 OK", "application/rss+xml", feed.as_str())
                }
            } else {
                requests.fetch_add(1, Ordering::Relaxed);
                if headers[0].starts_with("GET /1 ") {
                    (
                        "200 OK",
                        "text/html",
                        "<nav>Navigation</nav><article><p>The complete article.</p><p>More reporting &amp; &lt;details&gt;.</p><pre>fn main() {\n    run();\n}</pre><script>ignore this</script></article>",
                    )
                } else {
                    ("503 Service Unavailable", "text/html", "Try later")
                }
            };
            write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });

    let url = format!("http://{addr}/feed.xml");
    let conn = Connection::open_in_memory().unwrap();
    store::run_migrations(&conn).unwrap();
    let db = Mutex::new(conn);
    let account = add(&db, &url, "News", None).unwrap();
    let account = account["id"].as_str().unwrap();
    let thread = format_thread_id(account, &rss_subscription_id(&url));
    sync_account(&db, account).unwrap();
    assert_eq!(article_requests.load(Ordering::Relaxed), 0);
    feed_settings(
        &db.lock().unwrap(),
        &json!({"thread_id": thread, "settings": {"fetch_full_article": true}}),
    )
    .unwrap();
    sync_account(&db, account).unwrap();
    assert_eq!(article_requests.load(Ordering::Relaxed), 2);

    // A changed filter clears the validators and causes a full feed refresh.
    // It preserves both the downloaded text and the failed-download backoff.
    feed_settings(
        &db.lock().unwrap(),
        &json!({"thread_id": thread, "settings": {
            "fetch_full_article": true, "title_allowlist": "post"
        }}),
    )
    .unwrap();
    sync_account(&db, account).unwrap();
    assert_eq!(article_requests.load(Ordering::Relaxed), 2);
    for expected_requests in [3, 4, 4] {
        db.lock()
            .unwrap()
            .execute(
                "UPDATE messages SET json = json_set(json, '$.article_attempt', 1)
             WHERE account = ?1 AND subject = 'Second post'",
                [account],
            )
            .unwrap();
        sync_account(&db, account).unwrap();
        assert_eq!(article_requests.load(Ordering::Relaxed), expected_requests);
    }
    offline.store(true, Ordering::Relaxed);
    std::net::TcpStream::connect(addr).unwrap();
    server.join().unwrap();

    let (messages, _) = read_page_json(&db.lock().unwrap(), &thread, None, None).unwrap();
    let full = messages
        .iter()
        .find(|message| message["subject"] == "First post")
        .unwrap();
    assert_eq!(
        full["body"],
        "The complete article.\n\nMore reporting & <details>.\n\nfn main() {\n    run();\n}"
    );
    let html = full["body_html"].as_str().unwrap();
    assert!(html.contains("white-space:pre-wrap"));
    assert!(html.contains("More reporting &amp; &lt;details&gt;."));
    assert!(html.contains("fn main() {\n    run();\n}"));
    let fallback = messages
        .iter()
        .find(|message| message["subject"] == "Second post")
        .unwrap();
    assert_eq!(fallback["body"], "And the second.");

    let conn = db.lock().unwrap();
    feed_settings(&conn, &json!({"thread_id": thread, "settings": {}})).unwrap();
    let (messages, _) = read_page_json(&conn, &thread, None, None).unwrap();
    let first = messages
        .iter()
        .find(|message| message["subject"] == "First post")
        .unwrap();
    assert_ne!(first["body"], full["body"]);
}

/// [`item_message`] as the JSON the frontends get.
#[allow(clippy::too_many_arguments)]
fn item_json(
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
) -> Value {
    serde_json::to_value(item_message(
        account,
        thread_sub_id,
        sub_id,
        sub_title,
        item_key,
        subject,
        unread,
        starred,
        extra_json,
        body_html,
        load_remote_images,
    ))
    .unwrap()
}

#[test]
fn a_page_names_its_icons_best_first() {
    let page = url::Url::parse("https://example.com/blog/").unwrap();
    let html = r#"<head><base href="/assets/">
        <link rel="stylesheet" href="a.css">
        <link rel="icon" type="image/svg+xml" href="a.svg">
        <link rel="shortcut icon" href="small.ico">
        <link rel="icon" sizes="16x16 96x96" href="large.png">
        <link rel="icon" href="data:image/png;base64,aGk=">
        <link rel="mask-icon" href="mask.svg">
        <link rel="apple-touch-icon" href="//cdn.example.com/touch.png"></head>"#;
    assert_eq!(
        icon::page_icons(html, &page),
        [
            "https://cdn.example.com/touch.png",
            "https://example.com/assets/large.png",
            "https://example.com/assets/small.ico",
            "https://example.com/assets/a.svg",
        ]
    );
    assert!(icon::page_icons("", &page).is_empty());
}

#[test]
fn an_atom_feeds_site_is_not_the_feed_itself() {
    let feed = parse::parse_feed(
        br#"<feed xmlns="http://www.w3.org/2005/Atom"><title>A</title><id>a</id>
        <updated>2026-08-25T12:00:00Z</updated>
        <link rel="self" href="https://example.com/feed.xml"/>
        <link href="https://example.com/"/></feed>"#,
    )
    .unwrap();
    assert_eq!(icon::site_link(&feed), "https://example.com/");
}

/// A feed's picture as `find` gets it from a site answering `pages`, and the
/// paths it asked for. Any other path is not found.
struct IconSite {
    root: String,
    asked: std::sync::Arc<Mutex<Vec<String>>>,
}

impl IconSite {
    fn new(pages: Vec<(&'static str, &'static str, Vec<u8>)>) -> Self {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let asked = std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let headers: Vec<String> = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                    .collect();
                let path = headers[0].split(' ').nth(1).unwrap().to_string();
                let page = pages.iter().find(|(at, ..)| *at == path);
                log.lock().unwrap().push(path);
                let (status, mime, body) = match page {
                    Some((_, mime, body)) => ("200 OK", *mime, body.as_slice()),
                    None => ("404 Not Found", "text/plain", &b""[..]),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        IconSite { root, asked }
    }

    /// `find` for `account`, then the paths asked for meanwhile.
    fn find(
        &self,
        account: &str,
        declared: &icon::Declared,
        metadata: &Value,
        now: i64,
    ) -> (String, Value, Vec<String>) {
        let feed = format!("{}/feed.xml", self.root);
        let (key, site) = icon::find(account, "feed-1", declared, (&feed, "/"), metadata, now);
        (key, site, std::mem::take(&mut self.asked.lock().unwrap()))
    }
}

/// An account of its own, whose cached icons go with it.
struct IconAccount(String);

impl IconAccount {
    fn new() -> Self {
        use_test_media_dir();
        IconAccount(format!("rss-icon-test-{}", uuid::Uuid::new_v4()))
    }
}

impl Drop for IconAccount {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(crate::parse::media_root().join(&self.0));
    }
}

fn icon_bytes(format: image::ImageFormat) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(16, 16)
        .write_to(&mut bytes, format)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn a_feed_without_an_icon_gets_its_sites_before_its_logo() {
    let site = IconSite::new(vec![
        ("/", "text/html", b"<link rel=icon href=/gone.png>".to_vec()),
        (
            "/favicon.ico",
            "image/x-icon",
            icon_bytes(image::ImageFormat::Ico),
        ),
        (
            "/logo.png",
            "image/png",
            icon_bytes(image::ImageFormat::Png),
        ),
    ]);
    let account = IconAccount::new();
    let declared = icon::Declared {
        icon: String::new(),
        logo: format!("{}/logo.png", site.root),
    };
    let (key, found, asked) = site.find(&account.0, &declared, &json!({}), 100);
    // An .ico is kept as a PNG.
    assert!(key.ends_with(".png"), "{key}");
    assert!(key_is_image(&crate::parse::media_root(), &key));
    assert_eq!(asked, ["/", "/gone.png", "/favicon.ico"]);

    // Known, it is not asked for again, however long after.
    let metadata = json!({ "site_icon": found });
    let (again, kept, asked) = site.find(&account.0, &declared, &metadata, 100_000_000);
    assert_eq!((again, &kept), (key, &metadata["site_icon"]));
    assert!(asked.is_empty(), "{asked:?}");

    // The feed's own icon comes before the site's.
    let declared = icon::Declared {
        icon: declared.logo.clone(),
        logo: String::new(),
    };
    let (_, _, asked) = site.find(&account.0, &declared, &metadata, 100);
    assert_eq!(asked, ["/logo.png"]);
}

#[test]
fn a_site_without_an_icon_is_left_alone_for_a_week() {
    let site = IconSite::new(vec![]);
    let account = IconAccount::new();
    let none = icon::Declared::default();
    let (key, missed, asked) = site.find(&account.0, &none, &json!({}), 100);
    assert_eq!(key, "");
    assert_eq!(asked, ["/", "/favicon.ico"]);

    let metadata = json!({ "site_icon": missed });
    let (_, _, asked) = site.find(&account.0, &none, &metadata, 200);
    assert!(asked.is_empty(), "{asked:?}");
    let week = 7 * 24 * 3600;
    let (_, _, asked) = site.find(&account.0, &none, &metadata, 100 + week);
    assert_eq!(asked, ["/", "/favicon.ico"]);
}

#[test]
fn an_unchanged_feed_without_an_icon_gets_its_sites() {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let feed = SAMPLE_RSS.replace("https://example.com", &root);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let headers: Vec<String> = BufReader::new(&stream)
                .lines()
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .collect();
            let known = headers
                .iter()
                .any(|line| line.to_ascii_lowercase().starts_with("if-none-match:"));
            let (status, body) = match headers[0].split(' ').nth(1).unwrap() {
                "/feed.xml" if known => ("304 Not Modified", Vec::new()),
                "/feed.xml" => ("200 OK", feed.clone().into_bytes()),
                "/favicon.ico" => ("200 OK", icon_bytes(image::ImageFormat::Ico)),
                _ => ("404 Not Found", Vec::new()),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });

    let conn = Connection::open_in_memory().unwrap();
    store::run_migrations(&conn).unwrap();
    let account = IconAccount::new();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, display_name, config)
         VALUES(?1, 'rss', 'rss', 'Feeds', '{}')",
        [&account.0],
    )
    .unwrap();
    let url = format!("{root}/feed.xml");
    conn.execute(
        "INSERT INTO subscriptions(id, account, url, enabled) VALUES(?1, ?2, ?3, 1)",
        params![rss_subscription_id(&url), account.0, url],
    )
    .unwrap();
    let db = Mutex::new(conn);
    let shown = || {
        let conn = db.lock().unwrap();
        let cards = recent_json(&conn, &account.0, "inbox", "", "all", 10).unwrap();
        let card = cards.iter().find(|card| card["all_feeds"] != true);
        card.unwrap()["feed_icon"].as_str().unwrap().to_string()
    };
    sync_account(&db, &account.0).unwrap();
    let key = shown();
    assert!(key_is_image(&crate::parse::media_root(), &key), "{key:?}");

    // As a feed synced before its site was asked, then one not changed since.
    db.lock()
        .unwrap()
        .execute(
            "UPDATE subscriptions SET json = json_remove(json_set(json, '$.icon_key', ''), '$.site_icon')",
            [],
        )
        .unwrap();
    assert_eq!(shown(), "");
    sync_account(&db, &account.0).unwrap();
    assert_eq!(shown(), key);
}

#[test]
fn an_icon_a_page_names_at_the_usual_address_is_asked_for_once() {
    let html = b"<link rel=icon href=/favicon.ico>".to_vec();
    let site = IconSite::new(vec![("/", "text/html", html)]);
    let account = IconAccount::new();
    let none = icon::Declared::default();
    let (_, _, asked) = site.find(&account.0, &none, &json!({}), 100);
    assert_eq!(asked, ["/", "/favicon.ico"]);
}
