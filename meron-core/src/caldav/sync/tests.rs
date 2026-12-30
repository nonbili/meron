use super::*;

fn memory() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn
}

fn calendar(conn: &Connection) -> DavCalendar {
    store::reconcile_calendars(
        conn,
        "dav-1",
        &[Calendar {
            url: "https://dav.example.com/cal/".into(),
            name: "Work".into(),
            ..Default::default()
        }],
    )
    .unwrap()
    .remove(0)
}

const SERVER: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:inv-cal\r\n\
DTSTART:20261008T180000Z\r\nDTEND:20261008T190000Z\r\nSUMMARY:Review (moved)\r\n\
ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

fn filed(conn: &Connection, calendar: &DavCalendar) -> crate::store::CalendarEvent {
    let mut event = crate::store::CalendarEvent {
        id: "event-inv".into(),
        title: "Review".into(),
        account: "acct".into(),
        thread_id: "acct#INBOX#t.1".into(),
        message_id: "inv@x".into(),
        invite_uid: "inv-cal".into(),
        response: "tentative".into(),
        ics: SERVER.replace("Review (moved)", "Review"),
        ..Default::default()
    };
    event.calendar = calendar.id.clone();
    db::save_event(conn, &event).unwrap()
}

#[test]
fn the_servers_copy_of_a_filed_invitation_stays_that_invitation() {
    let conn = memory();
    let calendar = calendar(&conn);
    let event = filed(&conn, &calendar);
    let url = "https://dav.example.com/cal/inv-cal.ics";
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: url.into(),
            etag: "\"1\"".into(),
            local_id: event.id.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    let object = super::super::Object {
        url: url.into(),
        etag: "\"2\"".into(),
        ics: SERVER.into(),
    };
    assert!(apply_remote(&conn, &calendar, &object).unwrap());
    let pulled = db::event(&conn, &event.id).unwrap().unwrap();
    assert_eq!(pulled.title, "Review (moved)");
    assert_eq!(pulled.invite_uid, "inv-cal");
    assert_eq!(pulled.response, "tentative");
    assert_eq!(pulled.thread_id, "acct#INBOX#t.1");
    assert_eq!(pulled.account, "acct");
}

#[test]
fn a_tentative_split_series_shows_before_and_after_caldav_sync() {
    use crate::calendar::{Response, events, filed_event_id, parse_invite};

    let conn = memory();
    let calendar = calendar(&conn);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    db::setting_set(
        &conn,
        events::INVITE_CALENDAR_SETTING_KEY,
        &serde_json::json!(calendar.id),
    )
    .unwrap();
    let request = SERVER
        .replace("VERSION:2.0", "VERSION:2.0\r\nMETHOD:REQUEST")
        .replace("inv-cal", "review_R20261008T180000@google.com")
        .replace(
            "END:VEVENT",
            "RRULE:FREQ=WEEKLY;WKST=SU;COUNT=3;BYDAY=TH\r\n\
                 ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:sam@example.org\r\nEND:VEVENT",
        );
    let invite = parse_invite(&request).unwrap();
    db::record_invite_response(&conn, "acct", &invite.uid, 0, "tentative", invite.sequence)
        .unwrap();
    events::record_invite_event(
        &conn,
        "acct",
        "acct#INBOX#t.1",
        "inv@x",
        &invite,
        Response::Tentative,
    )
    .unwrap();
    let id = filed_event_id(&conn, "acct", &invite);
    let assert_visible = || {
        let week = 7 * 86_400;
        let payload =
            events::events_payload(&conn, invite.start, invite.start + 3 * week, false).unwrap();
        let dates = payload["events"].as_array().unwrap();
        assert_eq!(dates.len(), 3, "{payload}");
        for (index, date) in dates.iter().enumerate() {
            assert_eq!(date["id"], id);
            assert_eq!(date["start"], invite.start + index as i64 * week);
            assert_eq!(date["response"], "tentative");
        }
    };
    assert_visible();

    let row = store::object_for_event(&conn, &id).unwrap().unwrap();
    assert_eq!(row.state, CREATED);
    let sent = outgoing(&conn, &id).unwrap().unwrap();
    assert!(sent.contains("PARTSTAT=TENTATIVE"));
    let written = Written {
        url: "https://dav.example.com/cal/google-split.ics".into(),
        etag: "\"1\"".into(),
        found: false,
    };
    let url = written.url.clone();
    complete_write(&conn, &row, &sent, written).unwrap();
    apply_remote(
        &conn,
        &calendar,
        &super::super::Object {
            url,
            etag: "\"2\"".into(),
            ics: sent,
        },
    )
    .unwrap();
    assert_visible();
}

#[test]
fn a_server_copy_under_another_name_takes_the_unsent_invitation_in() {
    let conn = memory();
    let calendar = calendar(&conn);
    let event = filed(&conn, &calendar);
    let ours = "https://dav.example.com/cal/inv-cal.ics";
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: ours.into(),
            local_id: event.id.clone(),
            state: CREATED.into(),
            ..Default::default()
        },
    )
    .unwrap();
    let theirs = "https://dav.example.com/cal/0f3c.ics";
    let object = super::super::Object {
        url: theirs.into(),
        etag: "\"1\"".into(),
        ics: SERVER.into(),
    };
    apply_remote(&conn, &calendar, &object).unwrap();
    assert_eq!(db::all_events(&conn).unwrap().len(), 1);
    assert_eq!(store::object(&conn, &calendar.id, ours).unwrap(), None);
    let linked = store::object(&conn, &calendar.id, theirs).unwrap().unwrap();
    assert_eq!(linked.local_id, event.id);
    // The answer still goes up, onto their copy.
    assert_eq!(linked.state, CHANGED);
    assert_eq!(
        db::event(&conn, &event.id).unwrap().unwrap().invite_uid,
        "inv-cal"
    );
}

#[test]
fn an_invitation_goes_up_answered() {
    let conn = memory();
    let calendar = calendar(&conn);
    let mut event = filed(&conn, &calendar);
    event.ics = SERVER.replace("VERSION:2.0\r\n", "VERSION:2.0\r\nMETHOD:REQUEST\r\n");
    db::save_event(&conn, &event).unwrap();
    let sent = outgoing(&conn, &event.id).unwrap().unwrap();
    assert!(!sent.contains("METHOD"), "{sent}");
    assert!(sent.contains("UID:inv-cal"), "{sent}");
}

#[test]
fn a_pulled_event_already_answered_elsewhere_links_to_its_mail() {
    let conn = memory();
    let calendar = calendar(&conn);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    let answered = SERVER.replace(
        "END:VEVENT",
        "ATTENDEE;PARTSTAT=ACCEPTED:mailto:sam@example.org\r\nEND:VEVENT",
    );
    let invite = crate::calendar::parse_invite(
        &answered.replace("VERSION:2.0\r\n", "VERSION:2.0\r\nMETHOD:REQUEST\r\n"),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO messages (account, folder, msg_id, uid, thread_key, json)
             VALUES ('acct', 'INBOX', '7', 7, 'msg:inv@x', ?1)",
        [serde_json::json!({ "message_id": "inv@x", "invite": invite }).to_string()],
    )
    .unwrap();
    let object = super::super::Object {
        url: "https://dav.example.com/cal/inv-cal.ics".into(),
        etag: "\"1\"".into(),
        ics: answered,
    };
    apply_remote(&conn, &calendar, &object).unwrap();
    let events = db::all_events(&conn).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].invite_uid, "inv-cal");
    assert_eq!(events[0].response, "accepted");
    assert_eq!(events[0].message_id, "inv@x");
}

#[test]
fn an_invitation_google_already_has_gets_the_answer_on_googles_copy() {
    use super::super::tests::{GOOGLE_COLLECTION, google_fixture, google_store, serve_google};
    let (client, listener) = google_fixture();
    let (conn, calendar) = google_store(&client, false);
    let event = filed(&conn, &calendar);
    let queued = format!("{}/inv-cal.ics", client.server);
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: queued.clone(),
            local_id: event.id.clone(),
            state: CREATED.into(),
            ..Default::default()
        },
    )
    .unwrap();
    let theirs = SERVER.replace(
        "END:VEVENT",
        "X-GOOGLE-CONFERENCE:https://meet.example.test/x\r\nEND:VEVENT",
    );
    let canonical = format!("{GOOGLE_COLLECTION}/google-own-id.ics");
    let received = serve_google(
        listener,
        vec![
            // Not at the queued name...
            ("404 Not Found", "".into(), "".into()),
            // ...but Google has the UID, under its own name...
            (
                "207 Multi-Status",
                "".into(),
                format!(
                    r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>{canonical}</d:href>
                <d:propstat><d:prop><c:calendar-data><![CDATA[{theirs}]]></c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
                </d:response></d:multistatus>"#
                ),
            ),
            // ...and hands over its copy.
            ("200 OK", "ETag: \"g1\"\r\n".into(), theirs.clone()),
        ],
    );
    let pending = store::pending(&conn, &calendar.id).unwrap().remove(0);
    let sent = push_write(&conn, &client, &calendar, &pending, &mut HashSet::new()).unwrap();
    assert!(matches!(sent, Sent::Done));
    assert_eq!(received.into_iter().count(), 3);

    let objects = store::pending(&conn, &calendar.id).unwrap();
    assert_eq!(objects.len(), 1);
    assert!(objects[0].url.ends_with(&canonical));
    assert_eq!(objects[0].state, CHANGED);
    assert_eq!(objects[0].etag, "\"g1\"");
    let answered = db::event(&conn, &event.id).unwrap().unwrap();
    assert_eq!(answered.invite_uid, "inv-cal");
    // What was filed here goes onto Google's copy, at its version.
    assert_eq!(answered.ics, event.ics);
    assert_eq!(db::all_events(&conn).unwrap().len(), 1);
}

#[test]
fn a_failed_fetch_of_googles_copy_leaves_the_create_to_try_again() {
    use super::super::tests::{GOOGLE_COLLECTION, google_fixture, google_store, serve_google};
    let (client, listener) = google_fixture();
    let (conn, calendar) = google_store(&client, false);
    let event = filed(&conn, &calendar);
    let queued = format!("{}/inv-cal.ics", client.server);
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: queued.clone(),
            local_id: event.id.clone(),
            state: CREATED.into(),
            ..Default::default()
        },
    )
    .unwrap();
    let canonical = format!("{GOOGLE_COLLECTION}/google-own-id.ics");
    let _received = serve_google(
        listener,
        vec![
            ("404 Not Found", "".into(), "".into()),
            (
                "207 Multi-Status",
                "".into(),
                format!(
                    r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>{canonical}</d:href>
                <d:propstat><d:prop><c:calendar-data><![CDATA[{SERVER}]]></c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
                </d:response></d:multistatus>"#
                ),
            ),
            ("500 Internal Server Error", "".into(), "".into()),
        ],
    );
    let pending = store::pending(&conn, &calendar.id).unwrap().remove(0);
    assert!(push_write(&conn, &client, &calendar, &pending, &mut HashSet::new()).is_err());
    let still = store::object(&conn, &calendar.id, &queued)
        .unwrap()
        .unwrap();
    assert_eq!(still.state, CREATED);
    assert_eq!(still.local_id, event.id);
}

#[test]
fn an_answer_changed_on_another_device_comes_in() {
    let conn = memory();
    let calendar = calendar(&conn);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    let event = filed(&conn, &calendar);
    let url = "https://dav.example.com/cal/inv-cal.ics";
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: url.into(),
            etag: "\"1\"".into(),
            local_id: event.id.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    let answered = |partstat: &str| super::super::Object {
        url: url.into(),
        etag: format!("\"{partstat}\""),
        ics: SERVER.replace(
            "END:VEVENT",
            &format!("ATTENDEE;PARTSTAT={partstat}:mailto:sam@example.org\r\nEND:VEVENT"),
        ),
    };
    // Still awaited there: the answer given here stays.
    apply_remote(&conn, &calendar, &answered("NEEDS-ACTION")).unwrap();
    assert_eq!(
        db::event(&conn, &event.id).unwrap().unwrap().response,
        "tentative"
    );

    apply_remote(&conn, &calendar, &answered("ACCEPTED")).unwrap();
    assert_eq!(
        db::event(&conn, &event.id).unwrap().unwrap().response,
        "accepted"
    );
    assert_eq!(
        db::invite_response(&conn, "acct", "inv-cal", 0)
            .unwrap()
            .unwrap()
            .response,
        "accepted"
    );
}

#[test]
fn taking_in_the_servers_copy_keeps_the_answer_and_notes_given_here() {
    let conn = memory();
    let calendar = calendar(&conn);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    let mut event = filed(&conn, &calendar);
    event.notes = "Bring slides".into();
    db::save_event(&conn, &event).unwrap();
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: "https://dav.example.com/cal/inv-cal.ics".into(),
            local_id: event.id.clone(),
            state: CREATED.into(),
            ..Default::default()
        },
    )
    .unwrap();
    // The server's copy, answered long ago and described by the organizer.
    let object = super::super::Object {
        url: "https://dav.example.com/cal/0f3c.ics".into(),
        etag: "\"1\"".into(),
        ics: SERVER.replace(
            "END:VEVENT",
            "DESCRIPTION:Agenda\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:sam@example.org\r\nEND:VEVENT",
        ),
    };
    apply_remote(&conn, &calendar, &object).unwrap();
    let taken = db::event(&conn, &event.id).unwrap().unwrap();
    assert_eq!(taken.response, "tentative");
    assert_eq!(taken.notes, "Bring slides");
    assert!(
        taken.ics.contains("DESCRIPTION:Bring slides"),
        "{}",
        taken.ics
    );
    assert_eq!(
        store::object(&conn, &calendar.id, &object.url)
            .unwrap()
            .unwrap()
            .state,
        CHANGED
    );
    assert_eq!(
        db::invite_response(&conn, "acct", "inv-cal", 0).unwrap(),
        None
    );
}

#[test]
fn googles_copy_gone_after_listing_leaves_the_create_queued() {
    use super::super::tests::{GOOGLE_COLLECTION, google_fixture, google_store, serve_google};
    let (client, listener) = google_fixture();
    let (conn, calendar) = google_store(&client, false);
    let event = filed(&conn, &calendar);
    let queued = format!("{}/inv-cal.ics", client.server);
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: queued.clone(),
            local_id: event.id.clone(),
            state: CREATED.into(),
            ..Default::default()
        },
    )
    .unwrap();
    let canonical = format!("{GOOGLE_COLLECTION}/google-own-id.ics");
    let _received = serve_google(
        listener,
        vec![
            ("404 Not Found", "".into(), "".into()),
            (
                "207 Multi-Status",
                "".into(),
                format!(
                    r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>{canonical}</d:href>
                <d:propstat><d:prop><c:calendar-data><![CDATA[{SERVER}]]></c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
                </d:response></d:multistatus>"#
                ),
            ),
            ("404 Not Found", "".into(), "".into()),
        ],
    );
    let pending = store::pending(&conn, &calendar.id).unwrap().remove(0);
    let sent = push_write(&conn, &client, &calendar, &pending, &mut HashSet::new()).unwrap();
    assert!(matches!(sent, Sent::Waiting));
    assert_eq!(
        store::object(&conn, &calendar.id, &queued)
            .unwrap()
            .unwrap()
            .state,
        CREATED
    );
}

#[test]
fn a_create_refused_for_the_servers_own_copy_takes_it_in_and_still_answers() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/cal/", listener.local_addr().unwrap());
    let client = Client::new(&base, "sam", "secret", None).unwrap();
    let conn = memory();
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    let calendar = store::reconcile_calendars(
        &conn,
        "dav-1",
        &[Calendar {
            url: base.clone(),
            name: "Work".into(),
            ..Default::default()
        }],
    )
    .unwrap()
    .remove(0);
    let event = filed(&conn, &calendar);
    let url = format!("{base}inv-cal.ics");
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: url.clone(),
            local_id: event.id.clone(),
            state: CREATED.into(),
            ..Default::default()
        },
    )
    .unwrap();
    let theirs = SERVER.replace(
        "END:VEVENT",
        "ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:sam@example.org\r\nEND:VEVENT",
    );
    let body = theirs.clone();
    std::thread::spawn(move || {
        for (status, headers, body) in [
            ("412 Precondition Failed", "", String::new()),
            ("200 OK", "ETag: \"s1\"\r\n", body),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            crate::test_support::read_http_request(&mut stream);
            write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
        }
    });
    let pending = store::pending(&conn, &calendar.id).unwrap().remove(0);
    let sent = push_write(&conn, &client, &calendar, &pending, &mut HashSet::new()).unwrap();
    assert!(matches!(sent, Sent::Conflict));
    let row = store::object(&conn, &calendar.id, &url).unwrap().unwrap();
    assert_eq!(row.state, CHANGED);
    assert_eq!(row.etag, "\"s1\"");
    let taken = db::event(&conn, &event.id).unwrap().unwrap();
    assert_eq!(taken.invite_uid, "inv-cal");
    assert_eq!(taken.response, "tentative");
}

#[test]
fn taking_in_the_servers_copy_keeps_dates_declined_here() {
    let conn = memory();
    let calendar = calendar(&conn);
    let mut event = filed(&conn, &calendar);
    event.ics = SERVER.replace(
        "END:VEVENT",
        "RRULE:FREQ=WEEKLY;COUNT=3\r\nEXDATE:20261015T180000Z\r\nEND:VEVENT",
    );
    event.recurring = true;
    db::save_event(&conn, &event).unwrap();
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: "https://dav.example.com/cal/inv-cal.ics".into(),
            local_id: event.id.clone(),
            state: CREATED.into(),
            ..Default::default()
        },
    )
    .unwrap();
    let object = super::super::Object {
        url: "https://dav.example.com/cal/0f3c.ics".into(),
        etag: "\"1\"".into(),
        ics: SERVER.replace("END:VEVENT", "RRULE:FREQ=WEEKLY;COUNT=3\r\nEND:VEVENT"),
    };
    apply_remote(&conn, &calendar, &object).unwrap();
    let taken = db::event(&conn, &event.id).unwrap().unwrap();
    assert!(
        taken.ics.contains("EXDATE:20261015T180000Z"),
        "{}",
        taken.ics
    );
}

#[test]
fn the_same_answer_to_a_newer_revision_is_kept_for_it() {
    let conn = memory();
    let calendar = calendar(&conn);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    let mut event = filed(&conn, &calendar);
    event.response = "accepted".into();
    db::save_event(&conn, &event).unwrap();
    db::record_invite_response(&conn, "acct", "inv-cal", 0, "accepted", 1).unwrap();
    let url = "https://dav.example.com/cal/inv-cal.ics";
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: url.into(),
            etag: "\"1\"".into(),
            local_id: event.id.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    let at = |sequence: i64| {
        super::super::Object {
            url: url.into(),
            etag: format!("\"{sequence}\""),
            ics: SERVER.replace(
                "END:VEVENT",
                &format!(
                    "SEQUENCE:{sequence}\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:sam@example.org\r\nEND:VEVENT"
                ),
            ),
        }
    };
    apply_remote(&conn, &calendar, &at(2)).unwrap();
    let recorded = |conn: &Connection| {
        db::invite_response(conn, "acct", "inv-cal", 0)
            .unwrap()
            .unwrap()
    };
    assert_eq!(recorded(&conn).sequence, 2);
    // An older copy does not take it back.
    db::record_invite_response(&conn, "acct", "inv-cal", 0, "tentative", 3).unwrap();
    apply_remote(
        &conn,
        &calendar,
        &super::super::Object {
            etag: "\"2b\"".into(),
            ics: at(2)
                .ics
                .replace("SUMMARY:Review (moved)", "SUMMARY:Review (again)"),
            ..at(2)
        },
    )
    .unwrap();
    assert_eq!(recorded(&conn).response, "tentative");
}

#[test]
fn a_revision_linking_applies_goes_up_to_the_server() {
    let conn = memory();
    let calendar = calendar(&conn);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    let answered = SERVER.replace(
        "END:VEVENT",
        "ATTENDEE;PARTSTAT=ACCEPTED:mailto:sam@example.org\r\nEND:VEVENT",
    );
    // The organizer's next revision is already in the mailbox.
    let revised = crate::calendar::parse_invite(
        &answered
            .replace("VERSION:2.0\r\n", "VERSION:2.0\r\nMETHOD:REQUEST\r\n")
            .replace(
                "SUMMARY:Review (moved)",
                "SUMMARY:Review (moved again)\r\nSEQUENCE:2",
            ),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO messages (account, folder, msg_id, uid, from_addr, thread_key, json)
             VALUES ('acct', 'INBOX', '7', 7, 'maya@example.com', 'msg:inv@x', ?1)",
        [serde_json::json!({ "message_id": "inv@x", "invite": revised }).to_string()],
    )
    .unwrap();
    let object = super::super::Object {
        url: "https://dav.example.com/cal/inv-cal.ics".into(),
        etag: "\"1\"".into(),
        ics: answered,
    };
    apply_remote(&conn, &calendar, &object).unwrap();
    let linked = db::all_events(&conn).unwrap().remove(0);
    assert_eq!(linked.title, "Review (moved again)");
    assert_eq!(
        store::object(&conn, &calendar.id, &object.url)
            .unwrap()
            .unwrap()
            .state,
        CHANGED
    );
}

#[test]
fn a_revision_not_answered_yet_goes_up_still_asking() {
    let conn = memory();
    let calendar = calendar(&conn);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    let mut event = filed(&conn, &calendar);
    event.ics = SERVER.replace(
        "END:VEVENT",
        "SEQUENCE:2\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:sam@example.org\r\nEND:VEVENT",
    );
    db::save_event(&conn, &event).unwrap();
    let answer = |conn: &Connection| {
        let sent = outgoing(conn, &event.id).unwrap().unwrap();
        crate::calendar::events::server_answer(conn, "acct", &sent)
    };
    // Answered at the first revision; the second was applied unasked.
    db::record_invite_response(&conn, "acct", "inv-cal", 0, "tentative", 1).unwrap();
    assert_eq!(answer(&conn), None);
    // Answered at the second: the answer goes up.
    db::record_invite_response(&conn, "acct", "inv-cal", 0, "tentative", 2).unwrap();
    assert_eq!(answer(&conn), Some(crate::calendar::Response::Tentative));
}

#[test]
fn taking_in_a_newer_revision_from_the_server_keeps_it() {
    let conn = memory();
    let calendar = calendar(&conn);
    let mut event = filed(&conn, &calendar);
    event.notes = "Bring slides".into();
    db::save_event(&conn, &event).unwrap();
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: "https://dav.example.com/cal/inv-cal.ics".into(),
            local_id: event.id.clone(),
            state: CREATED.into(),
            ..Default::default()
        },
    )
    .unwrap();
    let object = super::super::Object {
        url: "https://dav.example.com/cal/0f3c.ics".into(),
        etag: "\"1\"".into(),
        ics: SERVER.replace(
            "SUMMARY:Review (moved)",
            "SUMMARY:Review (moved again)\r\nSEQUENCE:3",
        ),
    };
    apply_remote(&conn, &calendar, &object).unwrap();
    let taken = db::event(&conn, &event.id).unwrap().unwrap();
    assert_eq!(taken.title, "Review (moved again)");
    assert_eq!(taken.response, "tentative");
    assert_eq!(taken.notes, "Bring slides");
    assert!(taken.ics.contains("DESCRIPTION:Bring slides"));
}

#[test]
fn an_unrelated_event_at_the_invitations_name_is_left_be() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/cal/", listener.local_addr().unwrap());
    let client = Client::new(&base, "sam", "secret", None).unwrap();
    let conn = memory();
    let calendar = store::reconcile_calendars(
        &conn,
        "dav-1",
        &[Calendar {
            url: base.clone(),
            name: "Work".into(),
            ..Default::default()
        }],
    )
    .unwrap()
    .remove(0);
    let event = filed(&conn, &calendar);
    let url = format!("{base}inv-cal.ics");
    store::save_object(
        &conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: url.clone(),
            local_id: event.id.clone(),
            state: CREATED.into(),
            ..Default::default()
        },
    )
    .unwrap();
    let unrelated = SERVER.replace("UID:inv-cal", "UID:lunch");
    std::thread::spawn(move || {
        for (status, headers, body) in [
            ("412 Precondition Failed", "", String::new()),
            ("200 OK", "ETag: \"u1\"\r\n", unrelated),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            crate::test_support::read_http_request(&mut stream);
            write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
        }
    });
    let pending = store::pending(&conn, &calendar.id).unwrap().remove(0);
    push_write(&conn, &client, &calendar, &pending, &mut HashSet::new()).unwrap();
    let kept = db::event(&conn, &event.id).unwrap().unwrap();
    assert_eq!(kept.calendar, "");
    assert!(kept.ics.contains("UID:inv-cal"));
    assert_eq!(db::all_events(&conn).unwrap().len(), 2);
    let row = store::object(&conn, &calendar.id, &url).unwrap().unwrap();
    assert_ne!(row.local_id, event.id);
    assert_eq!(row.state, "");
}
