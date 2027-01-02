use std::{
    cell::Cell,
    collections::BTreeSet,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::json;

use super::*;
use crate::{engine::EngineHost, imap, secrets::Secrets, store};

#[derive(Default)]
struct Host {
    reads: AtomicUsize,
    fail_write: AtomicBool,
}

impl EngineHost for Host {
    fn open_db(&self) -> Result<Connection> {
        db()
    }

    fn apply_secret(&self, conn: &Connection, account: &str, creds: &mut imap::Creds) {
        self.load_sync_secret(conn, account)
            .unwrap()
            .apply_to(creds);
    }

    fn load_sync_secret(&self, conn: &Connection, account: &str) -> Result<Secrets> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        Ok(store::load_secret(conn, account)?
            .map(|blob| serde_json::from_str(&blob))
            .transpose()?
            .unwrap_or_default())
    }

    fn store_secret(&self, conn: &Connection, account: &str, secret: &Secrets) -> Result<()> {
        anyhow::ensure!(
            !self.fail_write.swap(false, Ordering::Relaxed),
            "fixture write failed"
        );
        store::upsert_secret(conn, account, &serde_json::to_string(secret)?)?;
        Ok(())
    }
}

fn db() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch("PRAGMA foreign_keys=ON")?;
    store::run_migrations(&conn)?;
    Ok(conn)
}

struct Device {
    conn: std::sync::Mutex<Connection>,
    replica: Replica,
    host: Host,
    choices: Choices,
}

impl Device {
    fn new(id: &str, platform: Platform) -> Result<Self> {
        Ok(Self {
            conn: std::sync::Mutex::new(db()?),
            replica: Replica::new(id, platform)?,
            host: Host::default(),
            choices: Choices::default(),
        })
    }
    fn sync(&mut self, store: &mut impl Store, now: u64) -> Result<Applied> {
        self.replica
            .sync(&self.conn, &self.host, store, &self.choices, now)
    }
    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap()
    }
    fn value(&self, sql: &str) -> String {
        self.db().query_row(sql, [], |row| row.get(0)).unwrap()
    }
    fn assert_no_echo(&self) {
        assert_eq!(
            self.value("SELECT CAST(count(*) AS TEXT) FROM sync_changes"),
            "0"
        );
        assert_eq!(
            self.value("SELECT CAST(applying AS TEXT) FROM sync_state"),
            "0"
        );
    }
}

#[test]
fn joins_into_legacy_mail_feed_and_dav_identities() -> Result<()> {
    let mut a = Device::new("desktop", Platform::Desktop)?;
    let mut b = Device::new("phone", Platform::Mobile)?;
    a.db().execute_batch("
        INSERT INTO accounts(id,email,display_name) VALUES('person@example.test','Person@Example.Test ','Group');
        INSERT INTO accounts(id,engine) VALUES('rss-group','rss');
        INSERT INTO subscriptions(id,account,url,title) VALUES('group-feed','rss-group','https://example.test/feed','Group feed');
        INSERT INTO dav_accounts(id,server_url,username,display_name) VALUES('group-dav','https://DAV.example.test/base/','user','Group DAV');
        INSERT INTO dav_calendars(id,account,url,enabled) VALUES('group-calendar','group-dav','/calendar/',0);
        INSERT INTO carddav_accounts(id,server,username) VALUES('group-card','https://DAV.example.test/contacts/','user');
        INSERT INTO carddav_books(id,account,url,name,enabled) VALUES('group-book','group-card','/book/','Group book',0);
        INSERT INTO task_lists(id,title) VALUES('list','Tasks');
        INSERT INTO tasks(id,list_id,account,title,thread_id)
        VALUES('task','list','person@example.test','Linked','person@example.test#INBOX#t.fixture');
    ")?;
    b.db().execute_batch("
        INSERT INTO accounts(id,email,display_name) VALUES('person_example_test','person@example.test','Local');
        INSERT INTO messages(account,folder,uid,msg_id) VALUES('person_example_test','INBOX',1,'fixture');
        INSERT INTO accounts(id,engine) VALUES('rss-local','rss');
        INSERT INTO subscriptions(id,account,url,title,etag) VALUES('local-feed','rss-local','https://example.test/feed#old','Local feed','stale');
        INSERT INTO messages(account,folder,uid,msg_id) VALUES('rss-local','local-feed',1,'old-feed-item');
        INSERT INTO dav_accounts(id,server_url,username,display_name) VALUES('local-dav','https://dav.example.test:443/base','user','Local DAV');
        INSERT INTO dav_calendars(id,account,url) VALUES('local-calendar','local-dav','/calendar/');
        INSERT INTO carddav_accounts(id,server,username) VALUES('local-card','https://dav.example.test/contacts','user');
        INSERT INTO carddav_books(id,account,url,name) VALUES('local-book','local-card','/book/','Local book');
    ")?;
    let mut log = MemoryStore::default();
    a.sync(&mut log, 1)?;
    let applied = b.sync(&mut log, 2)?;
    assert!(
        applied
            .feeds_refetched
            .contains("https://example.test/feed")
    );
    assert_eq!(
        b.value("SELECT id||':'||display_name FROM accounts WHERE engine='mail'"),
        "person_example_test:Group"
    );
    assert_eq!(
        b.value("SELECT account FROM tasks WHERE id='task'"),
        "person_example_test"
    );
    assert_eq!(
        b.value("SELECT thread_id FROM tasks WHERE id='task'"),
        "person_example_test#INBOX#t.fixture"
    );
    assert_eq!(b.value("SELECT msg_id FROM messages"), "fixture");
    assert_eq!(
        b.value("SELECT id||':'||account||':'||title||':'||etag FROM subscriptions"),
        "local-feed:rss-group:Group feed:"
    );
    assert_eq!(
        b.value("SELECT id||':'||display_name FROM dav_accounts"),
        "local-dav:Group DAV"
    );
    assert_eq!(
        b.value("SELECT id||':'||enabled FROM dav_calendars"),
        "local-calendar:0"
    );
    assert_eq!(
        b.value("SELECT id||':'||enabled FROM carddav_books"),
        "local-book:0"
    );
    b.assert_no_echo();

    a.db().execute(
        "UPDATE accounts SET display_name='Changed' WHERE id='person@example.test'",
        [],
    )?;
    a.sync(&mut log, 3)?;
    b.sync(&mut log, 4)?;
    assert_eq!(
        b.value("SELECT display_name FROM accounts WHERE id='person_example_test'"),
        "Changed"
    );
    b.assert_no_echo();

    store::delete_account(&a.db(), "person@example.test")?;
    a.sync(&mut log, 5)?;
    b.sync(&mut log, 6)?;
    assert_eq!(
        b.value("SELECT CAST(count(*) AS TEXT) FROM accounts WHERE engine='mail'"),
        "0"
    );
    b.assert_no_echo();
    Ok(())
}

#[test]
fn a_subscription_turned_off_elsewhere_takes_its_events_along() -> Result<()> {
    let mut a = Device::new("desktop", Platform::Desktop)?;
    let mut b = Device::new("phone", Platform::Mobile)?;
    a.db().execute_batch(
        "INSERT INTO dav_accounts(id,server_url) VALUES('town','webcals://cal.example.test/town.ics');
         INSERT INTO dav_calendars(id,account,url) VALUES('fairs','town','webcals://cal.example.test/town.ics');",
    )?;
    let mut log = MemoryStore::default();
    a.sync(&mut log, 1)?;
    b.sync(&mut log, 2)?;
    b.db().execute(
        "INSERT INTO events(id,title,start_at,end_at,calendar) SELECT 'fair','Fair',100,200,id FROM dav_calendars",
        [],
    )?;
    let events = "SELECT CAST(count(*) AS TEXT) FROM events";
    b.sync(&mut log, 3)?;
    assert_eq!(b.value(events), "1");
    crate::caldav::store::set_enabled(&a.db(), "fairs", false)?;
    a.sync(&mut log, 4)?;
    b.sync(&mut log, 5)?;
    assert_eq!(
        b.value("SELECT CAST(enabled AS TEXT) FROM dav_calendars"),
        "0"
    );
    assert_eq!(b.value(events), "0");
    b.assert_no_echo();

    // Back on: read again at once, however recent the last look at it.
    let due = |device: &Device| -> Result<bool> {
        let account = crate::caldav::store::accounts(&device.db())?.remove(0);
        Ok(account.feed_due(store::now_unix()))
    };
    let id = b.value("SELECT id FROM dav_accounts");
    crate::caldav::store::record_sync(&b.db(), &id, "")?;
    assert!(!due(&b)?);
    crate::caldav::store::set_enabled(&a.db(), "fairs", true)?;
    a.sync(&mut log, 6)?;
    b.sync(&mut log, 7)?;
    assert!(due(&b)?);
    b.assert_no_echo();
    Ok(())
}

#[test]
fn a_calendar_account_edited_elsewhere_leaves_unsent_edits_here() -> Result<()> {
    let mut a = Device::new("desktop", Platform::Desktop)?;
    let mut b = Device::new("phone", Platform::Mobile)?;
    a.db().execute_batch(
        "INSERT INTO dav_accounts(id,server_url,username) VALUES('dav','https://old.example.test','ada');
         INSERT INTO dav_calendars(id,account,url) VALUES('work','dav','https://old.example.test/ada/work/');",
    )?;
    let mut log = MemoryStore::default();
    a.sync(&mut log, 1)?;
    b.sync(&mut log, 2)?;
    b.db().execute_batch(
        "INSERT INTO events(id,title,start_at,end_at,calendar) SELECT 'sent','Sent',100,200,id FROM dav_calendars;
         INSERT INTO events(id,title,start_at,end_at,calendar) SELECT 'edited','Edited',100,200,id FROM dav_calendars;
         INSERT INTO dav_objects(calendar,url,local_id,state) SELECT id,url||'sent.ics','sent','' FROM dav_calendars;
         INSERT INTO dav_objects(calendar,url,local_id,state) SELECT id,url||'edited.ics','edited','changed' FROM dav_calendars;",
    )?;
    // Made on this device, known to the other, then moved to the calendar.
    b.db().execute(
        "INSERT INTO events(id,title,start_at,end_at,calendar) VALUES('moved','Moved',100,200,'')",
        [],
    )?;
    b.sync(&mut log, 3)?;
    b.db().execute_batch(
        "UPDATE events SET calendar=(SELECT id FROM dav_calendars) WHERE id='moved';
         INSERT INTO dav_objects(calendar,url,local_id,state) SELECT id,url||'moved.ics','moved','created' FROM dav_calendars;",
    )?;
    b.sync(&mut log, 3)?;
    a.sync(&mut log, 3)?;
    assert_eq!(a.value("SELECT CAST(count(*) AS TEXT) FROM events"), "0");
    a.db().execute_batch(
        "UPDATE dav_accounts SET server_url='https://new.example.test';
         UPDATE dav_calendars SET url='https://new.example.test/ada/work/';",
    )?;
    a.sync(&mut log, 3)?;
    b.sync(&mut log, 4)?;
    assert_eq!(
        b.value("SELECT group_concat(server_url) FROM dav_accounts"),
        "https://new.example.test/"
    );
    assert_eq!(
        b.value("SELECT group_concat(url) FROM dav_calendars"),
        "https://new.example.test/ada/work/"
    );
    let kept =
        "SELECT group_concat(title||':'||calendar) FROM (SELECT * FROM events ORDER BY title)";
    assert_eq!(b.value(kept), "Edited:,Moved:");
    b.assert_no_echo();
    // On this device now, so the others have it too.
    a.sync(&mut log, 5)?;
    assert_eq!(a.value(kept), "Edited:,Moved:");
    b.sync(&mut log, 6)?;
    assert_eq!(b.value(kept), "Edited:,Moved:");
    Ok(())
}

#[test]
fn rules_merge_by_id_and_forwarding_follows_the_elected_device() -> Result<()> {
    let mut a = Device::new("desktop", Platform::Desktop)?;
    let mut b = Device::new("phone", Platform::Mobile)?;
    let mut log = MemoryStore::default();
    assert!(can_forward(&b.db())?);
    a.sync(&mut log, 1)?;
    b.sync(&mut log, 2)?;
    let rule = |id: &str| store::Rule {
        id: id.into(),
        mark_read: true,
        accounts: vec!["unavailable@example.test".into()],
        forward_to: "recipient@example.test".into(),
        ..Default::default()
    };
    store::set_rules(&a.db(), vec![rule("left")])?;
    store::set_rules(&b.db(), vec![rule("right")])?;
    b.sync(&mut log, 3)?;
    a.sync(&mut log, 4)?;
    b.sync(&mut log, 5)?;
    for device in [&a, &b] {
        let rules = store::rules(&device.db())?;
        assert_eq!(
            rules
                .iter()
                .map(|rule| rule.id.as_str())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["left", "right"])
        );
        assert!(
            rules
                .iter()
                .all(|rule| rule.accounts == ["unavailable@example.test"])
        );
        device.assert_no_echo();
    }
    assert!(can_forward(&a.db())?);
    assert!(!can_forward(&b.db())?);
    store::setting_set(&a.db(), "forwarding_device", &json!("phone"))?;
    b.choices.settings = false;
    a.sync(&mut log, 6)?;
    b.sync(&mut log, 7)?;
    assert!(!can_forward(&a.db())?);
    assert!(can_forward(&b.db())?);
    Ok(())
}

#[test]
fn cross_platform_settings_convert_and_local_settings_stay_local() -> Result<()> {
    let mut a = Device::new("desktop", Platform::Desktop)?;
    let mut b = Device::new("phone", Platform::Mobile)?;
    a.choices.appearance = true;
    b.choices.appearance = true;
    let mut log = MemoryStore::default();
    let source = json!({"appearance":"light","bgApp":"#eeeeee","surface":"#ffffff","sideNav":"#121a16","accent":"#0e7a58","text":"#1b211e"});
    for (key, value) in [
        ("tasks_enabled", json!(true)),
        ("language", json!("zh_Hans")),
        ("mark_as_read_after", json!(3)),
        ("theme_id", json!("mist")),
        ("light_theme_id", json!("paper")),
        ("conversation_toolbar", json!(["archive", "star"])),
        (
            "custom_themes",
            json!([{"id":"custom-fixture","name":"Fixture","source":source}]),
        ),
        (
            "kanban_boards",
            json!([{"id":"board","name":"Fixture","columns":[]}]),
        ),
        ("thread_preview_line", json!(true)),
        ("font_scale", json!(120)),
        ("session_folder", json!("INBOX")),
    ] {
        store::setting_set(&a.db(), key, &value)?;
    }
    a.sync(&mut log, 1)?;
    b.sync(&mut log, 2)?;
    let values = |device: &Device, keys: &[&str]| {
        store::settings_get(
            &device.db(),
            &keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>(),
        )
        .unwrap()
    };
    let p = values(
        &b,
        &[
            "mobile.app.tasks_enabled_v1",
            "mobile.app.app_language_v1",
            "mobile.app.mark_as_read_after_v1",
            "mobile.app.appearance_mode_v1",
            "mobile.app.light_theme_v1",
            "mobile.app.conversation_toolbar_v1",
            "mobile.app.custom_themes_v1",
            "mobile.kanban.kanban_boards_v1",
            "mobile.app.thread_preview_line_v1",
            "font_scale",
            "session_folder",
        ],
    );
    assert_eq!(p["mobile.app.tasks_enabled_v1"], json!(true));
    assert_eq!(p["mobile.app.app_language_v1"], json!("zh-Hans"));
    assert_eq!(p["mobile.app.mark_as_read_after_v1"], json!(3));
    assert_eq!(p["mobile.app.appearance_mode_v1"], json!("mist"));
    assert_eq!(p["mobile.app.light_theme_v1"], json!("paper"));
    assert_eq!(
        p["mobile.app.conversation_toolbar_v1"],
        json!("archive,star")
    );
    assert!(
        p["mobile.app.custom_themes_v1"]
            .as_str()
            .unwrap()
            .contains("light,#eeeeee,#ffffff")
    );
    assert!(
        p["mobile.kanban.kanban_boards_v1"]
            .as_str()
            .unwrap()
            .contains("board")
    );
    assert_eq!(p["mobile.app.thread_preview_line_v1"], json!(true));
    assert!(p.get("font_scale").is_none() && p.get("session_folder").is_none());
    b.assert_no_echo();
    store::setting_set(
        &b.db(),
        "mobile.app.conversation_toolbar_v1",
        &json!("delete,tasks"),
    )?;
    store::setting_set(&b.db(), "mobile.app.app_language_v1", &json!("zh-Hant"))?;
    store::setting_set(&b.db(), "mobile.app.thread_preview_line_v1", &json!(false))?;
    store::setting_set(&b.db(), "mobile.app.mark_as_read_after_v1", &json!(-1))?;
    b.sync(&mut log, 3)?;
    a.sync(&mut log, 4)?;
    assert_eq!(
        values(
            &a,
            &[
                "conversation_toolbar",
                "language",
                "thread_preview_line",
                "mark_as_read_after"
            ]
        ),
        json!({"conversation_toolbar":["delete","tasks"],"language":"zh_Hant","thread_preview_line":false,"mark_as_read_after":-1})
    );
    a.assert_no_echo();
    Ok(())
}

#[test]
fn passwords_wait_for_the_filter_and_failed_post_commit_writes_retry_without_echo() -> Result<()> {
    let mut a = Device::new("desktop", Platform::Desktop)?;
    let mut b = Device::new("phone", Platform::Mobile)?;
    let mut log = MemoryStore::default();
    a.db().execute_batch("
        INSERT INTO accounts(id,email,config) VALUES('local','user@example.test',
          '{\"host\":\"example.test\",\"oauth_client_secret\":\"fixture-client\",\"proxy\":{\"mode\":\"socks5\",\"host\":\"example.test\",\"port\":1080,\"password\":\"fixture-proxy\"}}');
        INSERT INTO accounts(id,email,config) VALUES('oauth','oauth@example.test','{\"auth_type\":\"google_oauth\"}');
        INSERT INTO account_secrets VALUES('local','{\"password\":\"fixture-password\",\"access_token\":\"fixture-token\"}');
        INSERT INTO account_secrets VALUES('oauth','{\"password\":\"fixture-oauth-password\",\"refresh_token\":\"fixture-refresh\"}');
    ")?;
    a.sync(&mut log, 1)?;
    b.sync(&mut log, 2)?;
    assert_eq!(a.host.reads.load(Ordering::Relaxed), 0);
    assert!(
        b.value("SELECT config FROM accounts WHERE id='user@example.test'")
            .find("fixture-")
            .is_none()
    );
    a.choices.passwords = true;
    a.sync(&mut log, 3)?;
    b.choices.passwords = true;
    b.host.fail_write.store(true, Ordering::Relaxed);
    assert!(b.sync(&mut log, 4).is_err());
    assert_eq!(
        b.value("SELECT CAST(count(*) AS TEXT) FROM pending_secret_writes"),
        "1"
    );
    assert_eq!(b.value("SELECT CAST(count(*) AS TEXT) FROM pending_secret_writes WHERE sealed_value IS NOT NULL"), "0");
    // The checkpoint and retry marker also work across a restarted session.
    b.replica = Replica::new("phone", Platform::Mobile)?;
    b.sync(&mut log, 5)?;
    assert_eq!(b.value("SELECT json_extract(blob,'$.password') FROM account_secrets WHERE account_id='user@example.test'"), "fixture-password");
    assert_eq!(b.value("SELECT CAST(json_type(config,'$.proxy') IS NULL AS TEXT) FROM accounts WHERE id='user@example.test'"), "1");
    assert_eq!(
        b.value("SELECT CAST(count(*) AS TEXT) FROM pending_secret_writes"),
        "0"
    );
    assert_eq!(b.value("SELECT CAST(count(*) AS TEXT) FROM sync_records WHERE kind='account_secret' AND payload IS NOT NULL"), "0");
    for path in log.list("devices/")? {
        let content = String::from_utf8(log.get(&path)?.unwrap())?;
        assert!(
            !content.contains("fixture-token")
                && !content.contains("fixture-refresh")
                && !content.contains("fixture-oauth-password")
                && !content.contains("fixture-client")
                && !content.contains("fixture-proxy")
        );
    }
    b.assert_no_echo();
    Ok(())
}

#[test]
fn proxy_settings_stay_on_each_device() -> Result<()> {
    let mut a = Device::new("desktop", Platform::Desktop)?;
    let mut b = Device::new("phone", Platform::Mobile)?;
    a.choices.passwords = true;
    b.choices.passwords = true;
    let mut log = MemoryStore::default();
    let proxy = |device: &Device| {
        device.value(
            "SELECT COALESCE(json_extract(config,'$.proxy.mode'),'') FROM accounts WHERE email='user@example.test'",
        )
    };
    let global = |device: &Device| {
        device.value("SELECT COALESCE((SELECT json_extract(value,'$.host') FROM settings WHERE key='proxy'),'')")
    };
    a.db().execute_batch("
        INSERT INTO accounts(id,email,config) VALUES('local','user@example.test',
          '{\"host\":\"example.test\",\"proxy\":{\"mode\":\"socks5\",\"host\":\"proxy.example.test\",\"port\":1080,\"password\":\"fixture-proxy\"}}');
        INSERT INTO account_secrets VALUES('local','{\"password\":\"fixture-password\"}');
    ")?;
    store::setting_set(
        &a.db(),
        "proxy",
        &json!({"mode":"http","host":"desktop.example.test","port":3128,"password":"fixture-global"}),
    )?;
    a.sync(&mut log, 1)?;
    b.sync(&mut log, 2)?;
    assert_eq!(proxy(&b), "");
    assert_eq!(global(&b), "");

    // Each device chooses its own proxy, and later account edits keep it.
    b.db().execute(
        "UPDATE accounts SET config=json_set(config,'$.proxy',json('{\"mode\":\"direct\"}'))",
        [],
    )?;
    store::setting_set(
        &b.db(),
        "proxy",
        &json!({"mode":"socks5","host":"phone.example.test","port":1080}),
    )?;
    b.sync(&mut log, 3)?;
    a.db()
        .execute("UPDATE accounts SET display_name='Renamed'", [])?;
    a.sync(&mut log, 4)?;
    b.sync(&mut log, 5)?;
    assert_eq!(b.value("SELECT display_name FROM accounts"), "Renamed");
    assert_eq!(proxy(&a), "socks5");
    assert_eq!(proxy(&b), "direct");
    assert_eq!(global(&a), "desktop.example.test");
    assert_eq!(global(&b), "phone.example.test");

    // Records from a device that still syncs proxies are ignored.
    let old = |kind, id: &str, account: Option<&str>, payload| Record {
        kind,
        id: id.into(),
        account: account.map(Into::into),
        hlc: Hlc {
            wall_ms: 10,
            counter: 0,
            device_id: "old".into(),
        },
        deleted: false,
        payload: Some(payload),
    };
    log::write(
        &mut log,
        "old",
        0,
        vec![
            old(
                Kind::Setting,
                "proxy",
                None,
                json!({"mode":"http","host":"old.example.test","port":8080}),
            ),
            old(
                Kind::AccountSecret,
                &project::pair("proxy", "user@example.test"),
                Some("user@example.test"),
                json!("fixture-old"),
            ),
        ],
    )?;
    a.sync(&mut log, 6)?;
    b.sync(&mut log, 7)?;
    assert_eq!(global(&a), "desktop.example.test");
    assert_eq!(global(&b), "phone.example.test");
    assert_eq!(
        a.value("SELECT json_extract(config,'$.proxy.password') FROM accounts"),
        "fixture-proxy"
    );

    for path in log.list("devices/")? {
        let content = String::from_utf8(log.get(&path)?.unwrap())?;
        assert!(
            !content.contains("desktop.example.test") && !content.contains("phone.example.test")
        );
        assert!(!content.contains("fixture-proxy") && !content.contains("fixture-global"));
    }
    a.assert_no_echo();
    b.assert_no_echo();
    Ok(())
}

#[test]
fn a_proxy_edit_after_upgrading_does_not_republish_the_account() -> Result<()> {
    let mut a = Device::new("desktop", Platform::Desktop)?;
    let mut log = MemoryStore::default();
    a.db().execute(
        "INSERT INTO accounts(id,email,display_name) VALUES('local','user@example.test','Fixture')",
        [],
    )?;
    a.sync(&mut log, 1)?;
    // Recreate what an older version left behind: the account record and the
    // projection digest both included the proxy.
    {
        let conn = a.db();
        let raw: Vec<u8> = conn.query_row(
            "SELECT payload FROM sync_records WHERE kind='account'",
            [],
            |r| r.get(0),
        )?;
        let mut payload: serde_json::Value = serde_json::from_slice(&raw)?;
        payload["config"]["proxy"] = json!({"mode":"global"});
        conn.execute(
            "UPDATE sync_records SET payload=?1 WHERE kind='account'",
            [serde_json::to_vec(&payload)?],
        )?;
        let key = "sync.checkpoint.desktop";
        let raw: String =
            conn.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))?;
        let mut checkpoint: serde_json::Value = serde_json::from_str(&raw)?;
        for entry in checkpoint["projection"]["accounts"].as_array_mut().unwrap() {
            entry["digest"] = json!([0]);
        }
        conn.execute(
            "UPDATE meta SET value=?2 WHERE key=?1",
            (key, checkpoint.to_string()),
        )?;
    }
    a.replica = Replica::new("desktop", Platform::Desktop)?;
    let before = a.value("SELECT CAST(wall_ms AS TEXT) FROM sync_records WHERE kind='account'");
    a.db().execute(
        "UPDATE accounts SET config=json_set(config,'$.proxy',json('{\"mode\":\"direct\"}'))",
        [],
    )?;
    a.sync(&mut log, 2)?;
    assert_eq!(
        a.value("SELECT CAST(wall_ms AS TEXT) FROM sync_records WHERE kind='account'"),
        before
    );
    a.assert_no_echo();
    Ok(())
}

#[test]
fn narrowing_leaves_local_data_and_widening_keeps_a_newer_offline_edit() -> Result<()> {
    let mut a = Device::new("a", Platform::Desktop)?;
    let mut b = Device::new("b", Platform::Desktop)?;
    let mut log = MemoryStore::default();
    a.db().execute(
        "INSERT INTO accounts(id,email,display_name) VALUES('a','mail@example.test','Original')",
        [],
    )?;
    a.sync(&mut log, 1)?;
    b.sync(&mut log, 2)?;
    b.choices.scope = Scope {
        all: false,
        accounts: BTreeSet::new(),
    };
    b.sync(&mut log, 3)?;
    assert_eq!(b.value("SELECT display_name FROM accounts"), "Original");
    a.db()
        .execute("UPDATE accounts SET display_name='Remote'", [])?;
    a.sync(&mut log, 4)?;
    b.sync(&mut log, 5)?;
    b.db()
        .execute("UPDATE accounts SET display_name='Offline'", [])?;
    b.sync(&mut log, 6)?;
    b.replica = Replica::new("b", Platform::Desktop)?;
    b.sync(&mut log, 7)?;
    assert_eq!(a.value("SELECT display_name FROM accounts"), "Remote");
    b.choices.scope.accounts.insert("mail@example.test".into());
    b.sync(&mut log, 8)?;
    a.sync(&mut log, 9)?;
    assert_eq!(a.value("SELECT display_name FROM accounts"), "Offline");
    assert_eq!(b.value("SELECT display_name FROM accounts"), "Offline");
    b.assert_no_echo();
    Ok(())
}

struct Prng(u64);
impl Prng {
    fn next(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

// Different calls see different arrival orders and gaps. Writers still see
// their own files, as they would on a local disk with a folder sync tool.
#[derive(Default)]
struct Staggered {
    contents: MemoryStore,
    reader: String,
    mask: Cell<usize>,
}
impl Store for Staggered {
    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let mut paths = self.contents.list(prefix)?;
        let mask = self.mask.get();
        if mask % 2 == 0 {
            paths.reverse();
        }
        if mask > 1 {
            let own = format!("devices/{}/", self.reader);
            paths = paths
                .into_iter()
                .enumerate()
                .filter(|(i, path)| path.starts_with(&own) || (i + mask) % 4 != 0)
                .map(|(_, path)| path)
                .collect();
        }
        Ok(paths)
    }
    fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
        self.contents.get(path)
    }
    fn put(&mut self, path: &str, bytes: Vec<u8>) -> Result<()> {
        self.contents.put(path, bytes)
    }
    fn delete(&mut self, path: &str) -> Result<()> {
        self.contents.delete(path)
    }
}

#[test]
fn randomized_replicas_converge_through_compaction_and_late_joins() -> Result<()> {
    for seed in 1..=8 {
        let mut rng = Prng(seed);
        let mut log = Staggered::default();
        let mut devices = ["first", "second", "third"]
            .into_iter()
            .map(|id| Device::new(id, Platform::Desktop))
            .collect::<Result<Vec<_>>>()?;
        for device in &mut devices {
            log.reader = device.replica.device_id().into();
            device.sync(&mut log, 1)?;
        }
        devices[0].db().execute_batch(
            "
            INSERT INTO task_lists(id,title) VALUES('list','Tasks');
            INSERT INTO tasks(id,list_id,title) VALUES('known-deleted','list','Old');
            INSERT INTO accounts(id,email) VALUES('legacy','mail@example.test');
        ",
        )?;
        log.reader = "first".into();
        devices[0].sync(&mut log, 2)?;
        devices[0]
            .db()
            .execute("DELETE FROM tasks WHERE id='known-deleted'", [])?;
        devices[0].sync(&mut log, 3)?;
        devices[0].replica.compact(&mut log.contents)?;
        let mut deleted = BTreeSet::new();
        for now in 10..100 {
            if now == 42 {
                let mut new = Device::new("late", Platform::Mobile)?;
                new.db().execute_batch("
                    INSERT INTO task_lists(id,title) VALUES('list','Local');
                    INSERT INTO tasks(id,list_id,title) VALUES('known-deleted','list','Stale'),('new-local','list','Only here');
                    INSERT INTO accounts(id,email,display_name) VALUES('legacy-late','mail@example.test','Stale');
                ")?;
                log.reader = "late".into();
                log.mask.set(0);
                new.sync(&mut log, now)?;
                assert_eq!(
                    new.value("SELECT CAST(count(*) AS TEXT) FROM tasks WHERE id='known-deleted'"),
                    "0"
                );
                devices.push(new);
            }
            let index = rng.next(devices.len());
            let device = &mut devices[index];
            log.reader = device.replica.device_id().into();
            log.mask.set(rng.next(9));
            let item = rng.next(12);
            let id = format!("task-{item}");
            match rng.next(10) {
                0..=2 if !deleted.contains(&item) => {
                    device.db().execute(
                        "INSERT INTO tasks(id,list_id,title) VALUES(?1,'list',?2)
                        ON CONFLICT(id) DO UPDATE SET title=excluded.title",
                        params![id, format!("edit-{now}")],
                    )?;
                }
                3 => {
                    if device
                        .db()
                        .execute("DELETE FROM tasks WHERE id=?1", [&id])?
                        > 0
                    {
                        deleted.insert(item);
                    }
                }
                4 => device.choices.tasks = !device.choices.tasks,
                5 => {
                    let selected = rng.next(2) == 0;
                    device.choices.scope = Scope {
                        all: false,
                        accounts: if selected {
                            BTreeSet::from(["mail@example.test".into()])
                        } else {
                            BTreeSet::new()
                        },
                    };
                }
                6 => device.choices.scope = Scope::default(),
                7 => device.replica.compact(&mut log.contents)?,
                8 => {
                    device.db().execute(
                        "UPDATE accounts SET display_name=?1 WHERE email='mail@example.test'",
                        [format!("name-{now}")],
                    )?;
                }
                _ => {}
            }
            if rng.next(3) != 0 {
                device.sync(&mut log, now)?;
            }
        }
        log.mask.set(0);
        for now in 100..104 {
            for device in devices.iter_mut().rev() {
                device.choices = Choices::default();
                log.reader = device.replica.device_id().into();
                device.sync(&mut log, now)?;
                device.replica.compact(&mut log.contents)?;
            }
        }
        let snapshot = |dev: &Device| {
            dev.value("SELECT COALESCE(group_concat(id||':'||title,'|'),'') FROM (SELECT id,title FROM tasks ORDER BY id)")
        };
        let want = snapshot(&devices[0]);
        let name =
            devices[0].value("SELECT display_name FROM accounts WHERE email='mail@example.test'");
        for replica in &devices {
            assert_eq!(
                snapshot(replica),
                want,
                "seed {seed}, device {}",
                replica.replica.device_id()
            );
            assert_eq!(
                replica.value("SELECT display_name FROM accounts WHERE email='mail@example.test'"),
                name,
                "seed {seed}"
            );
            assert!(!snapshot(replica).contains("known-deleted"));
            for item in &deleted {
                assert!(
                    !snapshot(replica).contains(&format!("task-{item}:")),
                    "seed {seed}, task {item} resurrected"
                );
            }
            replica.assert_no_echo();
        }
    }
    Ok(())
}

#[test]
fn peer_key_union_keeps_an_older_revocation_and_verification_is_lww() -> Result<()> {
    use crate::openpgp::keys;
    use pgp::{
        crypto::hash::HashAlgorithm,
        packet::{SignatureConfig, SignatureType, Subpacket, SubpacketData},
        types::{KeyDetails, Password, Timestamp},
    };
    let secret = keys::generate(&["peer@example.test".into(), "alias@example.test".into()])?;
    let public = secret.to_public_key();
    let fingerprint = keys::fingerprint_hex(&public.primary_key);
    let mut revoked = public.clone();
    let mut sig = SignatureConfig::v4(
        SignatureType::KeyRevocation,
        secret.primary_key.algorithm(),
        HashAlgorithm::Sha256,
    );
    sig.hashed_subpackets = vec![
        Subpacket::critical(SubpacketData::SignatureCreationTime(Timestamp::now()))?,
        Subpacket::regular(SubpacketData::IssuerFingerprint(
            secret.primary_key.fingerprint(),
        ))?,
    ];
    revoked.details.revocation_signatures.push(sig.sign_key(
        &secret.primary_key,
        &Password::empty(),
        &public.primary_key,
    )?);

    let mut a = Device::new("a", Platform::Mobile)?;
    let mut b = Device::new("b", Platform::Mobile)?;
    let mut c = Device::new("c", Platform::Mobile)?;
    let mut log = MemoryStore::default();
    a.sync(&mut log, 1)?;
    b.sync(&mut log, 1)?;
    for (device, key, verified) in [(&mut a, revoked, 1), (&mut b, public, 0)] {
        device.db().execute(
            "INSERT INTO openpgp_peer_keys VALUES('peer@example.test',?1,?2,'imported',?3,1,1)",
            params![fingerprint, keys::binary_public(&key)?, verified],
        )?;
    }
    let mut staged = MemoryStore::default();
    b.sync(&mut staged, 3)?;
    a.sync(&mut log, 2)?;
    for path in staged.list("devices/b/seg-")? {
        log.put(&path, staged.get(&path)?.unwrap())?;
    }
    c.sync(&mut log, 4)?;
    a.sync(&mut log, 5)?;
    b.sync(&mut log, 6)?;
    for device in [&a, &b, &c] {
        let (bytes, verified): (Vec<u8>, bool) = device.db().query_row(
            "SELECT public_key,verified FROM openpgp_peer_keys",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(
            keys::check_with(&keys::parse_public(&bytes)?, keys::now(), &|_| None),
            Some(keys::Unusable::Revoked)
        );
        assert!(!verified);
        device.assert_no_echo();
    }
    Ok(())
}

#[test]
fn account_directory_exposes_selection_and_scope_is_device_local() -> Result<()> {
    let mut a = Device::new("a", Platform::Mobile)?;
    let mut b = Device::new("b", Platform::Mobile)?;
    let mut log = MemoryStore::default();
    a.db().execute(
        "INSERT INTO accounts(id,email) VALUES('local-id','person@example.test')",
        [],
    )?;
    a.sync(&mut log, 1)?;
    store::setting_set(&b.db(), "sync_scope", &json!({"all":false,"accounts":[]}))?;
    b.sync(&mut log, 2)?;
    assert_eq!(b.value("SELECT CAST(count(*) AS TEXT) FROM accounts"), "0");
    let directory = read_directories(&log)?;
    assert_eq!(directory[0].accounts[0].id, "person@example.test");
    assert!(!directory[1].choices.scope.all);
    store::setting_set(
        &b.db(),
        "sync_scope",
        &json!({"all":false,"accounts":[directory[0].accounts[0].id]}),
    )?;
    b.sync(&mut log, 3)?;
    assert_eq!(b.value("SELECT email FROM accounts"), "person@example.test");
    b.assert_no_echo();
    Ok(())
}

#[tokio::test]
async fn engine_refreshes_accounts_and_emits_sync_applied_after_password_writes() -> Result<()> {
    use std::sync::{Arc, Mutex};

    let mut sender = Device::new("desktop", Platform::Desktop)?;
    sender.choices.passwords = true;
    sender.db().execute_batch("
        INSERT INTO accounts(id,email,config) VALUES('local','user@example.test','{\"host\":\"mail.example.test\"}');
        INSERT INTO account_secrets VALUES('local','{\"password\":\"fixture\"}');
    ")?;
    let mut log = MemoryStore::default();
    sender.sync(&mut log, 1)?;

    let engine = crate::engine::Engine::new(Box::new(Host::default()))?;
    let events = Arc::new(Mutex::new(Vec::new()));
    let received = Arc::clone(&events);
    assert!(
        engine
            .sync_applied
            .set(Arc::new(move |event| received
                .lock()
                .unwrap()
                .push(event.clone())))
            .is_ok()
    );
    let mut replica = Replica::new("phone", Platform::Mobile)?;
    engine
        .sync_device(&mut replica, &mut log, &sender.choices, 2)
        .await?;
    assert!(
        engine
            .accounts
            .lock()
            .await
            .contains_key("user@example.test")
    );
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert!(events[0].kinds.contains(&Kind::AccountSecret));
    assert!(events[0].accounts.contains("user@example.test"));
    Ok(())
}

#[test]
fn own_keys_are_opt_in_and_an_edit_while_off_beats_the_old_key() -> Result<()> {
    use crate::openpgp::keys;

    let mut a = Device::new("a", Platform::Desktop)?;
    let mut b = Device::new("b", Platform::Mobile)?;
    let mut c = Device::new("c", Platform::Mobile)?;
    let key = keys::generate(&["owner@example.test".into()])?;
    let fingerprint = keys::fingerprint_hex(&key.primary_key);
    let bytes = keys::binary_secret(&key)?;
    for device in [&a, &c] {
        device.db().execute(
            "INSERT INTO accounts(id,email) VALUES('legacy','owner@example.test')",
            [],
        )?;
        device.db().execute(
            "INSERT INTO openpgp_own_keys VALUES(?1,'legacy',?2,1,1,0)",
            params![fingerprint, bytes.as_slice()],
        )?;
    }
    let mut log = MemoryStore::default();
    a.sync(&mut log, 1)?;
    b.sync(&mut log, 2)?;
    c.sync(&mut log, 3)?;
    assert_eq!(
        b.value("SELECT CAST(count(*) AS TEXT) FROM openpgp_own_keys"),
        "0"
    );
    assert_eq!(
        a.value("SELECT CAST(count(*) AS TEXT) FROM sync_records WHERE kind='pgp_own'"),
        "0"
    );

    a.choices.pgp_own = true;
    a.sync(&mut log, 4)?;
    b.choices.pgp_own = true;
    b.sync(&mut log, 5)?;
    assert_eq!(
        b.value("SELECT account_id FROM openpgp_own_keys"),
        "owner@example.test"
    );
    assert_eq!(b.value("SELECT CAST(count(*) AS TEXT) FROM sync_records WHERE kind='pgp_own' AND payload IS NOT NULL"), "0");
    b.assert_no_echo();

    c.db().execute("DELETE FROM openpgp_own_keys", [])?;
    c.sync(&mut log, 6)?;
    c.choices.pgp_own = true;
    c.sync(&mut log, 7)?;
    a.sync(&mut log, 8)?;
    b.sync(&mut log, 9)?;
    for device in [&a, &b, &c] {
        assert_eq!(
            device.value("SELECT CAST(count(*) AS TEXT) FROM openpgp_own_keys"),
            "0"
        );
        device.assert_no_echo();
    }
    Ok(())
}

#[test]
fn phones_elect_a_forwarder_and_a_desktop_takes_over() -> Result<()> {
    let mut first = Device::new("first-phone", Platform::Mobile)?;
    let mut second = Device::new("second-phone", Platform::Mobile)?;
    let mut desktop = Device::new("desktop", Platform::Desktop)?;
    let mut log = MemoryStore::default();
    first.sync(&mut log, 1)?;
    second.sync(&mut log, 2)?;
    assert!(can_forward(&first.db())?);
    assert!(!can_forward(&second.db())?);

    desktop.sync(&mut log, 3)?;
    first.sync(&mut log, 4)?;
    second.sync(&mut log, 5)?;
    assert!(can_forward(&desktop.db())?);
    assert!(!can_forward(&first.db())?);
    assert!(!can_forward(&second.db())?);

    // A deliberate selection is an ordinary user edit.
    store::setting_set(&desktop.db(), "forwarding_device", &json!("second-phone"))?;
    desktop.sync(&mut log, 6)?;
    second.sync(&mut log, 7)?;
    desktop.sync(&mut log, 8)?;
    assert!(can_forward(&second.db())?);
    assert!(!can_forward(&desktop.db())?);
    Ok(())
}

#[test]
fn store_and_keychain_io_leave_the_db_available_and_concurrent_edits_are_captured() -> Result<()> {
    use std::sync::Mutex;

    struct CheckedStore<'a> {
        db: &'a Mutex<Connection>,
        inner: MemoryStore,
        edit_on_list: Cell<bool>,
        edit_on_put: Cell<bool>,
    }
    impl Store for CheckedStore<'_> {
        fn list(&self, prefix: &str) -> Result<Vec<String>> {
            let db = self.db.try_lock().expect("DB locked during store list");
            if self.edit_on_list.replace(false) {
                store::setting_set(&db, "quote_replies", &json!(true))?;
            }
            self.inner.list(prefix)
        }
        fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
            let _db = self.db.try_lock().expect("DB locked during store get");
            self.inner.get(path)
        }
        fn put(&mut self, path: &str, bytes: Vec<u8>) -> Result<()> {
            let db = self.db.try_lock().expect("DB locked during store put");
            if path.contains("/seg-") && self.edit_on_put.replace(false) {
                store::setting_set(&db, "quote_replies", &json!(false))?;
            }
            self.inner.put(path, bytes)
        }
        fn delete(&mut self, path: &str) -> Result<()> {
            let _db = self.db.try_lock().expect("DB locked during store delete");
            self.inner.delete(path)
        }
    }

    struct Keychain<'a> {
        db: &'a Mutex<Connection>,
        entry: Mutex<Secrets>,
        edits: AtomicUsize,
        edit_on_write: AtomicBool,
    }
    impl EngineHost for Keychain<'_> {
        fn open_db(&self) -> Result<Connection> {
            db()
        }
        fn apply_secret(&self, _: &Connection, _: &str, _: &mut imap::Creds) {}
        fn uses_keychain(&self) -> bool {
            true
        }
        fn store_secret(&self, _: &Connection, _: &str, _: &Secrets) -> Result<()> {
            panic!("keychain writes use the connection-free host hook");
        }
        fn load_keychain_secret(&self, _: &str) -> Result<Secrets> {
            let _db = self.db.try_lock().expect("DB locked during keychain read");
            Ok(self.entry.lock().unwrap().clone())
        }
        fn replace_keychain_secret(
            &self,
            account: &str,
            expected: &Secrets,
            replacement: &Secrets,
        ) -> Result<bool> {
            let db = self.db.try_lock().expect("DB locked during keychain write");
            let mut entry = self.entry.lock().unwrap();
            if self.edit_on_write.swap(false, Ordering::Relaxed) {
                entry.password = "local-password".into();
                mark_secret_change(&db, account, false)?;
            }
            if *entry != *expected {
                return Ok(false);
            }
            self.edits.fetch_add(1, Ordering::Relaxed);
            *entry = replacement.clone();
            Ok(true)
        }
    }

    let mut sender = Device::new("sender", Platform::Desktop)?;
    sender.choices.passwords = true;
    sender.db().execute_batch(
        "
        INSERT INTO accounts(id,email) VALUES('legacy','person@example.test');
        INSERT INTO account_secrets VALUES('legacy','{\"password\":\"first-password\"}');
    ",
    )?;
    let mut group = MemoryStore::default();
    sender.sync(&mut group, 1)?;
    let receiver = Mutex::new(db()?);
    let host = Keychain {
        db: &receiver,
        entry: Mutex::new(Secrets::default()),
        edits: AtomicUsize::new(0),
        edit_on_write: AtomicBool::new(false),
    };
    let mut log = CheckedStore {
        db: &receiver,
        inner: group,
        edit_on_list: Cell::new(true),
        edit_on_put: Cell::new(true),
    };
    let mut replica = Replica::new("receiver", Platform::Desktop)?;
    replica.sync(&receiver, &host, &mut log, &sender.choices, 2)?;
    assert_eq!(host.edits.load(Ordering::Relaxed), 1);
    assert_eq!(host.entry.lock().unwrap().password, "first-password");
    sender.sync(&mut log, 3)?;
    assert_eq!(
        sender.value("SELECT value FROM settings WHERE key='quote_replies'"),
        "true"
    );
    replica.sync(&receiver, &host, &mut log, &sender.choices, 4)?;
    sender.sync(&mut log, 5)?;
    assert_eq!(
        sender.value("SELECT value FROM settings WHERE key='quote_replies'"),
        "false"
    );

    sender.db().execute(
        "UPDATE account_secrets SET blob=json_set(blob,'$.password','remote-password')",
        [],
    )?;
    sender.sync(&mut log, 6)?;
    host.edit_on_write.store(true, Ordering::Relaxed);
    replica.sync(&receiver, &host, &mut log, &sender.choices, 7)?;
    assert_eq!(host.entry.lock().unwrap().password, "local-password");
    replica.sync(&receiver, &host, &mut log, &sender.choices, 8)?;
    sender.sync(&mut log, 9)?;
    assert_eq!(
        sender.value("SELECT json_extract(blob,'$.password') FROM account_secrets"),
        "local-password"
    );
    replica.compact(&mut log)?;
    Ok(())
}

#[test]
fn received_accounts_expose_from_sync_until_reconnected_or_deleted() -> Result<()> {
    let mut a = Device::new("alpha", Platform::Desktop)?;
    let mut b = Device::new("beta", Platform::Desktop)?;
    let mut log = MemoryStore::default();

    // Both devices already have shared@example.test locally; only alpha has
    // remote@example.test and an RSS account.
    a.db().execute_batch(
        "
        INSERT INTO accounts(id,engine,provider,email,display_name)
            VALUES('shared@example.test','mail','custom','shared@example.test','Shared');
        INSERT INTO accounts(id,engine,provider,email,display_name)
            VALUES('remote@example.test','mail','gmail','remote@example.test','Remote');
        INSERT INTO accounts(id,engine,provider,email,display_name)
            VALUES('rss-news','rss','rss','','News');
        ",
    )?;
    b.db().execute(
        "INSERT INTO accounts(id,engine,provider,email,display_name)
         VALUES('shared@example.test','mail','custom','shared@example.test','Shared Local')",
        [],
    )?;

    a.sync(&mut log, 1)?;
    b.sync(&mut log, 2)?;

    let from_sync_of = |device: &Device, id: &str| -> Option<bool> {
        store::list_accounts(&device.db())
            .unwrap()
            .into_iter()
            .find(|row| row["id"] == id)
            .and_then(|row| row["from_sync"].as_bool())
    };

    // Origin device never badges its own accounts.
    assert_eq!(from_sync_of(&a, "shared@example.test"), Some(false));
    assert_eq!(from_sync_of(&a, "remote@example.test"), Some(false));
    assert_eq!(from_sync_of(&a, "rss-news"), Some(false));

    // Receiver badges only accounts created by sync, not pre-existing ones.
    assert_eq!(from_sync_of(&b, "shared@example.test"), Some(false));
    assert_eq!(from_sync_of(&b, "remote@example.test"), Some(true));
    assert_eq!(from_sync_of(&b, "rss-news"), Some(true));

    // A background OAuth token refresh (save_account_config) keeps the badge,
    // while a user-initiated local sign-in / reconnect (upsert_account) clears it.
    let creds = imap::Creds {
        host: "imap.gmail.com".into(),
        port: 993,
        user: "remote@example.test".into(),
        password: String::new(),
        tls: true,
        starttls: false,
        smtp_host: "smtp.gmail.com".into(),
        smtp_port: 465,
        smtp_tls: true,
        smtp_starttls: false,
        auth_type: "gmail_oauth".into(),
        access_token: None,
        refresh_token: None,
        token_expires_at: 0,
        oauth_client_id: String::new(),
        oauth_client_secret: String::new(),
        oauth_token_url: String::new(),
        oauth_scope: String::new(),
        proxy: Default::default(),
        cert_pin: None,
        smtp_cert_pin: None,
        rejected_grant: None,
    };
    store::save_account_config(&b.db(), "remote@example.test", &creds)?;
    assert_eq!(from_sync_of(&b, "remote@example.test"), Some(true));

    store::upsert_account(
        &b.db(),
        "remote@example.test",
        &store::AccountMeta {
            engine: "mail".into(),
            provider: "gmail".into(),
            email: "remote@example.test".into(),
            display_name: "Remote".into(),
            sender_name: String::new(),
            avatar_url: String::new(),
        },
        &creds,
    )?;
    assert_eq!(from_sync_of(&b, "remote@example.test"), Some(false));

    // Deleting a sync-received account removes its tracking row as well.
    store::delete_account(&b.db(), "rss-news")?;
    assert_eq!(
        b.value(
            "SELECT CAST(count(*) AS TEXT) FROM sync_received_accounts WHERE account='rss-news'"
        ),
        "0"
    );
    Ok(())
}

#[test]
fn removing_an_account_only_here_preserves_it_in_the_group() -> Result<()> {
    let mut first = Device::new("desktop", Platform::Desktop)?;
    let mut phone = Device::new("phone", Platform::Mobile)?;
    let mut remote = MemoryStore::default();
    first.db().execute_batch(
        "INSERT INTO accounts(id,email) VALUES('legacy-mail','Journal@Example.Test');",
    )?;
    phone.db().execute_batch(
        "INSERT INTO accounts(id,email) VALUES('local-mail','Phone@Example.Test');",
    )?;
    first.sync(&mut remote, 1)?;
    phone.sync(&mut remote, 2)?;
    let id: String = phone.db().query_row(
        "SELECT id FROM accounts WHERE lower(email)='journal@example.test'",
        [],
        |row| row.get(0),
    )?;

    crate::sync::remove_account_only_here(&phone.db(), &id, vec!["rss-remote".into()])?;
    let scope = Scope::load(&phone.db())?;
    assert!(!scope.all);
    assert!(!scope.includes("journal@example.test"));
    assert!(scope.includes("phone@example.test"));
    assert!(scope.includes("rss-remote"));
    assert!(store::load_account(&phone.db(), &id)?.is_none());
    phone.db().execute(
        "UPDATE accounts SET display_name='Field notes' WHERE id='local-mail'",
        [],
    )?;
    phone.sync(&mut remote, 3)?;
    first.sync(&mut remote, 4)?;
    assert!(store::load_account(&first.db(), "legacy-mail")?.is_some());

    crate::sync::store_scope(&phone.db(), &Scope::default())?;
    phone.sync(&mut remote, 5)?;
    assert!(store::load_account(&phone.db(), &id)?.is_some());

    crate::sync::remove_account_only_here(&phone.db(), &id, Vec::new())?;
    store::delete_account(&first.db(), "legacy-mail")?;
    first.sync(&mut remote, 6)?;
    crate::sync::store_scope(&phone.db(), &Scope::default())?;
    phone.sync(&mut remote, 7)?;
    assert!(store::load_account(&phone.db(), &id)?.is_none());
    Ok(())
}

#[test]
fn peer_key_merge_is_order_independent_across_tombstones() -> Result<()> {
    use super::records::merge;
    use crate::openpgp::keys;
    let first = keys::generate(&["peer@example.test".into()])?.to_public_key();
    let mut second = first.clone();
    let other = keys::generate(&["alias@example.test".into()])?.to_public_key();
    second.details.users.extend(other.details.users.clone());
    let fingerprint = keys::fingerprint_hex(&first.primary_key);
    let id = format!("peer@example.test\u{1f}{fingerprint}");
    let version = |device: &str, wall_ms, payload: Option<serde_json::Value>| Record {
        kind: Kind::PgpPeer,
        id: id.clone(),
        account: None,
        hlc: Hlc {
            wall_ms,
            counter: 0,
            device_id: device.into(),
        },
        deleted: payload.is_none(),
        payload,
    };
    let a = version("a", 100, Some(json!(keys::binary_public(&first)?)));
    let c = version("c", 150, None);
    let b = version("b", 200, Some(json!(keys::binary_public(&second)?)));
    let fold = |order: [&Record; 3]| -> Result<Record> {
        let mut merged = None;
        for record in order {
            merged = Some(merge(merged.as_ref(), record)?);
        }
        Ok(merged.unwrap())
    };
    let expected = fold([&a, &b, &c])?;
    assert!(!expected.deleted);
    for order in [
        [&a, &c, &b],
        [&b, &a, &c],
        [&b, &c, &a],
        [&c, &a, &b],
        [&c, &b, &a],
    ] {
        assert!(fold(order)? == expected);
    }
    Ok(())
}

/// Alias SMTP passwords never sync, so when another device takes the alias,
/// its server, or the whole account away, this device forgets the password it
/// saved for that server.
#[test]
fn an_alias_server_removed_elsewhere_takes_its_password_here() -> Result<()> {
    let mut desktop = Device::new("desktop", Platform::Desktop)?;
    let mut phone = Device::new("phone", Platform::Mobile)?;
    let mut remote = MemoryStore::default();
    let server = store::AliasSmtp {
        host: "smtp.relay.example".into(),
        port: 587,
        security: "starttls".into(),
        user: "news".into(),
    };
    let prefs = json!({"aliases": [
        {"email": "news@example.test", "smtp": server},
        {"email": "kept@example.test", "smtp": server},
    ]});
    desktop.db().execute(
        "INSERT INTO accounts(id,engine,email,prefs) VALUES('mail','mail','me@example.test',?1)",
        [prefs.to_string()],
    )?;
    desktop.sync(&mut remote, 1)?;
    phone.sync(&mut remote, 2)?;
    let id: String = phone.db().query_row(
        "SELECT id FROM accounts WHERE lower(email)='me@example.test'",
        [],
        |row| row.get(0),
    )?;
    let news = store::alias_smtp_secret_key(&id, "news@example.test", &server);
    let kept = store::alias_smtp_secret_key(&id, "kept@example.test", &server);
    for key in [&news, &kept] {
        store::upsert_secret(&phone.db(), key, r#"{"password":"fixture-relay"}"#)?;
    }
    let password = |phone: &Device, key: &str| {
        store::load_secret(&phone.db(), key)
            .unwrap()
            .map(|blob| serde_json::from_str::<Secrets>(&blob).unwrap().password)
            .unwrap_or_default()
    };

    let kept_only = json!({"aliases": [{"email": "kept@example.test", "smtp": server}]});
    desktop.db().execute(
        "UPDATE accounts SET prefs=?1 WHERE id='mail'",
        [kept_only.to_string()],
    )?;
    desktop.sync(&mut remote, 3)?;
    phone.sync(&mut remote, 4)?;
    assert_eq!(password(&phone, &news), "");
    assert_eq!(password(&phone, &kept), "fixture-relay");

    store::delete_account(&desktop.db(), "mail")?;
    desktop.sync(&mut remote, 5)?;
    phone.sync(&mut remote, 6)?;
    assert_eq!(password(&phone, &kept), "");
    Ok(())
}

#[test]
fn a_key_added_for_an_alias_stays_one_on_other_devices() -> Result<()> {
    use crate::openpgp::keys;

    let mut a = Device::new("a", Platform::Desktop)?;
    let mut b = Device::new("b", Platform::Mobile)?;
    let key = keys::generate(&["alias@example.test".into()])?;
    a.db().execute(
        "INSERT INTO accounts(id,email) VALUES('owner@example.test','owner@example.test')",
        [],
    )?;
    a.db().execute(
        "INSERT INTO openpgp_own_keys(fingerprint,account_id,secret_key,is_default,added_at,for_alias)
         VALUES(?1,'owner@example.test',?2,0,1,1)",
        params![
            keys::fingerprint_hex(&key.primary_key),
            keys::binary_secret(&key)?.as_slice()
        ],
    )?;
    a.choices.pgp_own = true;
    b.choices.pgp_own = true;
    let mut log = MemoryStore::default();
    a.sync(&mut log, 1)?;
    b.sync(&mut log, 2)?;
    assert_eq!(
        b.value("SELECT CAST(for_alias AS TEXT) FROM openpgp_own_keys"),
        "1"
    );
    b.assert_no_echo();
    Ok(())
}
