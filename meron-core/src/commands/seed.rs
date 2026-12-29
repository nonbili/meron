// The store the frontend command contracts (`desktop/testdata/commands/`) are
// recorded against, included by the library's and the sidecar's tests alike;
// so only fully qualified paths. Every name and address in it is fictional.

/// A store in memory, and local folders in another.
#[derive(Default)]
struct SeedHost {
    archive: std::sync::Mutex<Option<std::sync::Arc<meron_core::engine::Engine>>>,
    /// This host's engine is the local folders' own.
    is_archive: bool,
    /// The store in this file instead of in memory, so another host (the
    /// mobile core's, opening `meron.db` in its data folder) can read it.
    file: Option<std::path::PathBuf>,
}

impl meron_core::engine::EngineHost for SeedHost {
    fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
        if self.is_archive {
            return meron_core::store::open_archive_at(":memory:", None);
        }
        match &self.file {
            Some(file) => meron_core::store::open_at(file),
            None => meron_core::store::open_at(":memory:"),
        }
    }
    fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut meron_core::imap::Creds) {}
    fn store_secret(
        &self,
        _: &rusqlite::Connection,
        _: &str,
        _: &meron_core::secrets::Secrets,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    fn has_local_folders(&self, _main: &meron_core::engine::Engine) -> anyhow::Result<bool> {
        Ok(true)
    }
    /// A scratch folder, never the user's attachment cache.
    fn media_root(&self) -> std::path::PathBuf {
        std::env::temp_dir().join("meron-contract-media")
    }
    fn local_archive(
        &self,
        _main: &meron_core::engine::Engine,
    ) -> anyhow::Result<std::sync::Arc<meron_core::engine::Engine>> {
        let mut slot = self.archive.lock().unwrap();
        if let Some(archive) = slot.as_ref() {
            return Ok(archive.clone());
        }
        let archive = std::sync::Arc::new(meron_core::engine::Engine::for_archive(Box::new(
            SeedHost {
                is_archive: true,
                ..Default::default()
            },
        ))?);
        {
            let db = archive.db.lock().unwrap();
            meron_core::store::create_local_folder(&db, "Receipts")?;
            meron_core::store::create_local_folder(&db, "Trips/Kyoto")?;
        }
        *slot = Some(archive.clone());
        Ok(archive)
    }
}

fn seed_creds(email: &str, password: &str) -> meron_core::imap::Creds {
    meron_core::imap::Creds {
        host: "imap.example.com".into(),
        port: 993,
        user: email.into(),
        password: password.into(),
        tls: true,
        starttls: false,
        smtp_host: "smtp.example.com".into(),
        smtp_port: 465,
        smtp_tls: true,
        smtp_starttls: false,
        auth_type: "password".into(),
        access_token: None,
        refresh_token: None,
        token_expires_at: 0,
        oauth_client_id: String::new(),
        oauth_client_secret: String::new(),
        oauth_token_url: String::new(),
        oauth_scope: String::new(),
        proxy: meron_core::proxy::ProxyChoice::Global,
        cert_pin: None,
        smtp_cert_pin: None,
        rejected_grant: None,
    }
}

fn seed_message(
    uid: u32,
    subject: &str,
    from: (&str, &str),
    date: i64,
) -> meron_core::imap::MessageHeader {
    meron_core::imap::MessageHeader {
        uid,
        subject: subject.into(),
        from_name: from.0.into(),
        from_addr: from.1.into(),
        date,
        message_id: format!("<m{uid}@example.com>"),
        ..Default::default()
    }
}

/// An engine over a fresh store: Ada's mail account, signed in; Grace's,
/// whose password is missing, holding a few threads; and a feed account.
#[allow(dead_code)] // The mobile fixtures seed through `seeded_engine_in`.
async fn seeded_engine() -> std::sync::Arc<meron_core::engine::Engine> {
    seeded_engine_with(SeedHost::default()).await
}

/// [`seeded_engine`], its store kept in `dir/meron.db`, where the mobile
/// core looks for it.
#[allow(dead_code)] // Used by the mobile fixtures only.
async fn seeded_engine_in(dir: &std::path::Path) -> std::sync::Arc<meron_core::engine::Engine> {
    seeded_engine_with(SeedHost {
        file: Some(dir.join("meron.db")),
        ..Default::default()
    })
    .await
}

async fn seeded_engine_with(host: SeedHost) -> std::sync::Arc<meron_core::engine::Engine> {
    use meron_core::imap::{Folder, MessageHeader};
    use meron_core::store;
    let engine = std::sync::Arc::new(meron_core::engine::Engine::new(Box::new(host)).unwrap());
    {
        let db = engine.db.lock().unwrap();
        for (id, name) in [
            ("ada@example.com", "Ada Example"),
            ("grace@example.org", "Grace Sample"),
        ] {
            let meta = store::AccountMeta {
                engine: "mail".into(),
                provider: "custom".into(),
                email: id.into(),
                display_name: name.into(),
                avatar_url: String::new(),
                sender_name: String::new(),
            };
            store::upsert_account(&db, id, &meta, &seed_creds(id, "")).unwrap();
        }
        store::set_account_color(&db, "grace@example.org", Some("#3366cc")).unwrap();
        db.execute(
            "INSERT INTO accounts(id, engine, provider, email, display_name, config, sort_order)
                 VALUES('rss-news', 'rss', 'rss', 'rss-news.local', 'News', '{}', 5)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO subscriptions(id, account, url, title, feed_title, enabled)
                 VALUES('feed-garden', 'rss-news', 'https://garden.example/feed', 'Garden Notes', 'Garden Notes', 1)",
            [],
        )
        .unwrap();
        store::upsert_rss_item(
            &db,
            "rss-news",
            "feed-garden",
            "item-frost",
            "Frost dates for 2026",
            false,
            None,
            &store::RssItemExtra {
                author: "Garden Notes".into(),
                link: "https://garden.example/frost".into(),
                summary: "When to plant out this spring.".into(),
                content: String::new(),
                images: vec![],
                videos: vec![],
                published_at: 1_767_225_600,
                updated_at: 0,
                fetched_at: 1_767_225_700,
            },
        )
        .unwrap();
        let folder = |name: &str, special_use: Option<&str>| Folder {
            name: name.into(),
            delimiter: Some("/".into()),
            special_use: special_use.map(str::to_string),
            ..Default::default()
        };
        store::upsert_folders(
            &db,
            "ada@example.com",
            &[
                folder("INBOX", None),
                folder("Archive", None),
                // "Entwürfe" in modified UTF-7.
                folder("Entw&APw-rfe", Some("drafts")),
                folder("Quarantine", Some("junk")),
                folder("Projects/Garden", None),
            ],
        )
        .unwrap();
        store::upsert_messages(
            &db,
            "ada@example.com",
            "INBOX",
            &[
                MessageHeader {
                    uid: 1,
                    subject: "Seed order".into(),
                    seen: false,
                    ..Default::default()
                },
                MessageHeader {
                    uid: 2,
                    subject: "Read already".into(),
                    seen: true,
                    ..Default::default()
                },
            ],
        )
        .unwrap();
        assert!(store::set_folder_notify(&db, "ada@example.com", "Projects/Garden", true).unwrap());

        let grace = "grace@example.org";
        store::upsert_folders(
            &db,
            grace,
            &[
                folder("INBOX", None),
                folder("Sent", Some("sent")),
                folder("Archive", Some("archive")),
            ],
        )
        .unwrap();
        let day = 1_767_225_600; // 2026-01-01
        let ada = ("Ada Example", "ada@example.com");
        let linus = ("Linus Field", "linus@example.net");
        let mut reply = seed_message(11, "Re: Greenhouse plans", linus, day + 3_600);
        reply.in_reply_to = "<m10@example.com>".into();
        reply.thread_key = "<m10@example.com>".into();
        reply.seen = true;
        reply.starred = true;
        reply.files = Some(vec![store::CardFile {
            filename: "layout.pdf".into(),
            mime: "application/pdf".into(),
        }]);
        let mut invoice = seed_message(
            12,
            "Invoice 2026-01",
            ("Garden Supply", "billing@garden.example"),
            day + 7_200,
        );
        invoice.seen = true;
        store::upsert_messages(
            &db,
            grace,
            "INBOX",
            &[
                meron_core::imap::MessageHeader {
                    thread_key: "<m10@example.com>".into(),
                    ..seed_message(10, "Greenhouse plans", ada, day)
                },
                reply,
                invoice,
                seed_message(13, "Seed swap", ada, day + 10_800),
            ],
        )
        .unwrap();
        store::set_folder_state(&db, grace, "INBOX", 1, 14).unwrap();
        // Bodies already downloaded, so reading the thread needs no server.
        for (uid, subject, from, to, body) in [
            (
                10,
                "Greenhouse plans",
                ada,
                "Grace Sample <grace@example.org>",
                "Shall we put the greenhouse by the shed?",
            ),
            (
                11,
                "Re: Greenhouse plans",
                linus,
                "Grace Sample <grace@example.org>, Ada Example <ada@example.com>",
                "Yes, and here is a layout.\n\n> Shall we put the greenhouse by the shed?",
            ),
            (
                12,
                "Invoice 2026-01",
                ("Garden Supply", "billing@garden.example"),
                "grace@example.org",
                "Your invoice for January is attached.",
            ),
        ] {
            store::save_cached_message(
                &db,
                grace,
                "INBOX",
                uid,
                &meron_core::parse::Message {
                    subject: subject.into(),
                    from_name: from.0.into(),
                    from_addr: from.1.into(),
                    to: to.into(),
                    message_id: format!("<m{uid}@example.com>"),
                    body: body.into(),
                    mailing_list: Some(false),
                    // The layout the reply's card lists, too big to keep, so
                    // no read downloads the message again for it.
                    attachments: if uid == 11 {
                        vec![meron_core::parse::Attachment {
                            filename: "layout.pdf".into(),
                            mime: "application/pdf".into(),
                            size: 52_000,
                            key: None,
                            oversized: true,
                            url: None,
                        }]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let mut sent = seed_message(1, "Re: Seed swap", ("Grace Sample", grace), day + 12_000);
        sent.in_reply_to = "<m13@example.com>".into();
        sent.seen = true;
        store::upsert_messages(&db, grace, "Sent", &[sent]).unwrap();
    }
    engine.accounts.lock().await.insert(
        "ada@example.com".into(),
        seed_creds("ada@example.com", "fictional-password"),
    );
    engine
}

/// Who Linus's reply to Grace went to, which the other fixtures leave out: a
/// reaction to it goes to him, copying Ada.
#[allow(dead_code)] // Used by the reaction fixtures only.
fn seed_recipients(engine: &meron_core::engine::Engine) {
    engine
        .db
        .lock()
        .unwrap()
        .execute(
            r#"UPDATE messages SET json = json_set(json, '$.to', json('[
                 {"name":"Grace Sample","addr":"grace@example.org"},
                 {"name":"Ada Example","addr":"ada@example.com"}]'))
               WHERE account = 'grace@example.org' AND folder = 'INBOX' AND uid = 11"#,
            [],
        )
        .unwrap();
}

/// Grace's mail and the feed items, each as `[seen, starred]` by
/// `account folder id`: what a mutation changed in the store.
#[allow(dead_code)] // Used by the mutation fixtures only.
fn flag_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let db = engine.db.lock().unwrap();
    let mut stmt = db
        .prepare(
            "SELECT account || ' ' || folder || ' ' || msg_id, seen <> 0, starred <> 0
               FROM messages WHERE account IN ('grace@example.org', 'rss-news')
              ORDER BY 1",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                serde_json::json!([row.get::<_, bool>(1)?, row.get::<_, bool>(2)?]),
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<serde_json::Map<_, _>>>()
        .unwrap();
    serde_json::Value::Object(rows)
}

/// Points Grace's account and the feed at a closed port on this machine, so
/// a command that reaches their servers fails at once without the network;
/// and gives the feed more items, so marking one item shows the others left
/// alone.
#[allow(dead_code)] // Used by the fixtures of commands that go online only.
fn prepare_mutations(engine: &meron_core::engine::Engine) {
    let db = engine.db.lock().unwrap();
    db.execute(
        "UPDATE accounts SET config = json_set(config, '$.host', '127.0.0.1', '$.port', 1,
                '$.smtp_host', '127.0.0.1', '$.smtp_port', 1)
          WHERE id = 'grace@example.org'",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE subscriptions SET url = 'http://127.0.0.1:1/feed' WHERE id = 'feed-garden'",
        [],
    )
    .unwrap();
    // Beside the read, unstarred `item-frost`: `item-mulch`, unread and
    // starred, so every mark changes an item; another of each, so a mark of
    // one item that reached the whole feed shows. `item-compost` is the
    // newest, which marking the whole feed unread flags.
    for (key, title, published_at, unread_starred) in [
        ("item-mulch", "Mulching in winter", 1_767_139_200, true),
        ("item-bulbs", "Planting bulbs late", 1_767_052_800, true),
        (
            "item-compost",
            "Compost through the cold",
            1_767_312_000,
            false,
        ),
    ] {
        meron_core::store::upsert_rss_item(
            &db,
            "rss-news",
            "feed-garden",
            key,
            title,
            unread_starred,
            None,
            &meron_core::store::RssItemExtra {
                author: "Garden Notes".into(),
                link: format!("https://garden.example/{key}"),
                summary: String::new(),
                content: String::new(),
                images: vec![],
                videos: vec![],
                published_at,
                updated_at: 0,
                fetched_at: 1_767_312_100,
            },
        )
        .unwrap();
        db.execute(
            "UPDATE messages SET starred = ?2 WHERE account = 'rss-news' AND msg_id = ?1",
            rusqlite::params![key, unread_starred],
        )
        .unwrap();
    }
}

/// An error as the fixtures record it: `offline` when the connection to the
/// closed port was refused, or not allowed at all in a sandbox without
/// loopback (wordings vary by platform); any other as it is.
#[allow(dead_code)] // Used by the fixtures of commands that go online only.
fn fixture_error(err: &anyhow::Error) -> String {
    let closed = |io: &std::io::Error| {
        matches!(
            io.kind(),
            std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::PermissionDenied
                // Port 0 on macOS; Linux refuses it.
                | std::io::ErrorKind::AddrNotAvailable
        )
    };
    // A feed's fetch says so as an HTTP client's error.
    let refused = err.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(closed)
            || matches!(cause.downcast_ref::<ureq::Error>(), Some(ureq::Error::Io(io)) if closed(io))
    });
    if refused {
        return "offline".into();
    }
    format!("{err:#}")
}

/// A send time far ahead, so a seeded or created message stays queued.
#[allow(dead_code)] // Used by the outbox fixtures only.
const LATER: i64 = 4_102_444_800;

/// Grace's outbox: a message of each state the outbox shows.
#[allow(dead_code)] // Used by the outbox fixtures only.
fn seed_outbox(engine: &meron_core::engine::Engine) {
    let db = engine.db.lock().unwrap();
    for (id, status, detail, subject) in [
        ("s-greenhouse", "queued", "", "Greenhouse opening"),
        (
            "s-frost",
            "failed",
            "the server refused the message",
            "Frost warning",
        ),
        (
            "s-mulch",
            "uncertain",
            "the server did not confirm delivery",
            "Mulch order",
        ),
        ("s-bulbs", "cancelled", "", "Bulb swap"),
        (
            "s-compost",
            "partial",
            "lin@example.net did not get it",
            "Compost rota",
        ),
    ] {
        let payload = serde_json::json!({
            "account": "grace@example.org",
            "to": "ada@example.com",
            "cc": "",
            "bcc": "",
            "from": "",
            "subject": subject,
            "body": format!("{subject}: details inside."),
            "html": format!("<p>{subject}</p><img src=\"cid:leaf\">"),
            "draft_id": format!("<{id}-draft@example.org>"),
            "message_id": format!("<{id}@example.org>"),
            "attachments": [
                { "filename": "rota.txt", "mime": "text/plain", "data": "cm90YQ==", "inline_id": "" },
                { "filename": "leaf.png", "mime": "image/png", "data": "bGVhZg==", "inline_id": "leaf" },
            ],
        });
        db.execute(
            "INSERT INTO scheduled_mail(id, send_at, account, recipients, subject, payload, status, detail)
             VALUES(?1, ?2, 'grace@example.org', 'ada@example.com', ?3, ?4, ?5, ?6)",
            rusqlite::params![id, LATER, subject, payload.to_string(), status, detail],
        )
        .unwrap();
    }
}

/// The outbox as the fixtures record it: a send time within a minute of the
/// clock (sent now) as `now`, and only whether there is a detail, whose
/// wording varies.
#[allow(dead_code)] // Used by the outbox fixtures only.
fn outbox_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let mut list = meron_core::engine::scheduled::list(engine).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    for item in list["items"].as_array_mut().unwrap() {
        if (item["send_at"].as_i64().unwrap() - now).abs() <= 60 {
            item["send_at"] = "now".into();
        }
        let detailed = !item["detail"].as_str().unwrap().is_empty();
        item["detail"] = detailed.into();
    }
    list
}

/// Two receipts kept in the local folder `Receipts` (UIDs 1 and 2).
#[allow(dead_code)] // Used by the placement fixtures only.
fn seed_local_mail(engine: &meron_core::engine::Engine) {
    let archive = engine.host.local_archive(engine).unwrap();
    let db = archive.db.lock().unwrap();
    let raws: Vec<String> = [(1042, "Thu, 1 Jan 2026 10:00:00 +0000"), (1043, "Fri, 2 Jan 2026 10:00:00 +0000")]
        .iter()
        .map(|(number, date)| {
            format!(
                "From: Garden Supply <billing@garden.example>\r\nTo: grace@example.org\r\n\
                 Subject: Receipt {number}\r\nDate: {date}\r\nMessage-ID: <r{number}@garden.example>\r\n\
                 \r\nThank you for your order.\r\n"
            )
        })
        .collect();
    let inputs: Vec<_> = raws
        .iter()
        .map(|raw| meron_core::store::ArchiveInput {
            raw: raw.as_bytes(),
            seen: false,
            starred: false,
            thread_key: String::new(),
            date_fallback: 0,
            source: "grace@example.org/INBOX".into(),
        })
        .collect();
    let uids = meron_core::store::archive_messages(
        &db,
        "Receipts",
        &inputs,
        &meron_core::engine::EngineHost::media_root(&*engine.host),
    )
    .unwrap();
    assert_eq!(uids, [1, 2]);
}

/// Where Grace's mail and the local folders' mail is, as
/// `account folder uid subject`: what a move, copy or delete changed.
#[allow(dead_code)] // Used by the placement fixtures only.
fn placement_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    fn rows(db: &rusqlite::Connection, account: &str) -> Vec<String> {
        let mut stmt = db
            .prepare(
                "SELECT account || ' ' || folder || ' ' || uid || ' ' || subject
                   FROM messages WHERE account = ?1 ORDER BY folder, uid",
            )
            .unwrap();
        stmt.query_map([account], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }
    let mut placed = rows(&engine.db.lock().unwrap(), "grace@example.org");
    let archive = engine.host.local_archive(engine).unwrap();
    placed.extend(rows(
        &archive.db.lock().unwrap(),
        meron_core::store::LOCAL_ACCOUNT_ID,
    ));
    serde_json::json!(placed)
}

/// Tags on Grace's mail (`garden` on the greenhouse thread, `invoice` on
/// the invoice) and on a local receipt (`invoice`), so a rename or delete
/// shows where it reached.
#[allow(dead_code)] // Used by the tag fixtures only.
fn seed_tags(engine: &meron_core::engine::Engine) {
    use meron_core::store;
    let tag = |db: &rusqlite::Connection, account: &str, folder: &str, uids: &[u32], tag: &str| {
        let targets = store::tag_targets(db, account, folder, "", uids).unwrap();
        store::retag(db, account, &targets, &[tag.to_string()], &[], false).unwrap();
    };
    {
        let db = engine.db.lock().unwrap();
        tag(&db, "grace@example.org", "INBOX", &[10, 11], "garden");
        tag(&db, "grace@example.org", "INBOX", &[12], "invoice");
    }
    let archive = engine.host.local_archive(engine).unwrap();
    tag(
        &archive.db.lock().unwrap(),
        store::LOCAL_ACCOUNT_ID,
        "Receipts",
        &[1],
        "invoice",
    );
}

/// Every tag on a message, as `account message tag` (the message by its
/// Message-ID, or `uid:folder:uid` without one), in the store and the local
/// folders: what a tag change reached.
#[allow(dead_code)] // Used by the tag fixtures only.
fn tag_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    fn rows(db: &rusqlite::Connection) -> Vec<String> {
        let mut stmt = db
            .prepare(
                "SELECT account || ' ' || tag_key || ' ' || tag FROM message_tags
                  WHERE state IN (0, 1) ORDER BY 1",
            )
            .unwrap();
        stmt.query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }
    let mut tags = rows(&engine.db.lock().unwrap());
    let archive = engine.host.local_archive(engine).unwrap();
    tags.extend(rows(&archive.db.lock().unwrap()));
    serde_json::json!(tags)
}

/// Two rules: `r-invoices` tags what Garden Supply sends `invoice`, and
/// `r-greenhouse` stars greenhouse mail in Grace's account.
#[allow(dead_code)] // Used by the rule fixtures only.
fn seed_rules(engine: &meron_core::engine::Engine) {
    let rules = serde_json::from_value(serde_json::json!([
        {
            "id": "r-invoices",
            "conditions": [{ "field": "from", "value": "billing@garden.example" }],
            "tags": ["invoice"],
        },
        {
            "id": "r-greenhouse",
            "conditions": [{ "field": "subject", "value": "greenhouse" }],
            "star": true,
            "accounts": ["grace@example.org"],
        },
    ]))
    .unwrap();
    meron_core::store::set_rules(&engine.db.lock().unwrap(), rules).unwrap();
}

/// The rules as the editor reads them, and what is running or was logged
/// (a log entry of a minute ago or less `at` "now"): what a rule command
/// changed.
#[allow(dead_code)] // Used by the rule fixtures only.
fn rule_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let db = engine.db.lock().unwrap();
    let mut status = serde_json::json!(meron_core::store::rule_status(&db).unwrap());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    for entry in status["log"].as_array_mut().into_iter().flatten() {
        if entry["at"]
            .as_i64()
            .is_some_and(|at| (at - now).abs() <= 60)
        {
            entry["at"] = "now".into();
        }
    }
    serde_json::json!({
        "rules": meron_core::store::rules_for_editing(&db).unwrap(),
        "status": status,
    })
}

/// A value as the fixtures record it: an id the core just made up (a prefix,
/// a dash and 16 random characters) as `<prefix>-new`, and a time
/// (`…_at`, `…_after`) within a minute of the clock as `now`, so a recording doesn't change from run to
/// run.
#[allow(dead_code)] // Used by fixtures with made-up ids or times only.
/// Whether `text` is a refused connection, as the platform words it (or,
/// in its own language, by its OS error number).
fn offline_text(text: &str) -> bool {
    let closed = [
        "Connection refused",
        "actively refused",
        "Operation not permitted",
        "Permission denied",
    ];
    closed.iter().any(|closed| text.contains(closed))
        || [111, 61, 10061, 1, 13]
            .iter()
            .any(|code| text.contains(&format!("(os error {code})")))
}

fn stable(value: &mut serde_json::Value) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    fn walk(value: &mut serde_json::Value, key: &str, now: i64) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, value) in map.iter_mut() {
                    walk(value, key, now);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    walk(item, key, now);
                }
            }
            serde_json::Value::String(text) => {
                if let Some(prefix) = made_up_id(text) {
                    *text = format!("{prefix}-new");
                } else if let Some(made) = made_up_message_id(text) {
                    *text = made;
                } else if key == "message" && offline_text(text) {
                    // A failure an answer lists, worded by the platform (or
                    // in its language, so its OS error number too): as
                    // `fixture_error` records one.
                    *text = "offline".into();
                }
            }
            serde_json::Value::Number(number)
                if (key.ends_with("_at") || key.ends_with("_after"))
                    && number.as_i64().is_some_and(|at| (at - now).abs() <= 60) =>
            {
                *value = "now".into();
            }
            _ => {}
        }
    }
    walk(value, "", now);
}

/// A Message-ID the core made up (`meron-` or `meron-draft-`, 32 random hex
/// digits, `@` and the domain), with `new` for the random part.
fn made_up_message_id(text: &str) -> Option<String> {
    let (local, domain) = text.split_once('@')?;
    let random = local
        .strip_prefix("meron-draft-")
        .or_else(|| local.strip_prefix("meron-"))?;
    (random.len() == 32 && random.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("{}new@{domain}", &local[..local.len() - 32]))
}

/// The prefix of an id the core made up: lowercase letters, a dash and 16
/// random URL-safe characters.
#[allow(dead_code)] // Used by fixtures with made-up ids only.
fn made_up_id(text: &str) -> Option<String> {
    let (prefix, rest) = text.split_once('-')?;
    let random = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    (!prefix.is_empty()
        && prefix.bytes().all(|b| b.is_ascii_lowercase())
        && rest.len() == 16
        && rest.bytes().all(random))
    .then(|| prefix.to_string())
}

/// Two task lists: `tasklist-garden`, with seeds to order (due), a shed
/// already painted, and Grace's greenhouse thread to answer; and
/// `tasklist-home`, empty.
#[allow(dead_code)] // Used by the task fixtures only.
fn seed_tasks(engine: &meron_core::engine::Engine) {
    let db = engine.db.lock().unwrap();
    meron_core::store::insert_task_list(&db, "tasklist-garden", "Garden").unwrap();
    meron_core::store::insert_task_list(&db, "tasklist-home", "Home").unwrap();
    let task = |id: &str, title: &str, notes: &str, due_at: i64, thread_id: &str| {
        let account = if thread_id.is_empty() {
            ""
        } else {
            "grace@example.org"
        };
        meron_core::store::insert_task(
            &db,
            id,
            "tasklist-garden",
            title,
            notes,
            due_at,
            account,
            thread_id,
            "",
        )
        .unwrap();
    };
    task(
        "task-seeds",
        "Order seeds",
        "Tomatoes and beans",
        1_900_000_000,
        "",
    );
    task("task-shed", "Paint the shed", "", 0, "");
    task(
        "task-greenhouse",
        "Answer Grace about the greenhouse",
        "",
        0,
        "grace@example.org#INBOX#12",
    );
    meron_core::tasks::set_done(&db, "task-shed", true).unwrap();
}

/// Every task list and task, in order, as `[list, title]` and
/// `[list, task, title, notes, due, done, thread]`: what a task command
/// changed.
#[allow(dead_code)] // Used by the task fixtures only.
fn task_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let db = engine.db.lock().unwrap();
    let mut rows = Vec::new();
    for list in meron_core::store::task_lists(&db).unwrap() {
        rows.push(serde_json::json!([list.id, list.title]));
        for task in meron_core::store::tasks_for_list(&db, &list.id, true).unwrap() {
            rows.push(serde_json::json!([
                list.id,
                task.id,
                task.title,
                task.notes,
                task.due_at,
                task.completed_at > 0,
                task.thread_id,
            ]));
        }
    }
    let mut state = serde_json::json!(rows);
    stable(&mut state);
    state
}

/// Two settings: the `meadow` theme and Grace's signature.
#[allow(dead_code)] // Used by the settings fixtures only.
fn seed_prefs(engine: &meron_core::engine::Engine) {
    let db = engine.db.lock().unwrap();
    meron_core::store::setting_set(&db, "theme_id", &serde_json::json!("meadow")).unwrap();
    meron_core::store::setting_set(&db, "signature", &serde_json::json!("Grace\nGreenhouse"))
        .unwrap();
}

/// The settings a settings command may have changed.
#[allow(dead_code)] // Used by the settings fixtures only.
fn pref_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let keys = [
        "theme_id",
        "signature",
        "density",
        "tasks_enabled",
        "contact_note:ada@example.com",
    ];
    let keys = keys.map(String::from);
    meron_core::store::settings_get(&engine.db.lock().unwrap(), &keys).unwrap()
}

/// A note on Ada.
#[allow(dead_code)] // Used by the contact fixtures only.
fn seed_contact_notes(engine: &meron_core::engine::Engine) {
    let db = engine.db.lock().unwrap();
    let note = serde_json::json!("Shares seedlings in spring");
    meron_core::store::setting_set(&db, "contact_note:ada@example.com", &note).unwrap();
}

/// A smart folder of Grace's inbox grouped by person, and what she wrote to
/// Linus. Ada and Grace are both the user's own accounts.
#[allow(dead_code)] // Used by the people fixtures only.
fn seed_people(engine: &meron_core::engine::Engine) {
    use meron_core::store;
    let db = engine.db.lock().unwrap();
    let (account, linus) = ("grace@example.org", "linus@example.net");
    let mut sent = seed_message(
        21,
        "Tomato seedlings",
        ("Grace Sample", account),
        1_767_240_000,
    );
    sent.seen = true;
    sent.to = vec![meron_core::imap::Recipient {
        name: "Linus Field".into(),
        addr: linus.into(),
    }];
    store::upsert_messages(&db, account, "Sent", &[sent]).unwrap();
    let mut asked = seed_message(14, "Spare pots", ("Linus Field", linus), 1_767_236_400);
    asked.to = vec![meron_core::imap::Recipient {
        name: "Grace Sample".into(),
        addr: account.into(),
    }];
    store::upsert_messages(&db, account, "INBOX", &[asked]).unwrap();
    store::save_cached_message(
        &db,
        account,
        "INBOX",
        14,
        &meron_core::parse::Message {
            subject: "Spare pots".into(),
            from_name: "Linus Field".into(),
            from_addr: linus.into(),
            to: format!("Grace Sample <{account}>"),
            message_id: "<m14@example.com>".into(),
            body: "Do you have any pots left?".into(),
            mailing_list: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    store::save_cached_message(
        &db,
        account,
        "Sent",
        21,
        &meron_core::parse::Message {
            subject: "Tomato seedlings".into(),
            from_name: "Grace Sample".into(),
            from_addr: account.into(),
            to: format!("Linus Field <{linus}>"),
            message_id: "<m21@example.com>".into(),
            body: "Would you like some of mine?".into(),
            preview: "Would you like some of mine?".into(),
            mailing_list: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    let views = serde_json::json!([{ "id": "people", "name": "People", "groupBy": "person",
        "folders": [{ "accountId": account, "folderId": "inbox" }] },
        { "id": "seeds", "name": "Seeds", "groupBy": "person", "query": "seeds",
          "folders": [{ "accountId": account, "folderId": "INBOX" }] },
        { "id": "apart", "name": "By account", "groupBy": "personAccount",
        "folders": [{ "accountId": account, "folderId": "inbox" }] }]);
    store::setting_set(&db, store::CUSTOM_VIEWS_KEY, &views).unwrap();
}

/// The muted conversations.
#[allow(dead_code)] // Used by the mute fixture only.
fn mute_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let muted = meron_core::store::muted_threads(&engine.db.lock().unwrap()).unwrap();
    serde_json::json!(muted.into_iter().collect::<std::collections::BTreeSet<_>>())
}

/// The contact notes and the theme: what a note command changed.
#[allow(dead_code)] // Used by the contact fixtures only.
fn contact_note_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let keys = [
        "contact_note:ada@example.com",
        "contact_note:linus@example.net",
        "theme_id",
    ]
    .map(String::from);
    meron_core::store::settings_get(&engine.db.lock().unwrap(), &keys).unwrap()
}

/// Two events in the local calendar: `event-picnic`, two hours by the river,
/// and `event-market`, an all-day market every week.
#[allow(dead_code)] // Used by the calendar fixtures only.
fn seed_events(engine: &meron_core::engine::Engine) {
    let db = engine.db.lock().unwrap();
    let event = |id: &str, params: serde_json::Value| {
        let input = meron_core::calendar::events::EventInput::from_params(&params);
        let made = meron_core::calendar::events::create_event(&db, &input).unwrap();
        db.execute(
            "UPDATE events SET id = ?1 WHERE id = ?2",
            [id, made["event"]["id"].as_str().unwrap()],
        )
        .unwrap();
    };
    event(
        "event-picnic",
        serde_json::json!({
            "title": "Picnic", "location": "Riverside park",
            "start": 1_900_000_000, "end": 1_900_007_200,
        }),
    );
    event(
        "event-market",
        serde_json::json!({
            "title": "Farmers market", "start": 1_899_936_000, "end": 1_899_936_000,
            "all_day": true, "repeat": "weekly",
        }),
    );
}

/// The tasks, with the seeds due at noon UTC: the agenda shows a task on
/// the day it is due where the machine is, which that is on everywhere
/// from UTC-11 to UTC+11.
#[allow(dead_code)] // Used by the calendar fixtures only.
fn seed_agenda_tasks(engine: &meron_core::engine::Engine) {
    seed_tasks(engine);
    engine
        .db
        .lock()
        .unwrap()
        .execute(
            "UPDATE tasks SET due_at = 1899979200 WHERE id = 'task-seeds'",
            [],
        )
        .unwrap();
}

/// Every event in the local calendar, as
/// `[id, title, location, start, end, all day, repeat, dates left out]`
/// (a series' EXDATE lines): what a calendar command changed.
#[allow(dead_code)] // Used by the calendar fixtures only.
fn event_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let db = engine.db.lock().unwrap();
    let mut rows = db
        .prepare(
            "SELECT id, title, location, start_at, end_at, all_day, rrule, ics FROM events
             ORDER BY start_at, id",
        )
        .unwrap();
    let rows: Vec<serde_json::Value> = rows
        .query_map([], |row| {
            Ok(serde_json::json!([
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, bool>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?
                    .lines()
                    .filter(|line| line.starts_with("EXDATE"))
                    .collect::<Vec<_>>(),
            ]))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut state = serde_json::json!(rows);
    stable(&mut state);
    state
}

/// A second feed account, Reading, with a folder of its own; and the garden
/// feed filed under News's Outdoors folder.
#[allow(dead_code)] // Used by the feed fixtures only.
fn seed_feeds(engine: &meron_core::engine::Engine) {
    let db = engine.db.lock().unwrap();
    db.execute(
        "INSERT INTO accounts(id, engine, provider, email, display_name, config, prefs, sort_order)
             VALUES('rss-reading', 'rss', 'rss', 'rss-reading.local', 'Reading', '{}',
                    '{\"feed_folders\":[\"Essays\"]}', 6)",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE accounts SET prefs = '{\"feed_folders\":[\"Outdoors\"]}' WHERE id = 'rss-news'",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE subscriptions SET folder = 'Outdoors', json = '{\"settings\":{\"title_blocklist\":\"sale\"}}'
          WHERE id = 'feed-garden'",
        [],
    )
    .unwrap();
}

/// Each feed as `[id, account, title, folder]`, its settings, how many items
/// each feed account holds, and the folders each keeps: what a feed command
/// changed.
#[allow(dead_code)] // Used by the feed fixtures only.
fn feed_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let db = engine.db.lock().unwrap();
    let query = |sql: &str| -> Vec<serde_json::Value> {
        let mut stmt = db.prepare(sql).unwrap();
        let columns = stmt.column_count();
        stmt.query_map([], |row| {
            (0..columns)
                .map(|i| {
                    Ok(match row.get_ref(i)? {
                        rusqlite::types::ValueRef::Integer(n) => serde_json::json!(n),
                        rusqlite::types::ValueRef::Text(text) => {
                            serde_json::json!(String::from_utf8_lossy(text))
                        }
                        _ => serde_json::Value::Null,
                    })
                })
                .collect::<rusqlite::Result<Vec<_>>>()
                .map(serde_json::Value::Array)
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
    };
    serde_json::json!({
        "feeds": query(
            "SELECT id, account, title, folder, json_extract(json, '$.settings')
               FROM subscriptions ORDER BY id"
        ),
        "items": query(
            "SELECT account, folder, COUNT(*) FROM messages
              WHERE account LIKE 'rss-%' GROUP BY account, folder ORDER BY account, folder"
        ),
        "folders": query(
            "SELECT id, json_extract(prefs, '$.feed_folders') FROM accounts
              WHERE engine = 'rss' ORDER BY id"
        ),
    })
}

/// Beside the seed's folders: Grace's Trash (two messages, one unread),
/// Junk (one unread) and an ordinary `Old` holding `Old/Inner`; the feed
/// account's folder `Gardening`, holding its feed, whose read `item-frost`
/// is starred.
#[allow(dead_code)] // Used by the folder fixtures only.
fn seed_folders(engine: &meron_core::engine::Engine) {
    use meron_core::imap::Folder;
    let db = engine.db.lock().unwrap();
    let grace = "grace@example.org";
    let folder = |name: &str, special_use: Option<&str>| Folder {
        name: name.into(),
        delimiter: Some("/".into()),
        special_use: special_use.map(str::to_string),
        ..Default::default()
    };
    meron_core::store::upsert_folders(
        &db,
        grace,
        &[
            folder("Trash", Some("trash")),
            folder("Junk", Some("junk")),
            folder("Old", None),
            folder("Old/Inner", None),
        ],
    )
    .unwrap();
    let day = 1_767_225_600;
    let mut kept = seed_message(21, "Old seed list", ("Ada Example", "ada@example.com"), day);
    kept.seen = true;
    let dropped = seed_message(22, "Spare pots", ("Ada Example", "ada@example.com"), day);
    meron_core::store::upsert_messages(&db, grace, "Trash", &[kept, dropped]).unwrap();
    let junk = seed_message(
        31,
        "You have won a tractor",
        ("Prize Desk", "prize@spam.example"),
        day,
    );
    meron_core::store::upsert_messages(&db, grace, "Junk", &[junk]).unwrap();
    meron_core::rss::create_feed_folder(&db, "rss-news", "Gardening").unwrap();
    meron_core::rss::set_feed_folder(&db, "rss-news#rss#feed-garden", "Gardening").unwrap();
    // Read, and starred: what the Starred view's unread filter leaves out.
    meron_core::rss::mark_items_starred(
        &db,
        "rss-news#rss#feed-garden",
        &["item-frost".to_string()],
        true,
    )
    .unwrap();
}

/// Settings on Grace for the account settings to change or clear: a sender
/// name, a signature, a wallpaper, a Sent-copy and an invitation-calendar
/// choice, an alias, and muted.
#[allow(dead_code)] // Used by the desktop account-settings fixtures only.
fn seed_account_settings(engine: &meron_core::engine::Engine) {
    engine
        .db
        .lock()
        .unwrap()
        .execute(
            "UPDATE accounts SET sender_name = 'Grace Sample',
                    prefs = json_set(prefs,
                        '$.signature', json('{\"mode\":\"custom\",\"html\":\"<p>G.</p>\"}'),
                        '$.chat_wallpaper', json('{\"kind\":\"preset\",\"presetId\":\"dunes\"}'),
                        '$.save_sent_copy', json('false'),
                        '$.invite_calendar', 'cal-work',
                        '$.aliases', json('[{\"email\":\"grace@old.example\",\"name\":\"\"}]'),
                        '$.muted', json('true'))
              WHERE id = 'grace@example.org'",
            [],
        )
        .unwrap();
}

/// Grace with automatic checking paused.
#[allow(dead_code)] // Used by the pause fixtures only.
fn seed_paused(engine: &meron_core::engine::Engine) {
    meron_core::store::set_account_pref(
        &engine.db.lock().unwrap(),
        "grace@example.org",
        "paused",
        true,
    )
    .unwrap();
}

/// Every account's names, picture, place and settings.
#[allow(dead_code)] // Used by the desktop account-settings fixtures only.
fn account_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let db = engine.db.lock().unwrap();
    let mut stmt = db
        .prepare(
            "SELECT id, display_name, sender_name, avatar_url, sort_order, prefs
               FROM accounts ORDER BY id",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |row| {
            let prefs: String = row.get(5)?;
            Ok(serde_json::json!({
                "id": row.get::<_, String>(0)?,
                "display_name": row.get::<_, String>(1)?,
                "sender_name": row.get::<_, String>(2)?,
                "avatar_url": row.get::<_, String>(3)?,
                "sort_order": row.get::<_, i64>(4)?,
                "prefs": serde_json::from_str::<serde_json::Value>(&prefs)
                    .unwrap_or(serde_json::Value::String(prefs)),
            }))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    serde_json::Value::Array(rows)
}

/// Every account's folders, as `account folder role notify unread/total`
/// (local folders' and feed folders' too): what a folder command changed.
#[allow(dead_code)] // Used by the folder fixtures only.
fn folder_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    fn rows(db: &rusqlite::Connection, accounts: &[&str]) -> Vec<String> {
        let mut out = Vec::new();
        for &account in accounts {
            for folder in meron_core::store::get_folders(db, account).unwrap() {
                let total: i64 = db
                    .query_row(
                        "SELECT COUNT(*) FROM messages WHERE account = ?1 AND folder = ?2",
                        [account, folder.name.as_str()],
                        |row| row.get(0),
                    )
                    .unwrap();
                out.push(format!(
                    "{account} {} {} {} {}/{total}",
                    folder.name,
                    meron_core::store::folder_role(db, account, &folder.name).unwrap(),
                    folder.notify,
                    folder.unread
                ));
            }
        }
        out
    }
    let mut folders = {
        let db = engine.db.lock().unwrap();
        let mut folders = rows(&db, &["ada@example.com", "grace@example.org"]);
        for folder in meron_core::rss::folders(&db, "rss-news").unwrap() {
            folders.push(format!("rss-news {} {}", folder["id"], folder["unread"]));
        }
        folders
    };
    let archive = engine.host.local_archive(engine).unwrap();
    folders.extend(rows(
        &archive.db.lock().unwrap(),
        &[meron_core::store::LOCAL_ACCOUNT_ID],
    ));
    serde_json::json!(folders)
}

/// An SMTP server on this machine that signs anyone in and takes every
/// message, keeping none.
#[allow(dead_code)] // Used by the fixtures that send only.
struct FakeSmtp;

#[allow(dead_code)]
impl FakeSmtp {
    /// The port it serves on, started on first use.
    fn port() -> u16 {
        static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
        *PORT.get_or_init(|| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for socket in listener.incoming().flatten() {
                    std::thread::spawn(move || Self::serve(socket));
                }
            });
            port
        })
    }

    fn serve(socket: std::net::TcpStream) {
        use std::io::{BufRead, BufReader, Write};
        let mut writer = socket.try_clone().unwrap();
        let mut reader = BufReader::new(socket);
        if writer.write_all(b"220 fake ready\r\n").is_err() {
            return;
        }
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let verb = line
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_uppercase();
            let answer: &[u8] = match verb.as_str() {
                "EHLO" => b"250-fake\r\n250 AUTH PLAIN LOGIN\r\n",
                "AUTH" => b"235 welcome\r\n",
                "DATA" => {
                    if writer.write_all(b"354 go on\r\n").is_err() {
                        return;
                    }
                    // The message, to its lone dot.
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        if line.trim_end_matches(['\r', '\n']) == "." {
                            break;
                        }
                    }
                    b"250 taken\r\n"
                }
                "QUIT" => {
                    let _ = writer.write_all(b"221 bye\r\n");
                    return;
                }
                _ => b"250 ok\r\n",
            };
            if writer.write_all(answer).is_err() {
                return;
            }
        }
    }
}

/// Which way a [`FakeTls`] server starts TLS.
#[allow(dead_code)]
#[derive(Clone, Copy)]
enum TlsStart {
    /// At once (IMAPS, SMTPS).
    Implicit,
    /// After an IMAP greeting and `STARTTLS`.
    Imap,
    /// After an SMTP greeting, `EHLO` and `STARTTLS`.
    Smtp,
}

/// A TLS server on this machine with the fixture certificate (for
/// `mail.fixture.test` and 127.0.0.1, self-signed), which shakes hands and
/// hangs up: enough for a certificate probe.
#[allow(dead_code)] // Used by the certificate probe fixtures only.
struct FakeTls;

#[allow(dead_code)]
impl FakeTls {
    const CERT: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/commands/testdata/fake-tls-cert.der"
    ));
    const KEY: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/commands/testdata/fake-tls-key.der"
    ));

    /// The port it serves `start` on, started on first use.
    fn port(start: TlsStart) -> u16 {
        static PORTS: std::sync::OnceLock<[u16; 3]> = std::sync::OnceLock::new();
        let ports = PORTS.get_or_init(|| {
            let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
            let config = rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![rustls::pki_types::CertificateDer::from(Self::CERT.to_vec())],
                    rustls::pki_types::PrivateKeyDer::Pkcs8(Self::KEY.to_vec().into()),
                )
                .unwrap();
            let config = std::sync::Arc::new(config);
            [TlsStart::Implicit, TlsStart::Imap, TlsStart::Smtp].map(|start| {
                let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                let config = config.clone();
                std::thread::spawn(move || {
                    for socket in listener.incoming().flatten() {
                        let config = config.clone();
                        std::thread::spawn(move || Self::serve(socket, start, config));
                    }
                });
                port
            })
        });
        ports[start as usize]
    }

    fn serve(
        mut socket: std::net::TcpStream,
        start: TlsStart,
        config: std::sync::Arc<rustls::ServerConfig>,
    ) {
        use std::io::{Read, Write};
        // One line, read a byte at a time so nothing of the handshake that
        // follows is read with it.
        let line = |socket: &mut std::net::TcpStream| -> Option<String> {
            let mut text = Vec::new();
            let mut byte = [0u8];
            while socket.read(&mut byte).ok()? == 1 {
                text.push(byte[0]);
                if byte[0] == b'\n' {
                    return String::from_utf8(text).ok();
                }
            }
            None
        };
        match start {
            TlsStart::Implicit => {}
            TlsStart::Imap => {
                if socket.write_all(b"* OK fake ready\r\n").is_err() {
                    return;
                }
                let Some(command) = line(&mut socket) else {
                    return;
                };
                let tag = command.split_whitespace().next().unwrap_or("*").to_string();
                if socket
                    .write_all(format!("{tag} OK begin TLS\r\n").as_bytes())
                    .is_err()
                {
                    return;
                }
            }
            TlsStart::Smtp => {
                if socket.write_all(b"220 fake ready\r\n").is_err() || line(&mut socket).is_none() {
                    return;
                }
                if socket.write_all(b"250-fake\r\n250 STARTTLS\r\n").is_err()
                    || line(&mut socket).is_none()
                    || socket.write_all(b"220 go ahead\r\n").is_err()
                {
                    return;
                }
            }
        }
        let Ok(mut tls) = rustls::ServerConnection::new(config) else {
            return;
        };
        while tls.is_handshaking() {
            if tls.complete_io(&mut socket).is_err() {
                return;
            }
        }
    }
}

/// The ports fixtures name the fake servers by, as `(fixture, real)`: a
/// fixture's ports stay the same from run to run.
#[allow(dead_code)]
fn fake_ports() -> [(u64, u16); 4] {
    [
        (64993, FakeTls::port(TlsStart::Implicit)),
        (64143, FakeTls::port(TlsStart::Imap)),
        (64587, FakeTls::port(TlsStart::Smtp)),
        (64025, FakeSmtp::port()),
    ]
}

/// `value` with each `port` that names a fake server by its fixture port
/// pointed at the server (`to_real`), or back (`!to_real`).
#[allow(dead_code)] // Used by the fixtures that reach the fake servers only.
fn swap_fake_ports(value: &mut serde_json::Value, to_real: bool) {
    let ports = fake_ports();
    fn walk(value: &mut serde_json::Value, key: &str, ports: &[(u64, u16)], to_real: bool) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, value) in map.iter_mut() {
                    walk(value, key, ports, to_real);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    walk(item, key, ports, to_real);
                }
            }
            serde_json::Value::Number(number) if key == "port" => {
                let Some(port) = number.as_u64() else {
                    return;
                };
                for &(fixture, real) in ports {
                    if to_real && port == fixture {
                        *value = real.into();
                        return;
                    }
                    if !to_real && port == u64::from(real) {
                        *value = fixture.into();
                        return;
                    }
                }
            }
            _ => {}
        }
    }
    walk(value, "", &ports, to_real);
}

/// Grace's connection settings, signed in: no proxy at all, a pin for
/// each server, an alias without a server of its own (`grace@studio.example`)
/// and one with the fake SMTP server (`grace@old.example`).
#[allow(dead_code)] // Used by the connection-settings fixtures only.
fn seed_connections(engine: &meron_core::engine::Engine) {
    use meron_core::store;
    let grace = "grace@example.org";
    let proxy = meron_core::proxy::ProxyChoice::Direct;
    let (imap_pin, smtp_pin) = ("aa".repeat(32), "bb".repeat(32));
    {
        let db = engine.db.lock().unwrap();
        store::set_account_proxy(&db, grace, &proxy).unwrap();
        store::set_account_cert_pins(&db, grace, Some(&imap_pin), Some(&smtp_pin)).unwrap();
        let alias = |email: &str| store::Alias {
            email: email.into(),
            name: String::new(),
            send_via: String::new(),
            smtp: None,
        };
        store::replace_account_aliases(
            &db,
            grace,
            vec![alias("grace@studio.example"), alias("grace@old.example")],
        )
        .unwrap();
        let smtp = store::AliasSmtp {
            host: "127.0.0.1".into(),
            // The real port: the state maps it back to its fixture port.
            port: FakeSmtp::port(),
            security: "none".into(),
            user: String::new(),
        };
        assert!(store::set_alias_smtp(&db, grace, "grace@old.example", Some(smtp)).unwrap());
    }
    let mut creds = seed_creds(grace, "fictional-password");
    creds.proxy = proxy;
    creds.cert_pin = Some(imap_pin);
    creds.smtp_cert_pin = Some(smtp_pin);
    engine
        .accounts
        .try_lock()
        .unwrap()
        .insert(grace.into(), creds);
}

/// Grace's own SOCKS proxy in place of none, for the proxy settings to
/// change. (Nothing listens there: the alias fixtures connect directly.)
#[allow(dead_code)] // Used by the proxy fixtures only.
fn seed_socks_proxy(engine: &meron_core::engine::Engine) {
    let grace = "grace@example.org";
    let proxy = meron_core::proxy::ProxyChoice::from_json(&serde_json::json!({
        "mode": "socks5", "host": "127.0.0.1", "port": 1080,
    }));
    meron_core::store::set_account_proxy(&engine.db.lock().unwrap(), grace, &proxy).unwrap();
    engine
        .accounts
        .try_lock()
        .unwrap()
        .get_mut(grace)
        .unwrap()
        .proxy = proxy;
}

/// Each mail account's proxy and certificate pins, stored and signed in
/// (`live`), and its aliases: what a connection setting changed.
#[allow(dead_code)] // Used by the connection-settings fixtures only.
fn connection_state(engine: &meron_core::engine::Engine) -> serde_json::Value {
    let live = engine.accounts.try_lock().unwrap();
    let db = engine.db.lock().unwrap();
    let mut stmt = db
        .prepare(
            "SELECT id, json_extract(config, '$.proxy'), json_extract(config, '$.cert_pin'),
                    json_extract(config, '$.smtp_cert_pin'), json_extract(prefs, '$.aliases')
               FROM accounts WHERE engine = 'mail' ORDER BY id",
        )
        .unwrap();
    let json = |text: Option<String>| {
        text.and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .unwrap_or(serde_json::Value::Null)
    };
    let rows = stmt
        .query_map([], |row| {
            let id: String = row.get(0)?;
            let signed_in = live.get(&id).map(|creds| {
                serde_json::json!({
                    "proxy": creds.proxy.to_json(),
                    "cert_pin": creds.cert_pin,
                    "smtp_cert_pin": creds.smtp_cert_pin,
                })
            });
            Ok(serde_json::json!({
                "id": id,
                "proxy": json(row.get(1)?),
                "cert_pin": row.get::<_, Option<String>>(2)?,
                "smtp_cert_pin": row.get::<_, Option<String>>(3)?,
                "aliases": json(row.get(4)?),
                "live": signed_in,
            }))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let mut state = serde_json::Value::Array(rows);
    swap_fake_ports(&mut state, false);
    state
}
