use std::io::Write as _;
use std::sync::mpsc::Receiver;

use rusqlite::Connection;

use super::*;

fn memory() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    db::run_migrations(&conn).unwrap();
    conn
}

/// Answer one request with each of `responses`, handing back what was asked.
fn serve(responses: Vec<(&'static str, String)>) -> (String, Receiver<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (requests, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for (head, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let request = crate::test_support::read_http_request(&mut stream);
            requests.send(request.to_ascii_lowercase()).unwrap();
            write!(
                stream,
                "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    (origin, received)
}

fn event(uid: &str, stamp: &str, title: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:{stamp}\r\nDTSTART;VALUE=DATE:20260501\r\n\
         SUMMARY:{title}\r\nEND:VEVENT\r\n"
    )
}

fn calendar(events: &[String]) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Fictional//EN\r\nX-WR-CALNAME:Town holidays\r\n\
         X-APPLE-CALENDAR-COLOR:#12AB34FF\r\n{}END:VCALENDAR\r\n",
        events.concat()
    )
}

fn titles(conn: &Connection) -> Vec<String> {
    let mut titles: Vec<_> = db::all_events(conn)
        .unwrap()
        .into_iter()
        .map(|event| event.title)
        .collect();
    titles.sort();
    titles
}

#[test]
fn addresses_try_https_before_what_webcal_means() {
    let stored = |typed| addresses(typed).unwrap();
    assert_eq!(
        stored(" webcal://cal.example.test/a.ics?key=1#top "),
        [
            "webcals://cal.example.test/a.ics?key=1",
            "webcal://cal.example.test/a.ics?key=1"
        ]
    );
    assert_eq!(
        stored("cal.example.test/a.ics"),
        ["webcals://cal.example.test/a.ics"]
    );
    assert_eq!(
        stored("HTTPS://Cal.example.test/a"),
        ["webcals://cal.example.test/a"]
    );
    assert_eq!(
        stored("http://cal.example.test/a"),
        ["webcal://cal.example.test/a"]
    );
    for bad in [
        "",
        "ftp://cal.example.test/a",
        "https://",
        "https://ada:pw@cal.example.test/a",
    ] {
        assert!(addresses(bad).is_err(), "{bad}");
    }
    for typed in [
        "https://cal.example.test:8443/a?b=c",
        "http://cal.example.test/a",
    ] {
        let address = &stored(typed)[0];
        assert!(is_feed(address));
        assert_eq!(fetch_url(address).unwrap().as_str(), typed);
    }
}

#[test]
fn a_subscription_follows_its_publisher() {
    let first = calendar(&[
        event("a@example.test", "20260101T000000Z", "Spring fair"),
        event("b@example.test", "20260101T000000Z", "Market day"),
    ]);
    // Written out again: only the stamps differ on the event that stays.
    let second = calendar(&[
        event("a@example.test", "20260202T000000Z", "Spring fair"),
        event("c@example.test", "20260202T000000Z", "Harvest"),
    ]);
    let (origin, requests) = serve(vec![
        ("200 OK\r\nETag: \"1\"", first),
        ("304 Not Modified", String::new()),
        ("200 OK\r\nETag: \"2\"", second.clone()),
        (
            "200 OK\r\nETag: \"3\"",
            second.replace("20260202", "20260303"),
        ),
        ("200 OK", "<html>Sign in</html>".into()),
    ]);
    let conn = memory();
    let id = subscribe(&conn, &format!("{origin}/town.ics?key=s3cret"), "").unwrap();
    assert!(!requests.recv().unwrap().contains("if-none-match"));
    let account = store::account(&conn, &id).unwrap().unwrap();
    assert!(account.is_feed());
    assert_eq!(account.sync_interval, DEFAULT_INTERVAL);
    let shown = store::calendars(&conn, &id).unwrap().remove(0);
    assert!(shown.read_only);
    assert_eq!(shown.shown_color(), "#12ab34");
    assert_eq!(titles(&conn), ["Market day", "Spring fair"]);
    let kept = |conn: &Connection| {
        db::all_events(conn)
            .unwrap()
            .into_iter()
            .find(|event| event.title == "Spring fair")
            .unwrap()
    };
    let mut fair = kept(&conn);
    assert!(crate::calendar::events::delete_event(&conn, &fair.id).is_err());
    fair.alerts = Some(vec![30]);
    db::save_event(&conn, &fair).unwrap();

    // Subscribed to already: nothing is asked and nothing added.
    assert_eq!(
        subscribe(&conn, &format!("{origin}/town.ics?key=s3cret"), "Again").unwrap(),
        id
    );

    let unchanged = Report::default();
    assert_eq!(sync_account(&conn, &account), unchanged);
    assert!(requests.recv().unwrap().contains("if-none-match: \"1\""));

    let report = sync_account(&conn, &account);
    assert_eq!((report.pulled, report.error.as_str()), (2, ""));
    assert_eq!(titles(&conn), ["Harvest", "Spring fair"]);
    assert_eq!(kept(&conn).id, fair.id);
    assert_eq!(kept(&conn).alerts, fair.alerts);

    // A new stamp alone is no change.
    assert_eq!(sync_account(&conn, &account), unchanged);

    // Something else in the calendar's place leaves what was there, and the
    // secret address stays out of the error.
    let report = sync_account(&conn, &account);
    assert!(
        report.error.contains("did not send a calendar"),
        "{}",
        report.error
    );
    assert!(!report.error.contains("s3cret"));
    assert_eq!(titles(&conn), ["Harvest", "Spring fair"]);
    assert_eq!(
        store::account(&conn, &id).unwrap().unwrap().last_error,
        report.error
    );
}

#[test]
fn nothing_is_kept_when_there_is_no_calendar() {
    let (origin, _requests) = serve(vec![("404 Not Found", String::new())]);
    let conn = memory();
    let err = subscribe(&conn, &format!("{origin}/s3cret.ics"), "").unwrap_err();
    let unreachable = subscribe(&conn, "http://127.0.0.1:1/s3cret.ics", "").unwrap_err();
    for err in [err, unreachable] {
        assert!(!format!("{err:#}").contains("s3cret"), "{err:#}");
    }
    assert!(store::accounts(&conn).unwrap().is_empty());
}

#[test]
fn one_brought_by_device_sync_is_read_only_before_it_is_read() {
    let (origin, _requests) = serve(vec![(
        "200 OK",
        calendar(&[event("a@example.test", "20260101T000000Z", "Spring fair")]),
    )]);
    let conn = memory();
    let address = addresses(&format!("{origin}/town.ics")).unwrap().remove(0);
    // What sync carries: no name, components or permission.
    conn.execute(
        "INSERT INTO dav_accounts(id, server_url) VALUES ('dav-1', ?1)",
        [&address],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO dav_calendars(id, account, url) VALUES ('cal-1', 'dav-1', ?1)",
        [&address],
    )
    .unwrap();
    // Tasks turned on for it by an app that did not know better.
    conn.execute(
        "UPDATE dav_calendars SET json = json_set(json, '$.tasks_enabled', 1)",
        [],
    )
    .unwrap();
    let before = store::calendar(&conn, "cal-1").unwrap().unwrap();
    assert!(before.read_only && before.enabled);
    assert!(!before.supports("VTODO") && !before.tasks_enabled);
    let account = store::account(&conn, "dav-1").unwrap().unwrap();
    assert_eq!(sync_account(&conn, &account).error, "");
    let after = store::calendars(&conn, "dav-1").unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(
        (after[0].id.as_str(), after[0].name.as_str()),
        ("cal-1", "Town holidays")
    );
    assert_eq!(titles(&conn), ["Spring fair"]);
}

#[test]
fn a_subscription_that_is_off_is_left_alone() {
    let (origin, _requests) = serve(vec![(
        "200 OK",
        calendar(&[event("a@example.test", "20260101T000000Z", "Spring fair")]),
    )]);
    let conn = memory();
    let id = subscribe(&conn, &format!("{origin}/town.ics"), "").unwrap();
    let shown = store::calendars(&conn, &id).unwrap().remove(0);
    store::set_enabled(&conn, &shown.id, false).unwrap();
    assert!(titles(&conn).is_empty());
    let account = store::account(&conn, &id).unwrap().unwrap();
    // The server is gone, so this would fail if it asked.
    assert_eq!(sync_account(&conn, &account), Report::default());
}

#[test]
fn odd_calendars_keep_the_events_they_can() {
    let moved = |uid: &str, date: &str, title: &str| {
        format!(
            "BEGIN:VEVENT\r\nUID:{uid}\r\nRECURRENCE-ID:{date}T090000Z\r\nDTSTART:{date}T100000Z\r\n\
             SUMMARY:{title}\r\nEND:VEVENT\r\n"
        )
    };
    let input = calendar(&[
        event("same", "20260101T000000Z", "One"),
        event("same", "20260101T000000Z", "Other"),
        moved("orphan", "20260502", "Moved once"),
        moved("orphan", "20260503", "Moved twice"),
        event("off", "20260101T000000Z", "Called off")
            .replace("END:VEVENT", "STATUS:CANCELLED\r\nEND:VEVENT"),
        event("", "20260101T000000Z", "No UID").replace("UID:\r\n", ""),
    ]);
    let read = transfer::published(&input).unwrap();
    assert_eq!(read.objects.len(), 5);
    assert!(
        read.objects
            .values()
            .all(|object| ics::event_from_ics(object).is_some())
    );
    // The same keys next time, so nothing is taken for new.
    let again = transfer::published(&input.replace("20260101T", "20260909T")).unwrap();
    assert!(read.objects.keys().eq(again.objects.keys()));
    // Nor when other details change.
    let edited = input.replace("SUMMARY:", "LOCATION:Hall\r\nSUMMARY:");
    let edited = transfer::published(&edited).unwrap();
    assert!(read.objects.keys().eq(edited.objects.keys()));
    assert_ne!(read.objects, edited.objects);
    // One cut short must not pass for a calendar with fewer events.
    assert!(transfer::published(&input[..input.len() - 20]).is_err());
}

#[test]
fn a_failure_on_https_does_not_settle_for_plain_http() {
    let conn = memory();
    // Takes the connection, then fails the handshake: not a host without https.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (asked, connections) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            drop(stream);
            let _ = asked.send(());
        }
    });
    subscribe(&conn, &format!("webcal://127.0.0.1:{port}/a.ics"), "").unwrap_err();
    connections.recv().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(connections.try_recv().is_err(), "plain http was tried");
}

#[test]
fn published_files_are_read_whole() {
    let zoned = "BEGIN:VEVENT\r\nUID:zoned\r\nDTSTART;TZID=Custom Office Time:20260501T090000\r\n\
                 SUMMARY:Office\r\nATTACH;ENCODING=BASE64;VALUE=BINARY:AAAA\r\n\
                 ATTACH:https://cal.example.test/map.pdf\r\nEND:VEVENT\r\n";
    let one = calendar(&[event("a", "20260101T000000Z", "One")]);
    let two = calendar(&[zoned.to_string()]);
    let read = transfer::published(&format!("{one}{two}")).unwrap();
    assert_eq!(read.objects.keys().collect::<Vec<_>>(), ["a", "zoned"]);
    let object = &read.objects["zoned"];
    assert!(!object.contains("Custom Office Time") && !object.contains("AAAA"));
    assert!(object.contains("map.pdf"));
    assert!(ics::event_from_ics(object).is_some());

    // The calendar's own zone stands in where it names one.
    let two = two.replace("VERSION:2.0", "VERSION:2.0\r\nX-WR-TIMEZONE:Asia/Tokyo");
    let read = transfer::published(&two).unwrap();
    let start = ics::event_from_ics(&read.objects["zoned"])
        .unwrap()
        .start_at;
    assert_eq!(start, 1_777_593_600); // 2026-05-01T00:00:00Z
}

#[test]
fn a_custom_zone_is_read_from_its_definition() {
    let start = |rules: &str, date: &str| {
        let zone =
            format!("BEGIN:VTIMEZONE\r\nTZID:Customized Time Zone\r\n{rules}END:VTIMEZONE\r\n");
        let event = format!(
            "BEGIN:VEVENT\r\nUID:a\r\nDTSTART;TZID=Customized Time Zone:{date}T090000\r\n\
             SUMMARY:Office\r\nEND:VEVENT\r\n"
        );
        let read = transfer::published(&calendar(&[zone, event])).unwrap();
        let start = ics::event_from_ics(&read.objects["a"]).unwrap().start_at;
        chrono::DateTime::from_timestamp(start, 0)
            .unwrap()
            .format("%H:%M")
            .to_string()
    };
    let rule = |kind: &str, onset: &str, from: &str, to: &str| {
        format!(
            "BEGIN:{kind}\r\nDTSTART:{onset}T020000\r\nTZOFFSETFROM:{from}\r\nTZOFFSETTO:{to}\r\n\
             RRULE:FREQ=YEARLY\r\nEND:{kind}\r\n"
        )
    };
    let fixed = rule("STANDARD", "16010101", "-0500", "-0500");
    assert_eq!(start(&fixed, "20260701"), "14:00");
    let half = rule("STANDARD", "16010101", "+0530", "+0530");
    assert_eq!(start(&half, "20260701"), "03:30");
    let eastern = rule("STANDARD", "16011104", "-0400", "-0500")
        + &rule("DAYLIGHT", "16010311", "-0500", "-0400");
    assert_eq!(start(&eastern, "20260115"), "14:00");
    assert_eq!(start(&eastern, "20260701"), "13:00");
    // The changes listed one by one, as some write them.
    let listed = eastern.replace("RRULE:FREQ=YEARLY", "RDATE:20070401T020000,20990401T020000");
    assert_ne!(listed, eastern);
    assert_eq!(start(&listed, "20260115"), "14:00");
    assert_eq!(start(&listed, "20260701"), "13:00");
    // South of the equator, where it runs over the new year.
    let sydney = rule("STANDARD", "16010401", "+1100", "+1000")
        + &rule("DAYLIGHT", "16011007", "+1000", "+1100");
    assert_eq!(start(&sydney, "20260115"), "22:00");
    assert_eq!(start(&sydney, "20260701"), "23:00");
}

#[test]
fn a_custom_zone_is_read_as_exchange_writes_it() {
    let start = |standard: &str, daylight: &str, date: &str| {
        let zone = format!(
            "BEGIN:VTIMEZONE\r\nTZID:Customized Time Zone\r\n\
             BEGIN:STANDARD\r\nDTSTART:16010101T020000\r\n{standard}END:STANDARD\r\n\
             BEGIN:DAYLIGHT\r\nDTSTART:16010101T020000\r\n{daylight}END:DAYLIGHT\r\nEND:VTIMEZONE\r\n"
        );
        let event = format!(
            "BEGIN:VEVENT\r\nUID:a\r\nDTSTART;TZID=Customized Time Zone:{date}T090000\r\n\
             SUMMARY:Office\r\nEND:VEVENT\r\n"
        );
        let read = transfer::published(&calendar(&[zone, event])).unwrap();
        let start = ics::event_from_ics(&read.objects["a"]).unwrap().start_at;
        chrono::DateTime::from_timestamp(start, 0)
            .unwrap()
            .format("%H:%M")
            .to_string()
    };
    let standard = "TZOFFSETFROM:-0400\r\nTZOFFSETTO:-0500\r\n\
                    RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=1SU;BYMONTH=11\r\n";
    let daylight = "TZOFFSETFROM:-0500\r\nTZOFFSETTO:-0400\r\n\
                    RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=2SU;BYMONTH=3\r\n";
    assert_eq!(start(standard, daylight, "20260115"), "14:00");
    assert_eq!(start(standard, daylight, "20260701"), "13:00");
    // Daylight saving given up years ago.
    let standard = "TZOFFSETFROM:-0200\r\nTZOFFSETTO:-0300\r\n\
                    RRULE:FREQ=YEARLY;BYDAY=3SU;BYMONTH=2;UNTIL=20190217T020000Z\r\n";
    let daylight = "TZOFFSETFROM:-0300\r\nTZOFFSETTO:-0200\r\n\
                    RRULE:FREQ=YEARLY;BYDAY=1SU;BYMONTH=11;UNTIL=20181104T030000Z\r\n";
    assert_eq!(start(standard, daylight, "20260115"), "12:00");
}

#[test]
fn a_series_given_twice_keeps_its_changed_dates() {
    let series = "BEGIN:VEVENT\r\nUID:x\r\nDTSTART:20260406T090000Z\r\nRRULE:FREQ=WEEKLY\r\n\
                  SUMMARY:Choir\r\nEND:VEVENT\r\n";
    let moved = "BEGIN:VEVENT\r\nUID:x\r\nRECURRENCE-ID:20260413T090000Z\r\n\
                 DTSTART:20260413T110000Z\r\nSUMMARY:Choir\r\nEND:VEVENT\r\n";
    let one = calendar(&[series.to_string(), moved.to_string()]);
    let once = transfer::published(&one).unwrap().objects;
    let twice = transfer::published(&format!("{one}{one}")).unwrap().objects;
    assert_eq!(twice.keys().collect::<Vec<_>>(), ["x"]);
    assert_eq!(twice, once);

    // A changed date without its series is the same one when another joins it,
    // and an event when another takes its UID.
    let later = moved.replace("20260413", "20260420");
    let event = moved.replace("RECURRENCE-ID:20260413T090000Z\r\n", "");
    let other = event.replace("20260413", "20260601");
    for (alone, joined) in [
        ([moved.to_string()], [later, moved.to_string()]),
        ([event.clone()], [other, event]),
    ] {
        let alone = transfer::published(&calendar(&alone)).unwrap().objects;
        let joined = transfer::published(&calendar(&joined)).unwrap().objects;
        assert_eq!((alone.len(), joined.len()), (1, 2));
        assert!(
            alone
                .iter()
                .all(|(key, object)| joined.get(key) == Some(object))
        );
    }

    // Changed since: the later series takes the changed date.
    let renamed = one.replacen("SUMMARY:Choir", "SUMMARY:Big choir", 1);
    let both = transfer::published(&format!("{one}{renamed}"))
        .unwrap()
        .objects;
    assert_eq!(both.len(), 2);
    assert!(both.values().all(|object| object.contains("RRULE")));
    assert_eq!(
        both.values()
            .filter(|object| object.contains("RECURRENCE-ID"))
            .count(),
        1
    );
}

#[test]
fn colours_are_read_by_name_too() {
    for (published, read) in [
        ("turquoise", "#40e0d0"),
        ("Turquoise", "#40e0d0"),
        ("#12AB34FF", "#12AB34"),
        ("", ""),
    ] {
        assert_eq!(hex_color(published), read);
    }
}

#[test]
fn text_is_read_in_the_charset_named() {
    let latin = b"F\xeate";
    assert_eq!(
        decode(latin, "text/calendar; charset=ISO-8859-1"),
        "F\u{ea}te"
    );
    assert_eq!(
        decode(
            latin,
            "text/calendar; method=PUBLISH; Charset=\"iso-8859-1\""
        ),
        "F\u{ea}te"
    );
    for content_type in ["", "text/calendar", "text/calendar; charset=nonsense"] {
        assert_eq!(decode("F\u{ea}te".as_bytes(), content_type), "F\u{ea}te");
    }
}

#[test]
fn when_a_subscription_is_due() {
    let now = 1_000_000;
    let at = |last_sync_at, tried_at| DavAccount {
        sync_interval: 60,
        last_sync_at,
        tried_at,
        ..Default::default()
    };
    assert!(at(0, 0).feed_due(now));
    assert!(at(now - 3600, 0).feed_due(now));
    assert!(!at(now - 3599, 0).feed_due(now));
    assert!(!at(now - 9000, now - 60).feed_due(now));
    // Last read before the clock was set back, and failing since.
    assert!(!at(now + 9000, now - 60).feed_due(now));
    assert!(at(now + 9000, now + 9000).feed_due(now));
    let asked_only = DavAccount {
        sync_interval: 0,
        ..at(0, 0)
    };
    assert!(!asked_only.feed_due(now));
}

#[test]
fn subscribing_again_takes_the_name_given() {
    let body = calendar(&[event("a", "20260101T000000Z", "Spring fair")]);
    let (origin, _requests) = serve(vec![("200 OK", body)]);
    let conn = memory();
    let address = format!("{origin}/town.ics");
    let id = subscribe(&conn, &address, "").unwrap();
    let name = || store::account(&conn, &id).unwrap().unwrap().display_name;
    assert_eq!(subscribe(&conn, &address, " School terms ").unwrap(), id);
    assert_eq!(name(), "School terms");
    subscribe(&conn, &address, "").unwrap();
    assert_eq!(name(), "School terms");
}

#[test]
fn a_publisher_that_limits_requests_is_left_alone() {
    let (origin, _requests) = serve(vec![
        (
            "200 OK",
            calendar(&[event("a", "20260101T000000Z", "Spring fair")]),
        ),
        ("429 Too Many Requests\r\nRetry-After: 600", String::new()),
    ]);
    let conn = memory();
    let id = subscribe(&conn, &format!("{origin}/town.ics"), "").unwrap();
    let account = || store::account(&conn, &id).unwrap().unwrap();
    assert!(!sync_account(&conn, &account()).error.is_empty());
    let now = db::now_unix();
    assert!(account().cooling_down(now) && !account().cooling_down(now + 601));
    assert_eq!(titles(&conn), ["Spring fair"]);
}

#[test]
fn settings_treat_a_subscription_as_one_read_only_calendar() {
    struct Host;
    impl crate::engine::EngineHost for Host {
        fn open_db(&self) -> Result<Connection> {
            crate::store::open_at(":memory:")
        }
        fn apply_secret(&self, _: &Connection, _: &str, _: &mut crate::imap::Creds) {}
        fn store_secret(&self, _: &Connection, _: &str, _: &crate::secrets::Secrets) -> Result<()> {
            Ok(())
        }
    }
    let (origin, _requests) = serve(vec![(
        "200 OK",
        calendar(&[event("a@example.test", "20260101T000000Z", "Spring fair")]),
    )]);
    let engine = crate::engine::Engine::new(Box::new(Host)).unwrap();
    let call = |method: &str, params: serde_json::Value| {
        super::super::service::dispatch(&engine, method, &params)
    };
    let url = format!("{origin}/town.ics");
    let added = call("caldav.subscribe", serde_json::json!({ "url": url })).unwrap();
    let id = added["account_id"].as_str().unwrap();
    let account = &added["accounts"][0];
    assert_eq!(account["subscription"], true);
    assert_eq!(account["server_url"], url);
    assert_eq!(account["name"], "Town holidays");
    let calendar_id = account["calendars"][0]["id"].as_str().unwrap();

    // Just read, so opening the calendar does not ask again: the server is
    // gone, and asking would fail.
    let opened = call("caldav.sync", serde_json::json!({ "automatic": true })).unwrap();
    assert_eq!(opened["error"], "");
    let asked = call("caldav.sync", serde_json::json!({})).unwrap();
    assert_ne!(asked["error"], "");
    // That attempt counts too, though the last success is long past.
    let age = |field: &str| {
        let sql = format!("UPDATE dav_accounts SET {field}");
        engine.db.lock().unwrap().execute(&sql, []).unwrap();
        call("caldav.accounts", serde_json::json!({})).unwrap()["accounts"][0]["due"].clone()
    };
    assert_eq!(age("last_sync_at = 1"), false);
    let opened = call("caldav.sync", serde_json::json!({ "automatic": true })).unwrap();
    assert_eq!(opened["error"], "");
    assert_eq!(age("json = json_set(json, '$.tried_at', 1)"), true);

    // Its name is the calendar's too, until it is cleared again.
    for (typed, shown) in [("Days off", "Days off"), ("", "Town holidays")] {
        let params = serde_json::json!({ "account_id": id, "display_name": typed });
        let renamed = call("caldav.renameAccount", params).unwrap();
        assert_eq!(renamed["accounts"][0]["name"], shown);
        let listed = call("caldav.calendars", serde_json::json!({})).unwrap();
        assert_eq!(listed["calendars"][0]["name"], shown);
        assert_eq!(listed["calendars"][0]["writable"], false);
        assert_eq!(listed["calendars"][0]["account_subscription"], true);
    }
    let params = serde_json::json!({ "calendar_id": calendar_id, "color": "#ff0000" });
    let recoloured = call("caldav.updateCalendar", params).unwrap();
    assert_eq!(recoloured["local"], false);
    assert_eq!(
        recoloured["accounts"][0]["calendars"][0]["color"],
        "#ff0000"
    );

    for (method, params) in [
        (
            "caldav.setPassword",
            serde_json::json!({ "account_id": id, "password": "pw" }),
        ),
        (
            "caldav.updateConnection",
            serde_json::json!({
                "account_id": id, "server_url": "https://dav.example.test/",
                "username": "ada", "password": "pw",
            }),
        ),
        (
            "caldav.createCalendar",
            serde_json::json!({ "account_id": id, "name": "New" }),
        ),
        (
            "caldav.deleteCalendar",
            serde_json::json!({ "calendar_id": calendar_id }),
        ),
    ] {
        let err = call(method, params).unwrap_err();
        assert!(err.to_string().contains("read-only"), "{method}: {err:#}");
    }

    let left = call("caldav.remove", serde_json::json!({ "account_id": id })).unwrap();
    assert_eq!(left["accounts"], serde_json::json!([]));
    assert!(titles(&engine.db.lock().unwrap()).is_empty());
}
