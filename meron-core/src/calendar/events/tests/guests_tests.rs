use base64::Engine as _;

use super::*;
use crate::caldav::Scheduling;

fn mail_conn() -> Connection {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email, engine, sort_order)
         VALUES ('acct', 'sam@example.org', 'mail', 0), ('work', 'sam@work.example', 'mail', 1)",
        [],
    )
    .unwrap();
    conn
}

fn guest(addr: &str) -> Guest {
    Guest {
        addr: addr.into(),
        ..Default::default()
    }
}

fn meeting(guests: &[Guest]) -> EventInput {
    EventInput {
        guests: Some(guests.to_vec()),
        ..input("Review", OCT_1 + 9 * 3600, OCT_1 + 10 * 3600)
    }
}

/// The mail waiting, oldest first, each taken out: to whom, the subject, and
/// the calendar part, unfolded.
fn mail(conn: &Connection) -> Vec<(String, String, String)> {
    let mut stmt = conn
        .prepare("SELECT payload FROM scheduled_mail ORDER BY rowid")
        .unwrap();
    let out = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(|payload| {
            let payload: Value = serde_json::from_str(&payload.unwrap()).unwrap();
            let part = &payload["attachments"][0];
            assert_eq!(part["alternative"], true);
            let ics = base64::engine::general_purpose::STANDARD
                .decode(part["data"].as_str().unwrap())
                .unwrap();
            (
                payload["to"].as_str().unwrap().to_string(),
                payload["subject"].as_str().unwrap().to_string(),
                String::from_utf8(ics).unwrap().replace("\r\n ", ""),
            )
        })
        .collect();
    conn.execute("DELETE FROM scheduled_mail", []).unwrap();
    out
}

fn made(conn: &Connection, input: &EventInput) -> String {
    create_event(conn, input).unwrap()["event"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn dav(conn: &Connection, scheduling: Option<&Scheduling>) -> String {
    caldav::store::save_account(
        conn,
        &caldav::store::DavAccount {
            id: "dav-1".into(),
            username: "sam".into(),
            ..Default::default()
        },
    )
    .unwrap();
    if let Some(scheduling) = scheduling {
        caldav::store::set_scheduling(conn, "dav-1", scheduling).unwrap();
    }
    caldav::store::reconcile_calendars(
        conn,
        "dav-1",
        &[caldav::Calendar {
            url: "https://dav.example.com/cal/".into(),
            name: "Work".into(),
            ..Default::default()
        }],
    )
    .unwrap()
    .remove(0)
    .id
}

fn schedules() -> Scheduling {
    Scheduling {
        automatic: true,
        addresses: vec!["Sam@Example.org".into()],
    }
}

fn sequence(ics: &str) -> i64 {
    crate::calendar::parse_invite(ics).unwrap().sequence
}

#[test]
fn guests_are_invited_told_of_changes_and_told_it_is_off() {
    let conn = mail_conn();
    let maya = Guest {
        name: "Doe, Maya".into(),
        ..guest("maya@example.com")
    };
    let lee = Guest {
        optional: true,
        ..guest("lee@example.com")
    };
    let result = create_event(
        &conn,
        // The organizer and a repeat are left out.
        &meeting(&[
            maya.clone(),
            lee.clone(),
            guest("SAM@example.org"),
            lee.clone(),
        ]),
    )
    .unwrap();
    assert_eq!(result["mailed"], 1);
    let id = result["event"]["id"].as_str().unwrap().to_string();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].0,
        "\"Doe, Maya\" <maya@example.com>, lee@example.com"
    );
    assert_eq!(sent[0].1, "Invitation: Review");
    let invite = crate::calendar::parse_invite(&sent[0].2).unwrap();
    assert_eq!(invite.method, "request");
    assert_eq!(invite.organizer.addr, "sam@example.org");
    assert_eq!(invite.start, OCT_1 + 9 * 3600);
    let people: Vec<_> = invite
        .attendees
        .iter()
        .map(|a| {
            (
                a.name.as_str(),
                a.addr.as_str(),
                a.partstat.as_str(),
                a.optional,
            )
        })
        .collect();
    assert_eq!(
        people,
        [
            ("Doe, Maya", "maya@example.com", "needs-action", false),
            ("", "lee@example.com", "needs-action", true),
        ]
    );
    assert!(!sent[0].2.contains(MAILED_HERE));
    assert!(!sent[0].2.contains("SCHEDULE-AGENT"));
    let first = sequence(&sent[0].2);

    // Alerts are the user's own: nobody hears of them.
    let mut edit = meeting(&[maya.clone(), lee.clone()]);
    edit.alerts = Some(Some(vec![5]));
    assert!(update_event(&conn, &id, &edit).unwrap()["mailed"].is_null());
    // A caller that says nothing of guests leaves them.
    edit.guests = None;
    update_event(&conn, &id, &edit).unwrap();
    assert!(mail(&conn).is_empty());

    edit.location = "Room 4".into();
    update_event(&conn, &id, &edit).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1, "Updated invitation: Review");
    assert!(sent[0].2.contains("LOCATION:Room 4"));
    let second = sequence(&sent[0].2);
    assert!(second > first);

    // One out, one in: each hears only of that.
    edit.guests = Some(vec![maya.clone(), guest("noor@example.com")]);
    assert_eq!(update_event(&conn, &id, &edit).unwrap()["mailed"], 2);
    let sent = mail(&conn);
    assert_eq!(sent[0].0, "lee@example.com");
    assert_eq!(sent[0].1, "Cancelled: Review");
    assert!(sent[0].2.contains("METHOD:CANCEL"));
    assert!(sent[0].2.contains("STATUS:CANCELLED"));
    assert!(!sent[0].2.contains("maya@example.com"));
    assert!(sequence(&sent[0].2) > second);
    assert_eq!(sent[1].0, "noor@example.com");
    assert_eq!(sent[1].1, "Invitation: Review");

    delete_event(&conn, &id).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].0.contains("maya@example.com") && sent[0].0.contains("noor@example.com"));
    assert!(sent[0].2.contains("METHOD:CANCEL"));
}

#[test]
fn a_deletion_undone_in_time_tells_nobody() {
    let conn = mail_conn();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    let invited = sequence(&mail(&conn)[0].2);
    let restore = delete_event(&conn, &id).unwrap()["restore"].clone();
    let due: i64 = conn
        .query_row("SELECT send_at FROM scheduled_mail", [], |row| row.get(0))
        .unwrap();
    assert!(due > store::now_unix());
    restore_event(&conn, &restore).unwrap();
    assert!(mail(&conn).is_empty());

    // Told already: invited again, past the revision that said it was off.
    let restore = delete_event(&conn, &id).unwrap()["restore"].clone();
    let off = sequence(&mail(&conn)[0].2);
    assert!(off > invited);
    restore_event(&conn, &restore).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    assert!(sequence(&sent[0].2) > off);
}

#[test]
fn a_new_time_asks_everyone_again() {
    let conn = mail_conn();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    let mut event = store::event(&conn, &id).unwrap().unwrap();
    event.ics = event
        .ics
        .replace("\r\n ", "")
        .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED");
    store::save_event(&conn, &event).unwrap();
    mail(&conn);
    let answer = || {
        event_payload(&conn, &id, None).unwrap()["attendees"][0]["partstat"]
            .as_str()
            .unwrap()
            .to_string()
    };

    let mut edit = meeting(&[guest("maya@example.com")]);
    edit.title = "Design review".into();
    update_event(&conn, &id, &edit).unwrap();
    assert_eq!(answer(), "accepted");
    edit.start += 3600;
    edit.end += 3600;
    update_event(&conn, &id, &edit).unwrap();
    assert_eq!(answer(), "needs-action");
    assert_eq!(mail(&conn).len(), 2);
}

#[test]
fn the_account_invitations_come_from_is_chosen_once() {
    let conn = mail_conn();
    let mut input = meeting(&[guest("maya@example.com")]);
    input.send_from = "work".into();
    let id = made(&conn, &input);
    assert!(mail(&conn)[0].2.contains("mailto:sam@work.example"));
    let sender = guest_sender(&conn, &id, "", "acct").unwrap();
    assert_eq!(
        (sender.server, sender.account.as_str(), sender.from.as_str()),
        (false, "work", "sam@work.example")
    );
    // Its mail account gone, the event is still the user's to delete.
    conn.execute("DELETE FROM accounts WHERE id = 'work'", [])
        .unwrap();
    delete_event(&conn, &id).unwrap();
    assert!(mail(&conn).is_empty());
}

#[test]
fn nobody_is_invited_without_a_mail_account_or_at_a_bad_address() {
    let conn = conn();
    assert!(create_event(&conn, &meeting(&[guest("maya@example.com")])).is_err());
    assert!(create_event(&conn, &meeting(&[])).is_ok());
    let conn = mail_conn();
    for addr in [
        "",
        "maya",
        "maya@",
        "a@b@c",
        "a@example.com>\r\nBcc: x@example.com",
    ] {
        assert!(
            create_event(&conn, &meeting(&[guest(addr)])).is_err(),
            "{addr}"
        );
    }
    assert!(store::all_events(&conn).unwrap().is_empty());
    assert!(mail(&conn).is_empty());
}

#[test]
fn a_server_that_schedules_invites_by_itself() {
    let conn = mail_conn();
    let calendar = dav(&conn, None);
    let mut input = meeting(&[guest("maya@example.com")]);
    input.calendar = Some(calendar.clone());
    // Until it is known who would invite them, nobody is.
    assert!(create_event(&conn, &input).is_err());

    caldav::store::set_scheduling(&conn, "dav-1", &schedules()).unwrap();
    let id = made(&conn, &input);
    let event = store::event(&conn, &id).unwrap().unwrap();
    let ics = event.ics.replace("\r\n ", "");
    assert!(ics.contains("ORGANIZER") && ics.contains("mailto:Sam@Example.org"));
    assert!(ics.contains("mailto:maya@example.com"));
    assert!(!ics.contains("SCHEDULE-AGENT") && !ics.contains(MAILED_HERE));
    let object = caldav::store::object_for_event(&conn, &id)
        .unwrap()
        .unwrap();
    assert_eq!(object.state, caldav::store::CREATED);
    assert!(guest_sender(&conn, &id, &calendar, "").unwrap().server);

    // To this device, its server would call it off.
    input.calendar = Some(String::new());
    assert!(update_event(&conn, &id, &input).is_err());
    input.guests = Some(vec![]);
    update_event(&conn, &id, &input).unwrap();
    delete_event(&conn, &id).unwrap();
    assert!(mail(&conn).is_empty());
}

#[test]
fn a_server_that_does_not_schedule_leaves_it_to_this_app() {
    let conn = mail_conn();
    let calendar = dav(&conn, Some(&Scheduling::default()));
    let mut input = meeting(&[guest("maya@example.com")]);
    input.calendar = Some(calendar);
    let id = made(&conn, &input);
    let ics = store::event(&conn, &id).unwrap().unwrap().ics;
    assert!(ics.replace("\r\n ", "").contains("SCHEDULE-AGENT=CLIENT"));
    assert_eq!(mail(&conn).len(), 1);

    // Moved here, its guests come along and hear nothing.
    input.calendar = Some(String::new());
    update_event(&conn, &id, &input).unwrap();
    assert!(mail(&conn).is_empty());
    let details = event_payload(&conn, &id, None).unwrap();
    assert_eq!(details["attendees"][0]["addr"], "maya@example.com");
    assert!(details["organized_elsewhere"].is_null());
}

#[test]
fn someone_elses_event_keeps_its_guests() {
    let conn = mail_conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:theirs\r\nDTSTART:20261008T170000Z\r\n\
         DTEND:20261008T180000Z\r\nSUMMARY:Theirs\r\nORGANIZER:mailto:maya@example.com\r\n\
         ATTENDEE:mailto:sam@example.org\r\nX-MERON-MAILS-GUESTS:1\r\n\
         END:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    assert_eq!(
        event_payload(&conn, &id, None).unwrap()["organized_elsewhere"],
        true
    );
    let event = store::event(&conn, &id).unwrap().unwrap();
    let mut edit = input("Theirs, noted", event.start_at, event.end_at);
    edit.guests = Some(vec![guest("noor@example.com")]);
    assert!(update_event(&conn, &id, &edit).is_err());
    edit.guests = None;
    update_event(&conn, &id, &edit).unwrap();
    delete_event(&conn, &id).unwrap();
    assert!(mail(&conn).is_empty());
}

/// Maya's weekly meeting, and when its second date is.
fn weekly(conn: &Connection) -> (String, i64) {
    let mut series = meeting(&[guest("maya@example.com")]);
    series.repeat = "weekly".into();
    let id = made(conn, &series);
    mail(conn);
    (id, series.start + 7 * DAY)
}

#[test]
fn one_date_changed_reaches_the_guests_alone() {
    let conn = mail_conn();
    let (id, second) = weekly(&conn);
    replied(&conn, MAYA, &id, "ACCEPTED", (1, 10), None);
    let first = sequence(&store::event(&conn, &id).unwrap().unwrap().ics);
    let on_second = |title: &str, start: i64| EventInput {
        recurrence_id: Some(second),
        ..input(title, start, start + 3600)
    };
    // Renamed: the answer to it stands.
    update_event(&conn, &id, &on_second("Review, special", second)).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    let (to, subject, ics) = &sent[0];
    assert_eq!(to, "maya@example.com");
    assert_eq!(subject, "Updated invitation: Review, special");
    assert!(ics.contains("METHOD:REQUEST"));
    assert_eq!(ics.matches("BEGIN:VEVENT").count(), 1, "{ics}");
    assert!(ics.contains("RECURRENCE-ID"));
    assert!(!ics.contains("RRULE") && !ics.contains("X-MERON"), "{ics}");
    assert!(ics.contains("PARTSTAT=ACCEPTED"), "{ics}");
    assert_eq!(sequence(ics), first + 1);
    assert_eq!(answer(&conn, &id, Some(second)), "accepted");
    // Saved as it is: nobody hears of it.
    update_event(&conn, &id, &on_second("Review, special", second)).unwrap();
    assert!(mail(&conn).is_empty());

    // Moved: asked again, about that date only.
    update_event(&conn, &id, &on_second("Review, special", second + 3600)).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    let asked = sequence(&sent[0].2);
    assert_eq!(asked, first + 2);
    assert!(sent[0].2.contains("PARTSTAT=NEEDS-ACTION"), "{}", sent[0].2);
    assert_eq!(answer(&conn, &id, Some(second)), "needs-action");
    assert_eq!(answer(&conn, &id, Some(second + 7 * DAY)), "accepted");
    replied(&conn, MAYA, &id, "ACCEPTED", (first, 90), Some(second));
    assert_eq!(answer(&conn, &id, Some(second)), "needs-action");
    replied(&conn, MAYA, &id, "DECLINED", (asked, 50), Some(second));
    assert_eq!(answer(&conn, &id, Some(second)), "declined");
    // Someone invited later gets the series, that date as it is.
    let event = store::event(&conn, &id).unwrap().unwrap();
    let both = EventInput {
        guests: Some(vec![guest("maya@example.com"), guest("noor@example.com")]),
        repeat: "weekly".into(),
        ..input("Review", event.start_at, event.end_at)
    };
    update_event(&conn, &id, &both).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "noor@example.com");
    assert_eq!(sent[0].2.matches("BEGIN:VEVENT").count(), 2);
}

#[test]
fn one_date_dropped_is_cancelled_alone_unless_undone_in_time() {
    let conn = mail_conn();
    let (id, second) = weekly(&conn);
    let dropped = delete_occurrence(&conn, &id, second).unwrap();
    assert_eq!(dropped["mailed"], 1);
    let waits: i64 = conn
        .query_row("SELECT send_at FROM scheduled_mail", [], |row| row.get(0))
        .unwrap();
    assert!(waits > store::now_unix() + 5);
    restore_event(&conn, &dropped["restore"]).unwrap();
    assert!(mail(&conn).is_empty());

    let dropped = delete_occurrence(&conn, &id, second).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    let (_, subject, ics) = &sent[0];
    assert_eq!(subject, "Cancelled: Review");
    assert!(ics.contains("METHOD:CANCEL") && ics.contains("RECURRENCE-ID"));
    assert!(!ics.contains("RRULE"), "{ics}");
    let invite = crate::calendar::parse_invite(ics).unwrap();
    assert_eq!((invite.recurrence_id, invite.start), (second, second));
    assert_eq!(invite.end, second + 3600);
    // Undone after they heard: asked to it again, by a later revision.
    restore_event(&conn, &dropped["restore"]).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].2.contains("METHOD:REQUEST") && sent[0].2.contains("RECURRENCE-ID"));
    assert!(sequence(&sent[0].2) > sequence(ics));
    // Put back as the series has it, not as a change of its own.
    let event = store::event(&conn, &id).unwrap().unwrap();
    assert!(!event.ics.contains("RECURRENCE-ID"), "{}", event.ics);
}

#[test]
fn an_all_day_date_is_told_as_a_day() {
    let conn = mail_conn();
    let mut series = meeting(&[guest("maya@example.com")]);
    (series.start, series.end) = (OCT_1, OCT_1 + DAY);
    series.all_day = true;
    series.repeat = "daily".into();
    let id = made(&conn, &series);
    mail(&conn);
    delete_occurrence(&conn, &id, OCT_1 + DAY).unwrap();
    let ics = &mail(&conn)[0].2;
    assert!(ics.contains("RECURRENCE-ID;VALUE=DATE:20261002"), "{ics}");
}

#[test]
fn a_copy_in_a_file_mails_nobody() {
    let mut conn = mail_conn();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    mail(&conn);
    let file = crate::calendar::transfer::export(&conn, Some(&id), "").unwrap();
    assert!(!file.contains(MAILED_HERE));
    assert!(file.contains("maya@example.com"));
    store::delete_event(&conn, &id).unwrap();
    let marked = file.replace("END:VEVENT", "X-MERON-MAILS-GUESTS:1\r\nEND:VEVENT");
    crate::calendar::transfer::import(&mut conn, &marked, "", false).unwrap();
    let copy = store::all_events(&conn).unwrap().remove(0);
    delete_event(&conn, &copy.id).unwrap();
    assert!(mail(&conn).is_empty());
}

#[test]
fn a_google_calendar_organizes_as_itself() {
    let conn = mail_conn();
    caldav::store::save_account(
        &conn,
        &caldav::store::DavAccount {
            id: "dav-1".into(),
            username: "sam@example.org".into(),
            google: true,
            ..Default::default()
        },
    )
    .unwrap();
    let calendars =
        ["sam%40example.org", "team%40group.calendar.google.com"].map(|id| caldav::Calendar {
            url: format!("https://apidata.googleusercontent.com/caldav/v2/{id}/events"),
            ..Default::default()
        });
    let calendars = caldav::store::reconcile_calendars(&conn, "dav-1", &calendars).unwrap();
    for (calendar, organizer) in calendars
        .iter()
        .zip(["sam@example.org", "team@group.calendar.google.com"])
    {
        let mut input = meeting(&[guest("maya@example.com")]);
        input.calendar = Some(calendar.id.clone());
        let id = made(&conn, &input);
        let details = event_payload(&conn, &id, None).unwrap();
        assert_eq!(details["organizer"]["addr"], organizer);
        assert!(details["organized_elsewhere"].is_null());
    }
    assert!(mail(&conn).is_empty());
}

/// Maya's reply, downloaded into `folder` from `from`: `sequence` is the
/// revision it answers, `stamp` orders the replies, `date` names one date.
fn replied(
    conn: &Connection,
    (folder, from): (&str, &str),
    uid: &str,
    answer: &str,
    (sequence, stamp): (i64, i64),
    date: Option<i64>,
) {
    let utc = |at: i64| {
        chrono::DateTime::from_timestamp(at, 0)
            .unwrap()
            .format("%Y%m%dT%H%M%SZ")
            .to_string()
    };
    let date = date
        .map(|at| format!("RECURRENCE-ID:{}\r\n", utc(at)))
        .unwrap_or_default();
    let ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:{uid}\r\n\
         DTSTAMP:{}\r\nDTSTART:{}\r\nSEQUENCE:{sequence}\r\n{date}\
         ORGANIZER:mailto:sam@example.org\r\n\
         ATTENDEE;PARTSTAT={answer}:mailto:Maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        utc(OCT_1 + stamp),
        utc(OCT_1),
    );
    let invite = crate::calendar::parse_invite(&ics).unwrap();
    record_answer(conn, "acct", folder, from, &invite).unwrap();
}

const MAYA: (&str, &str) = ("INBOX", "maya@example.com");

/// What Maya answered, as the event's details show it.
fn answer(conn: &Connection, id: &str, date: Option<i64>) -> String {
    event_payload(conn, id, date).unwrap()["attendees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|attendee| attendee["addr"] == "maya@example.com")
        .unwrap()["partstat"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn a_guests_latest_answer_is_kept_whatever_order_it_is_read_in() {
    let conn = mail_conn();
    let id = made(
        &conn,
        &meeting(&[guest("maya@example.com"), guest("noor@example.com")]),
    );
    let first = sequence(&mail(&conn)[0].2);
    replied(&conn, MAYA, &id, "TENTATIVE", (first, 20), None);
    assert_eq!(answer(&conn, &id, None), "tentative");
    replied(&conn, MAYA, &id, "DECLINED", (first, 10), None);
    assert_eq!(answer(&conn, &id, None), "tentative");
    replied(&conn, MAYA, &id, "ACCEPTED", (first, 30), None);
    assert_eq!(answer(&conn, &id, None), "accepted");
    // An answer coming in mails nobody, and the others are told nothing of
    // how it is kept.
    assert!(mail(&conn).is_empty());
    let event = store::event(&conn, &id).unwrap().unwrap();
    let renamed = EventInput {
        guests: None,
        ..input("Review, renamed", event.start_at, event.end_at)
    };
    update_event(&conn, &id, &renamed).unwrap();
    assert_eq!(answer(&conn, &id, None), "accepted");
    let sent = mail(&conn);
    assert!(!sent[0].2.contains("X-MERON"), "{}", sent[0].2);
    // Renamed, not moved: an answer to the revision before still counts.
    replied(&conn, MAYA, &id, "DECLINED", (first, 40), None);
    assert_eq!(answer(&conn, &id, None), "declined");
}

#[test]
fn an_answer_is_only_a_guests_own_and_only_to_this_apps_invitation() {
    let conn = mail_conn();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    for from in [
        ("INBOX", "mallory@example.com"),
        ("INBOX", ""),
        ("Junk", "maya@example.com"),
    ] {
        replied(&conn, from, &id, "DECLINED", (9, 10), None);
        assert_eq!(answer(&conn, &id, None), "needs-action", "{from:?}");
    }
    // The calendar's own server hears from the guests of an event it invited
    // them to.
    let conn = mail_conn();
    let calendar = dav(&conn, Some(&schedules()));
    let mut input = meeting(&[guest("maya@example.com")]);
    input.calendar = Some(calendar);
    let id = made(&conn, &input);
    let uid = caldav::ics::uid_of(&store::event(&conn, &id).unwrap().unwrap().ics).unwrap();
    replied(&conn, MAYA, &uid, "DECLINED", (9, 10), None);
    assert_eq!(answer(&conn, &id, None), "needs-action");
}

#[test]
fn an_answer_to_the_old_time_does_not_count_for_the_new_one() {
    let conn = mail_conn();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    let first = sequence(&mail(&conn)[0].2);
    replied(&conn, MAYA, &id, "ACCEPTED", (first, 10), None);
    let event = store::event(&conn, &id).unwrap().unwrap();
    let later = input("Review", event.start_at + 3600, event.end_at + 3600);
    update_event(&conn, &id, &later).unwrap();
    let second = sequence(&mail(&conn)[0].2);
    assert!(second > first);
    // The first answer read again, and one written before the change was seen.
    replied(&conn, MAYA, &id, "ACCEPTED", (first, 10), None);
    replied(&conn, MAYA, &id, "ACCEPTED", (first, 99), None);
    assert_eq!(answer(&conn, &id, None), "needs-action");
    replied(&conn, MAYA, &id, "ACCEPTED", (second, 50), None);
    assert_eq!(answer(&conn, &id, None), "accepted");
}

#[test]
fn one_date_of_a_series_can_be_answered_on_its_own() {
    let conn = mail_conn();
    let mut series = meeting(&[guest("maya@example.com")]);
    series.repeat = "weekly".into();
    let id = made(&conn, &series);
    let first = sequence(&mail(&conn)[0].2);
    let (second, third) = (series.start + 7 * DAY, series.start + 14 * DAY);
    replied(&conn, MAYA, &id, "ACCEPTED", (first, 10), None);
    replied(&conn, MAYA, &id, "DECLINED", (first, 20), Some(second));
    // Not a date of the series.
    replied(&conn, MAYA, &id, "DECLINED", (first, 20), Some(second + 60));
    assert_eq!(answer(&conn, &id, Some(second)), "declined");
    assert_eq!(answer(&conn, &id, Some(third)), "accepted");
    assert_eq!(answer(&conn, &id, None), "accepted");
    // Answering the series after that answers every date of it.
    replied(&conn, MAYA, &id, "TENTATIVE", (first, 30), None);
    assert_eq!(answer(&conn, &id, Some(second)), "tentative");
    // No trace of it in a file.
    let event = store::event(&conn, &id).unwrap().unwrap();
    assert!(event.ics.contains("X-MERON-DATE-ANSWERS"));
    let file = crate::calendar::transfer::export(&conn, Some(&id), "").unwrap();
    assert!(!format!("{file:?}").contains("X-MERON"), "{file:?}");
}

#[test]
fn an_answer_in_a_synced_calendar_goes_up_and_one_read_early_is_found() {
    let conn = mail_conn();
    let calendar = dav(&conn, Some(&Scheduling::default()));
    let mut input = meeting(&[guest("maya@example.com")]);
    input.calendar = Some(calendar);
    let id = made(&conn, &input);
    let event = store::event(&conn, &id).unwrap().unwrap();
    let uid = caldav::ics::uid_of(&event.ics).unwrap();
    conn.execute("UPDATE dav_objects SET state = ''", [])
        .unwrap();
    replied(&conn, MAYA, &uid, "ACCEPTED", (1, 10), None);
    assert_eq!(answer(&conn, &id, None), "accepted");
    let state = caldav::store::object_for_event(&conn, &id)
        .unwrap()
        .unwrap()
        .state;
    assert_eq!(state, caldav::store::CHANGED);

    // Read before the event was here: the mail is looked up again.
    let unanswered = CalendarEvent {
        ics: event.ics.clone(),
        ..store::event(&conn, &id).unwrap().unwrap()
    };
    store::save_event(&conn, &unanswered).unwrap();
    let ics = format!(
        "BEGIN:VCALENDAR\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20261001T090000Z\r\n\
         ATTENDEE;PARTSTAT=DECLINED:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    let invite = serde_json::to_string(&crate::calendar::parse_invite(&ics).unwrap()).unwrap();
    conn.execute(
        "INSERT INTO messages (account, folder, uid, msg_id, from_addr, json)
         VALUES ('acct', 'INBOX', 7, '<r@example.com>', 'maya@example.com', json_object('invite', json(?1)))",
        [invite],
    )
    .unwrap();
    record_downloaded_answers(&conn, &unanswered).unwrap();
    assert_eq!(answer(&conn, &id, None), "declined");
}

#[test]
fn someone_invited_again_gets_a_later_revision_than_the_cancellation() {
    let conn = mail_conn();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    let first = sequence(&mail(&conn)[0].2);
    replied(&conn, MAYA, &id, "DECLINED", (first, 10), None);
    update_event(&conn, &id, &meeting(&[])).unwrap();
    let off = sequence(&mail(&conn)[0].2);
    update_event(&conn, &id, &meeting(&[guest("maya@example.com")])).unwrap();
    let sent = mail(&conn);
    assert!(sent[0].1.starts_with("Invitation"));
    assert!(sequence(&sent[0].2) > off);
    // What she answered before is over, its mail read again or not.
    replied(&conn, MAYA, &id, "DECLINED", (first, 10), None);
    assert_eq!(answer(&conn, &id, None), "needs-action");
}

#[test]
fn a_guest_hears_when_they_are_needed_or_no_more() {
    let conn = mail_conn();
    let id = made(
        &conn,
        &meeting(&[guest("maya@example.com"), guest("noor@example.com")]),
    );
    mail(&conn);
    let optional = Guest {
        optional: true,
        ..guest("maya@example.com")
    };
    update_event(&conn, &id, &meeting(&[optional, guest("noor@example.com")])).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "maya@example.com");
    assert!(sent[0].1.starts_with("Updated"));
    assert!(sent[0].2.contains("OPT-PARTICIPANT"));
}

#[test]
fn an_answer_that_leaves_out_the_time_counts() {
    let conn = mail_conn();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    let ics = format!(
        "BEGIN:VCALENDAR\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:{id}\r\n\
         DTSTAMP:20261001T090000Z\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:maya@example.com\r\n\
         END:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    let invite = crate::calendar::parse_invite(&ics).unwrap();
    record_answer(&conn, "acct", "INBOX", "maya@example.com", &invite).unwrap();
    assert_eq!(answer(&conn, &id, None), "accepted");
    let request = ics.replace("REPLY", "REQUEST");
    assert!(crate::calendar::parse_invite(&request).is_none());
}

#[test]
fn an_account_without_an_address_invites_from_its_login() {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email, engine, sort_order, config)
         VALUES ('name', '', 'mail', 0, '{\"user\":\"sam\"}'),
                ('acct', '', 'mail', 1, '{\"user\":\"sam@example.org\"}')",
        [],
    )
    .unwrap();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    assert!(mail(&conn)[0].2.contains("mailto:sam@example.org"));
    let sender = guest_sender(&conn, &id, "", "").unwrap();
    assert_eq!((sender.account.as_str(), sender.invited), ("acct", true));
    assert!(!guest_sender(&conn, "", "", "").unwrap().invited);
}

#[test]
fn an_answer_without_a_revision_goes_by_when_it_was_written() {
    let conn = mail_conn();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    let reply = |answer: &str, at: i64| {
        let at = chrono::DateTime::from_timestamp(at, 0).unwrap();
        let ics = format!(
            "BEGIN:VCALENDAR\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:{id}\r\nDTSTAMP:{}\r\n\
             ATTENDEE;PARTSTAT={answer}:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
            at.format("%Y%m%dT%H%M%SZ"),
        );
        let invite = crate::calendar::parse_invite(&ics).unwrap();
        record_answer(&conn, "acct", "INBOX", "maya@example.com", &invite).unwrap();
    };
    let now = store::now_unix();
    reply("ACCEPTED", now - 100);
    assert_eq!(answer(&conn, &id, None), "accepted");
    let event = store::event(&conn, &id).unwrap().unwrap();
    let later = input("Review", event.start_at + 3600, event.end_at + 3600);
    update_event(&conn, &id, &later).unwrap();
    reply("ACCEPTED", now - 100);
    assert_eq!(answer(&conn, &id, None), "needs-action");
    reply("TENTATIVE", now + 200);
    reply("ACCEPTED", now + 100);
    assert_eq!(answer(&conn, &id, None), "tentative");
}

#[test]
fn naming_the_marker_in_a_text_mails_nobody() {
    let conn = mail_conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:mine\r\nDTSTART:20261008T170000Z\r\n\
         DTEND:20261008T180000Z\r\nSUMMARY:Mine\r\nORGANIZER:mailto:sam@example.org\r\n\
         ATTENDEE:mailto:maya@example.com\r\nDESCRIPTION:X-MERON-MAILS-GUESTS:1\r\n\
         END:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    delete_event(&conn, &id).unwrap();
    assert!(mail(&conn).is_empty());
}

#[test]
fn a_meeting_moved_to_another_calendar_keeps_who_invites() {
    let conn = mail_conn();
    let calendar = dav(&conn, Some(&Scheduling::default()));
    let mut input = meeting(&[guest("maya@example.com")]);
    input.send_from = "work".into();
    let id = made(&conn, &input);
    let sender = guest_sender(&conn, &id, &calendar, "").unwrap();
    assert_eq!(sender.account, "work");
}

#[test]
fn guests_of_a_meeting_from_a_file_are_not_invited_again() {
    let conn = mail_conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:mine\r\nDTSTART:20261008T170000Z\r\n\
         DTEND:20261008T180000Z\r\nSUMMARY:Mine\r\nORGANIZER:mailto:sam@example.org\r\n\
         ATTENDEE;PARTSTAT=ACCEPTED:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    conn.execute("UPDATE events SET calendar = ''", []).unwrap();
    let event = store::event(&conn, &id).unwrap().unwrap();
    let both = EventInput {
        guests: Some(vec![guest("maya@example.com"), guest("noor@example.com")]),
        ..input("Mine", event.start_at, event.end_at)
    };
    // Moved, nobody asks Maya again: her answer stays.
    let moved = EventInput {
        guests: None,
        ..input("Mine", event.start_at + 3600, event.end_at + 3600)
    };
    update_event(&conn, &id, &moved).unwrap();
    assert_eq!(answer(&conn, &id, None), "accepted");
    assert!(mail(&conn).is_empty());
    // It names who organizes it: invitations come from there, and say so.
    assert_eq!(
        guest_sender(&conn, &id, "", "work").unwrap().account,
        "acct"
    );
    let both = EventInput {
        send_from: "work".into(),
        start: event.start_at + 3600,
        end: event.end_at + 3600,
        ..both
    };
    update_event(&conn, &id, &both).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "noor@example.com");
}

#[test]
fn guests_of_a_meeting_from_a_file_hear_of_a_new_time_once_mailed_here() {
    let conn = mail_conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:mine\r\nDTSTART:20261008T170000Z\r\n\
         DTEND:20261008T180000Z\r\nSUMMARY:Mine\r\nORGANIZER:mailto:sam@example.org\r\n\
         ATTENDEE;PARTSTAT=ACCEPTED:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    conn.execute("UPDATE events SET calendar = ''", []).unwrap();
    let event = store::event(&conn, &id).unwrap().unwrap();
    let both = EventInput {
        guests: Some(vec![guest("maya@example.com"), guest("noor@example.com")]),
        ..input("Mine", event.start_at + 3600, event.end_at + 3600)
    };
    update_event(&conn, &id, &both).unwrap();
    let to: Vec<String> = mail(&conn).into_iter().map(|(to, _, _)| to).collect();
    assert_eq!(to, ["noor@example.com", "maya@example.com"]);
}

#[test]
fn an_organizer_no_mail_account_has_gives_way_to_who_mails() {
    let conn = mail_conn();
    let calendar = dav(&conn, Some(&Scheduling::default()));
    let mut input = meeting(&[]);
    input.calendar = Some(calendar);
    let id = made(&conn, &input);
    let login: String = conn
        .query_row("SELECT username FROM dav_accounts", [], |row| row.get(0))
        .unwrap();
    conn.execute(
        "UPDATE accounts SET email = 'other@example.net' WHERE id = 'acct'",
        [],
    )
    .unwrap();
    let mut event = store::event(&conn, &id).unwrap().unwrap();
    event.ics = event.ics.replace(
        "END:VEVENT",
        &format!("ORGANIZER:mailto:{login}\r\nATTENDEE:mailto:{login}\r\nEND:VEVENT"),
    );
    store::save_event(&conn, &event).unwrap();
    input.guests = Some(vec![guest("maya@example.com")]);
    update_event(&conn, &id, &input).unwrap();
    let sent = mail(&conn);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].2.contains(&login), "{}", sent[0].2);
}

#[test]
fn a_meeting_back_on_after_guests_heard_asks_them_anew() {
    let conn = mail_conn();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    let first = sequence(&mail(&conn)[0].2);
    replied(&conn, MAYA, &id, "ACCEPTED", (first, 10), None);
    let deleted = delete_event(&conn, &id).unwrap();
    let off = sequence(&mail(&conn)[0].2);
    restore_event(&conn, &deleted["restore"]).unwrap();
    assert!(sequence(&mail(&conn)[0].2) > off);
    replied(&conn, MAYA, &id, "DECLINED", (off, 20), None);
    assert_eq!(answer(&conn, &id, None), "needs-action");
}

#[test]
fn an_answer_about_another_event_in_the_same_mail_is_not_this_ones() {
    let conn = mail_conn();
    let id = made(&conn, &meeting(&[guest("maya@example.com")]));
    let part = |uid: &str, answer: &str, hour: i64| {
        format!(
            "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20261001T{hour:02}0000Z\r\n\
             ATTENDEE;PARTSTAT={answer}:mailto:maya@example.com\r\nEND:VEVENT\r\n"
        )
    };
    let ics = format!(
        "BEGIN:VCALENDAR\r\nMETHOD:REPLY\r\n{}{}END:VCALENDAR\r\n",
        part(&id, "ACCEPTED", 9),
        part("another", "DECLINED", 10),
    );
    let invite = crate::calendar::parse_invite(&ics).unwrap();
    record_answer(&conn, "acct", "INBOX", "maya@example.com", &invite).unwrap();
    assert_eq!(answer(&conn, &id, None), "accepted");
}

#[test]
fn a_date_with_guests_of_its_own_keeps_them_through_the_series() {
    let guests = |addrs: &[&str]| addrs.iter().map(|addr| guest(addr)).collect::<Vec<_>>();
    let after = super::super::guests::on_date(
        &guests(&["maya@example.com", "alone@example.com"]),
        &guests(&["maya@example.com", "noor@example.com"]),
        &guests(&["noor@example.com", "lee@example.com"]),
    );
    // Maya left the series, Noor was never on this date, Lee is new.
    assert_eq!(after, guests(&["alone@example.com", "lee@example.com"]));
}

#[test]
fn moving_one_date_leaves_late_answers_to_the_others() {
    let conn = mail_conn();
    let (id, second) = weekly(&conn);
    let moved = EventInput {
        recurrence_id: Some(second),
        ..input("Review", second + 3600, second + 7200)
    };
    update_event(&conn, &id, &moved).unwrap();
    let reply = |date: Option<i64>| {
        let utc = |at: i64| {
            let at = chrono::DateTime::from_timestamp(at, 0).unwrap();
            at.format("%Y%m%dT%H%M%SZ").to_string()
        };
        let date = date
            .map(|at| format!("RECURRENCE-ID:{}\r\n", utc(at)))
            .unwrap_or_default();
        let ics = format!(
            "BEGIN:VCALENDAR\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:{id}\r\nDTSTAMP:{}\r\n{date}\
             ATTENDEE;PARTSTAT=ACCEPTED:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
            utc(store::now_unix() - 100),
        );
        let invite = crate::calendar::parse_invite(&ics).unwrap();
        record_answer(&conn, "acct", "INBOX", "maya@example.com", &invite).unwrap();
    };
    reply(Some(second));
    reply(None);
    assert_eq!(answer(&conn, &id, Some(second)), "needs-action");
    assert_eq!(answer(&conn, &id, None), "accepted");
}

#[test]
fn a_date_changed_on_a_server_that_invites_names_its_guests() {
    let conn = mail_conn();
    let calendar = dav(&conn, Some(&schedules()));
    let mut series = meeting(&[guest("maya@example.com")]);
    series.calendar = Some(calendar);
    series.repeat = "weekly".into();
    let id = made(&conn, &series);
    let mut event = store::event(&conn, &id).unwrap().unwrap();
    event.ics = event
        .ics
        .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED");
    store::save_event(&conn, &event).unwrap();
    let second = series.start + 7 * DAY;
    let on_second = |title: &str, start: i64| EventInput {
        recurrence_id: Some(second),
        ..input(title, start, start + 3600)
    };
    update_event(&conn, &id, &on_second("Special", second)).unwrap();
    let ics = store::event(&conn, &id).unwrap().unwrap().ics;
    assert_eq!(ics.matches("ORGANIZER").count(), 2, "{ics}");
    assert_eq!(answer(&conn, &id, Some(second)), "accepted");
    update_event(&conn, &id, &on_second("Special", second + 3600)).unwrap();
    assert_eq!(answer(&conn, &id, Some(second)), "needs-action");
    assert_eq!(answer(&conn, &id, None), "accepted");
    assert!(mail(&conn).is_empty());
}
