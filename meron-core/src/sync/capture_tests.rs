use crate::{caldav, calendar::events, store};
use rusqlite::Connection;
use serde_json::json;

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    store::run_migrations(&conn).unwrap();
    conn
}

fn expect(conn: &Connection, expected: &[(&str, &str, bool)]) {
    let mut query = conn
        .prepare("SELECT source, row_key, deleted FROM sync_changes ORDER BY source, row_key, seq")
        .unwrap();
    let actual: Vec<(String, String, bool)> = query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut sorted = expected.to_vec();
    sorted.sort_by_key(|&(source, key, _)| (source, key));
    let actual: Vec<_> = actual
        .iter()
        .map(|(source, key, deleted)| (source.as_str(), key.as_str(), *deleted))
        .collect();
    assert_eq!(actual, sorted);
    conn.execute("DELETE FROM sync_changes", []).unwrap();
}

const SEED: &str = "
    INSERT INTO accounts(id, engine) VALUES ('mail', 'mail'), ('rss', 'rss');
    INSERT INTO subscriptions(id, account, url, title) VALUES ('feed', 'rss', 'https://example.test/feed', 'Feed');
    INSERT INTO dav_accounts(id, server_url) VALUES ('dav', 'https://example.test/dav');
    INSERT INTO dav_calendars(id, account, url) VALUES ('cal', 'dav', '/calendar');
    INSERT INTO carddav_accounts(id, server, username) VALUES ('card', 'https://example.test/card', 'ada');
    INSERT INTO carddav_books(id, account, url, name) VALUES ('book', 'card', '/book', 'Book');
    INSERT INTO openpgp_peer_keys VALUES ('peer@example.test', 'fp', X'01', 'import', 0, 1, 1);
    INSERT INTO openpgp_own_keys VALUES ('own', 'mail', X'01', 1, 1, 0);
    INSERT INTO openpgp_accounts VALUES ('mail', 1);
    INSERT INTO openpgp_sign_plain VALUES ('mail');
";

#[test]
fn configuration_and_its_removal_are_captured() {
    let conn = db();
    conn.execute_batch(SEED).unwrap();
    expect(
        &conn,
        &[
            ("accounts", "mail", false),
            ("accounts", "rss", false),
            ("accounts.prefs", "mail", false),
            ("accounts.prefs", "rss", false),
            ("subscriptions", "feed", false),
            ("dav_accounts", "dav", false),
            ("dav_calendars", "cal", false),
            ("carddav_accounts", "card", false),
            ("carddav_books", "book", false),
            ("openpgp_own_keys", "own", false),
            ("openpgp_accounts", "mail", false),
            ("openpgp_sign_plain", "mail", false),
            ("openpgp_peer_keys", r#"["peer@example.test","fp"]"#, false),
            (
                "openpgp_peer_keys.verified",
                r#"["peer@example.test","fp"]"#,
                false,
            ),
        ],
    );

    crate::rss::rename_feed(&conn, "rss#rss#feed", "Renamed").unwrap();
    caldav::store::set_sync_interval(&conn, "dav", 20).unwrap();
    caldav::store::set_enabled(&conn, "cal", false).unwrap();
    caldav::store::set_local_color(&conn, "cal", "#123456").unwrap();
    store::set_account_pref_json(&conn, "mail", "signature", Some(json!({"mode":"none"}))).unwrap();
    conn.execute_batch(
        "
        UPDATE carddav_books SET enabled = 0 WHERE id = 'book';
        UPDATE carddav_accounts SET username = 'bea' WHERE id = 'card';
        UPDATE openpgp_peer_keys SET public_key = X'02';
        UPDATE openpgp_peer_keys SET verified = 1;
        UPDATE openpgp_own_keys SET is_default = 0;
        UPDATE openpgp_accounts SET enabled = 0;
    ",
    )
    .unwrap();
    expect(
        &conn,
        &[
            ("subscriptions", "feed", false),
            ("dav_accounts", "dav", false),
            ("dav_calendars", "cal", false),
            ("dav_calendars", "cal", false),
            ("accounts.prefs", "mail", false),
            ("carddav_books", "book", false),
            ("carddav_accounts", "card", false),
            ("openpgp_own_keys", "own", false),
            ("openpgp_accounts", "mail", false),
            ("openpgp_peer_keys", r#"["peer@example.test","fp"]"#, false),
            (
                "openpgp_peer_keys.verified",
                r#"["peer@example.test","fp"]"#,
                false,
            ),
        ],
    );

    caldav::store::delete_account(&conn, "dav").unwrap();
    crate::openpgp::store::set_sign_plain(&conn, "mail", false).unwrap();
    conn.execute_batch(
        "
        DELETE FROM carddav_books;
        DELETE FROM carddav_accounts;
        DELETE FROM openpgp_peer_keys;
        DELETE FROM openpgp_own_keys;
        DELETE FROM openpgp_accounts;
    ",
    )
    .unwrap();
    store::delete_account(&conn, "rss").unwrap();
    expect(
        &conn,
        &[
            ("accounts", "rss", true),
            ("accounts.prefs", "rss", true),
            ("subscriptions", "feed", true),
            ("dav_accounts", "dav", true),
            ("dav_calendars", "cal", true),
            ("carddav_accounts", "card", true),
            ("carddav_books", "book", true),
            ("openpgp_own_keys", "own", true),
            ("openpgp_accounts", "mail", true),
            ("openpgp_sign_plain", "mail", true),
            ("openpgp_peer_keys", r#"["peer@example.test","fp"]"#, true),
            (
                "openpgp_peer_keys.verified",
                r#"["peer@example.test","fp"]"#,
                true,
            ),
        ],
    );
}

#[test]
fn settings_rules_tasks_and_events_are_captured_but_proxy_passwords_are_not() {
    let mut conn = db();
    store::setting_set(&conn, "tasks_enabled", &json!(true)).unwrap();
    store::setting_set(&conn, "theme_id", &json!("dark")).unwrap();
    store::setting_set(&conn, "contact_note:ada@example.test", &json!("Note")).unwrap();
    store::set_thread_muted(&conn, "root@example.test#Trip", true).unwrap();
    store::set_rules(&conn, vec![]).unwrap();
    store::setting_set(
        &conn,
        "proxy",
        &json!({"mode":"http","host":"proxy.example.test","port":8080}),
    )
    .unwrap();
    expect(
        &conn,
        &[
            ("settings", "tasks_enabled", false),
            ("settings", "theme_id", false),
            ("settings", "contact_note:ada@example.test", false),
            ("settings", "muted_thread:root@example.test#Trip", false),
            ("settings", "rules", false),
            ("settings", "proxy", false),
        ],
    );
    store::setting_set(&conn, "tasks_enabled", &json!(false)).unwrap();
    conn.execute("DELETE FROM settings WHERE key='theme_id'", [])
        .unwrap();
    store::setting_set(
        &conn,
        "proxy",
        &json!({"mode":"http","host":"proxy.example.test","port":8080,"password":"fixture"}),
    )
    .unwrap();
    conn.execute_batch("
        INSERT INTO accounts(id) VALUES ('mail');
        UPDATE accounts SET config = json_set(config, '$.proxy.password', 'fixture') WHERE id = 'mail';
    ").unwrap();
    expect(
        &conn,
        &[
            ("settings", "tasks_enabled", false),
            ("settings", "theme_id", true),
            ("accounts", "mail", false),
            ("accounts.prefs", "mail", false),
        ],
    );
    store::setting_set(
        &conn,
        "proxy",
        &json!({"mode":"http","host":"proxy.example.test","port":8080,"password":"fixture","type":"socks5"}),
    )
    .unwrap();
    expect(&conn, &[("settings", "proxy", false)]);

    store::insert_task_list(&conn, "list", "List").unwrap();
    store::insert_task(&conn, "task", "list", "Task", "", 0, "", "", "").unwrap();
    let event = events::EventInput::from_params(
        &json!({"title":"Event", "start":1800000000_i64, "end":1800003600_i64}),
    );
    let id = events::create_event(&conn, &event).unwrap()["event"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    expect(
        &conn,
        &[
            ("task_lists", "list", false),
            ("tasks", "task", false),
            ("events", &id, false),
        ],
    );
    store::rename_task_list(&conn, "list", "Renamed").unwrap();
    store::set_task_done(&conn, "task", true).unwrap();
    let updated = events::EventInput::from_params(
        &json!({"title":"Renamed", "start":1800000000_i64, "end":1800003600_i64}),
    );
    events::update_event(&conn, &id, &updated).unwrap();
    expect(
        &conn,
        &[
            ("task_lists", "list", false),
            ("tasks", "task", false),
            ("events", &id, false),
        ],
    );
    store::delete_task_list(&mut conn, "list").unwrap();
    events::delete_event(&conn, &id).unwrap();
    expect(
        &conn,
        &[
            ("task_lists", "list", true),
            ("tasks", "task", true),
            ("events", &id, true),
        ],
    );
}

#[test]
fn bookkeeping_and_oauth_refresh_are_silent() {
    let conn = db();
    conn.execute_batch(SEED).unwrap();
    conn.execute(
        r#"UPDATE accounts SET config = '{"host":"mail.example.test","auth_type":"gmail_oauth"}' WHERE id = 'mail'"#,
        [],
    ).unwrap();
    let mut creds = store::load_account(&conn, "mail").unwrap().unwrap();
    creds.access_token = Some("original-token".into());
    creds.refresh_token = Some("original-refresh-token".into());
    creds.token_expires_at = 20;
    store::upsert_secret(
        &conn,
        "mail",
        &serde_json::to_string(&crate::secrets::Secrets::from_creds(&creds)).unwrap(),
    )
    .unwrap();
    conn.execute("DELETE FROM sync_changes", []).unwrap();
    creds.access_token = Some("refreshed-token".into());
    creds.refresh_token = Some("rotated-refresh-token".into());
    creds.token_expires_at = 40;
    store::save_account_config(&conn, "mail", &creds).unwrap();
    store::upsert_secret(
        &conn,
        "mail",
        &serde_json::to_string(&crate::secrets::Secrets::from_creds(&creds)).unwrap(),
    )
    .unwrap();
    store::set_account_rejected_grant(&conn, "mail", "fixture-fingerprint").unwrap();

    store::set_folder_state(&conn, "mail", "INBOX", 1, 23).unwrap();
    caldav::store::record_sync(&conn, "dav", "temporary error").unwrap();
    caldav::store::record_sync(&conn, "dav", "").unwrap();
    caldav::store::set_synced(&conn, "cal", "ctag", "token", true).unwrap();
    conn.execute_batch("
        INSERT INTO messages(account, folder, msg_id, uid) VALUES ('mail', 'INBOX', '1', 1);
        UPDATE messages SET seen = 1, starred = 1;
        INSERT INTO message_tags(account, tag_key, tag) VALUES ('mail', 'uid:inbox:1', 'tag');
        UPDATE folders SET notify = 1;
        UPDATE accounts SET avatar_url = 'media/avatars/mail/fixture.png' WHERE id = 'mail';
        UPDATE accounts SET prefs = json_set(prefs, '$.muted', 1, '$.invite_calendar', 'cal',
            '$.chat_wallpaper', json_object('kind', 'custom', 'url', '/fixture.png')) WHERE id = 'mail';
        UPDATE subscriptions SET url = url, title = title, etag = 'etag', last_modified = 'date',
            site_url = 'site', feed_title = 'feed title', last_sync_at = 10, last_error = 'error', updated_at = 11;
        UPDATE dav_accounts SET home = '/discovered',
            json = json_set(json, '$.retry_at', 100, '$.throttle_count', 2, '$.tried_at', 100, '$.google_calendar_list_disabled', true);
        UPDATE dav_calendars SET name = 'Discovered name', color = '#000000', read_only = 1, sort_order = 2;
        UPDATE carddav_books SET name = 'Discovered name', sync_token = 'updated';
        UPDATE openpgp_peer_keys SET last_seen = 10;
    ").unwrap();
    expect(&conn, &[]);
}

#[test]
fn device_local_settings_are_queued_and_excluded_rows_and_remote_apply_are_silent() {
    let conn = db();
    for key in [
        "unknown",
        "session_folder",
        "invite_calendar",
        "sync_scope",
        "openpgp_reparse_key_attachments",
    ] {
        store::setting_set(&conn, key, &json!("example")).unwrap();
    }
    conn.execute_batch(r#"
        INSERT INTO accounts(id, engine) VALUES ('archive', 'local');
        INSERT INTO folders(account, name, notify) VALUES ('archive', 'Folder', 1);
        INSERT INTO events(id, calendar) VALUES ('server-event', 'cal');
        INSERT INTO events(id, invite_uid) VALUES ('invitation', 'uid');
        UPDATE events SET title = 'changed';
        INSERT INTO task_lists(id) VALUES ('caldav:cal'), ('google-tasklist-example');
        INSERT INTO tasks(id, list_id) VALUES ('dav-task', 'caldav:cal'), ('google-task', 'google-tasklist-example');
        UPDATE tasks SET title = 'changed';
        DELETE FROM tasks;
        DELETE FROM task_lists;
        INSERT INTO dav_accounts(id, json) VALUES ('google-cal', '{"google":1}');
        INSERT INTO dav_calendars(id, account, url) VALUES ('google-calendar', 'google-cal', '/cal');
        INSERT INTO carddav_accounts(id, server, username, google) VALUES ('google-card', 'server', 'ada', 1);
        INSERT INTO carddav_books(id, account, url, name) VALUES ('google-book', 'google-card', '/book', 'Book');
        INSERT INTO openpgp_accounts VALUES ('archive', 1);
        INSERT INTO openpgp_sign_plain VALUES ('archive');
        INSERT INTO openpgp_own_keys VALUES ('archive-own', 'archive', X'01', 1, 1, 0);
    "#).unwrap();
    store::upsert_secret(&conn, "archive", r#"{"password":"fixture"}"#).unwrap();
    store::delete_account(&conn, "archive").unwrap();
    expect(
        &conn,
        &[
            ("settings", "unknown", false),
            ("settings", "session_folder", false),
            ("settings", "invite_calendar", false),
            ("settings", "sync_scope", false),
            ("settings", "openpgp_reparse_key_attachments", false),
        ],
    );

    let tx = conn.unchecked_transaction().unwrap();
    tx.execute("UPDATE sync_state SET applying = 1", [])
        .unwrap();
    tx.execute_batch(SEED).unwrap();
    tx.execute_batch(
        "
        UPDATE accounts SET display_name = 'Remote';
        UPDATE dav_accounts SET display_name = 'Remote';
        UPDATE openpgp_peer_keys SET verified = 1;
        DELETE FROM subscriptions;
        INSERT INTO events(id) VALUES ('local-event');
        INSERT INTO task_lists(id) VALUES ('local-list');
        INSERT INTO tasks(id, list_id) VALUES ('local-task', 'local-list');
    ",
    )
    .unwrap();
    store::upsert_secret(&tx, "mail", r#"{"password":"remote"}"#).unwrap();
    store::delete_secret(&tx, "mail").unwrap();
    store::setting_set(&tx, "tasks_enabled", &json!(true)).unwrap();
    tx.execute("UPDATE sync_state SET applying = 0", [])
        .unwrap();
    tx.commit().unwrap();
    expect(&conn, &[]);
    conn.execute(
        "UPDATE events SET title = 'Local edit' WHERE id = 'local-event'",
        [],
    )
    .unwrap();
    expect(&conn, &[("events", "local-event", false)]);
}

#[test]
fn mobile_passwords_capture_real_changes_and_cross_scope_moves_capture_both_directions() {
    let conn = db();
    store::upsert_secret(
        &conn,
        "mail",
        r#"{"password":"first","access_token":"token"}"#,
    )
    .unwrap();
    store::upsert_secret(
        &conn,
        "mail",
        r#"{"password":"first","access_token":"new-token"}"#,
    )
    .unwrap();
    store::upsert_secret(&conn, "mail", r#"{"password":"second"}"#).unwrap();
    store::delete_secret(&conn, "mail").unwrap();
    store::delete_secret(&conn, "mail").unwrap();
    expect(
        &conn,
        &[
            ("account_secrets", "mail", false),
            ("account_secrets", "mail", false),
            ("account_secrets", "mail", true),
        ],
    );
    conn.execute_batch(
        "
        INSERT INTO tasks(id, list_id) VALUES ('task', 'local');
        UPDATE tasks SET list_id = 'caldav:remote';
        UPDATE tasks SET list_id = 'local';
        INSERT INTO events(id) VALUES ('event');
        UPDATE events SET calendar = 'cal';
        UPDATE events SET calendar = '';
    ",
    )
    .unwrap();
    expect(
        &conn,
        &[
            ("tasks", "task", false),
            ("tasks", "task", true),
            ("tasks", "task", false),
            ("events", "event", false),
            ("events", "event", true),
            ("events", "event", false),
        ],
    );
}

#[test]
fn desktop_secret_markers_skip_local_accounts_and_remote_apply() {
    let conn = db();
    conn.execute(
        "INSERT INTO accounts(id, engine) VALUES ('archive', 'local')",
        [],
    )
    .unwrap();
    super::mark_secret_change(&conn, "archive", false).unwrap();
    super::mark_secret_change(&conn, "mail", false).unwrap();
    super::mark_secret_change(&conn, "mail", true).unwrap();
    conn.execute("UPDATE sync_state SET applying = 1", [])
        .unwrap();
    super::mark_secret_change(&conn, "mail", false).unwrap();
    expect(
        &conn,
        &[
            ("account_secrets", "mail", false),
            ("account_secrets", "mail", true),
        ],
    );
}

#[test]
fn filing_a_feed_in_a_folder_is_captured() {
    let conn = db();
    conn.execute_batch(SEED).unwrap();
    conn.execute("DELETE FROM sync_changes", []).unwrap();
    crate::rss::set_feed_folder(&conn, "rss#rss#feed", "News").unwrap();
    expect(&conn, &[("subscriptions", "feed", false)]);
    // Filing it where it already is changes nothing to send.
    crate::rss::set_feed_folder(&conn, "rss#rss#feed", "News").unwrap();
    expect(&conn, &[]);
}

#[test]
fn marking_a_key_for_an_alias_is_captured() {
    let conn = db();
    conn.execute_batch(SEED).unwrap();
    conn.execute("DELETE FROM sync_changes", []).unwrap();
    conn.execute("UPDATE openpgp_own_keys SET for_alias = 1", [])
        .unwrap();
    expect(&conn, &[("openpgp_own_keys", "own", false)]);
}
