use super::*;

#[test]
fn a_synced_custom_repeat_is_kept_or_dropped_on_purpose() {
    let conn = conn();
    let id = synced_custom_repeat(&conn);
    let event = store::event(&conn, &id).unwrap().unwrap();
    assert!(event.recurring);
    assert_eq!(event.rrule, "");
    let edit = |repeat: &str, title: &str| EventInput {
        title: title.into(),
        start: event.start_at,
        end: event.end_at,
        repeat: repeat.into(),
        ..Default::default()
    };

    update_event(&conn, &id, &edit(CUSTOM_REPEAT, "Daily sync")).unwrap();
    let kept = store::event(&conn, &id).unwrap().unwrap();
    assert!(kept.recurring);
    assert!(kept.ics.contains("RRULE:FREQ=MONTHLY;BYDAY=-1MO,-2WE"));
    assert!(kept.ics.contains("SUMMARY:Daily sync"));
    let object = crate::caldav::store::object_for_event(&conn, &id)
        .unwrap()
        .unwrap();
    assert_eq!(object.state, crate::caldav::store::CHANGED);

    update_event(&conn, &id, &edit("", "Daily sync")).unwrap();
    let once = store::event(&conn, &id).unwrap().unwrap();
    assert!(!once.recurring);
    assert!(!once.ics.contains("RRULE"));
}

#[test]
fn a_read_only_calendar_refuses_edits() {
    let conn = conn();
    let id = synced_custom_repeat(&conn);
    conn.execute("UPDATE dav_calendars SET read_only = 1", [])
        .unwrap();
    let event = store::event(&conn, &id).unwrap().unwrap();
    let input = EventInput {
        title: "Mine now".into(),
        start: event.start_at,
        end: event.end_at,
        repeat: CUSTOM_REPEAT.into(),
        ..Default::default()
    };
    assert!(update_event(&conn, &id, &input).is_err());
    assert!(delete_event(&conn, &id).is_err());
    assert_eq!(store::event(&conn, &id).unwrap().unwrap().title, "Standup");
}

#[test]
fn events_move_between_calendars() {
    let conn = conn();
    let id = synced_custom_repeat(&conn);
    let home = store::event(&conn, &id).unwrap().unwrap().calendar;
    let other = crate::caldav::store::reconcile_calendars(
        &conn,
        "dav-1",
        &[
            crate::caldav::Calendar {
                url: "https://dav.example.com/cal/".into(),
                name: "Work".into(),
                ..Default::default()
            },
            crate::caldav::Calendar {
                url: "https://dav.example.com/home/".into(),
                name: "Home".into(),
                ..Default::default()
            },
        ],
    )
    .unwrap()
    .into_iter()
    .find(|c| c.id != home)
    .unwrap();
    let event = store::event(&conn, &id).unwrap().unwrap();
    let to = |calendar: &str, repeat: &str| EventInput {
        title: "Standup".into(),
        start: event.start_at,
        end: event.end_at,
        repeat: repeat.into(),
        calendar: Some(calendar.into()),
        ..Default::default()
    };

    // A rule this device cannot keep stops it leaving its server.
    assert!(update_event(&conn, &id, &to("", CUSTOM_REPEAT)).is_err());

    // To another synced calendar: deleted from one, created in the other,
    // same UID, rule intact.
    update_event(&conn, &id, &to(&other.id, CUSTOM_REPEAT)).unwrap();
    let moved = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!(moved.calendar, other.id);
    assert!(moved.ics.contains("UID:standup") && moved.ics.contains("BYDAY=-1MO,-2WE"));
    let left = crate::caldav::store::pending(&conn, &home).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].state, crate::caldav::store::DELETED);
    assert_eq!(left[0].local_id, "");
    let arrived = crate::caldav::store::object_for_event(&conn, &id)
        .unwrap()
        .unwrap();
    assert_eq!(arrived.calendar, other.id);
    assert_eq!(arrived.state, crate::caldav::store::CREATED);
    assert_eq!(arrived.url, "https://dav.example.com/home/standup.ics");

    // To this device, once it repeats by a rule the editor names. Never sent
    // to the second calendar, it simply is not.
    update_event(&conn, &id, &to("", "weekly")).unwrap();
    let local = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!((local.calendar.as_str(), local.ics.as_str()), ("", ""));
    assert_eq!(local.rrule, "weekly");
    assert!(
        crate::caldav::store::object_for_event(&conn, &id)
            .unwrap()
            .is_none()
    );
    assert!(
        crate::caldav::store::pending(&conn, &other.id)
            .unwrap()
            .is_empty()
    );

    // And back out to a synced calendar as a new object.
    update_event(&conn, &id, &to(&home, "weekly")).unwrap();
    let synced = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!(synced.calendar, home);
    assert!(synced.ics.contains("RRULE:FREQ=WEEKLY"));
    assert_eq!(
        crate::caldav::store::object_for_event(&conn, &id)
            .unwrap()
            .unwrap()
            .state,
        crate::caldav::store::CREATED
    );
    // An edit that names no calendar leaves it where it is.
    update_event(
        &conn,
        &id,
        &EventInput {
            calendar: None,
            ..to("", "weekly")
        },
    )
    .unwrap();
    assert_eq!(store::event(&conn, &id).unwrap().unwrap().calendar, home);
}

#[test]
fn a_stale_editor_keeps_what_the_server_changed_since() {
    let conn = conn();
    let id = synced_custom_repeat(&conn);
    let opened = store::event(&conn, &id).unwrap().unwrap();
    let shown = EventInput {
        title: opened.title.clone(),
        location: opened.location.clone(),
        start: opened.start_at,
        end: opened.end_at,
        repeat: CUSTOM_REPEAT.into(),
        ..Default::default()
    };
    // A sync brings a new location while the editor is open.
    let mut synced = opened.clone();
    synced.location = "Room 4".into();
    synced.ics = crate::caldav::ics::patch(&opened.ics, &opened, &synced);
    store::save_event(&conn, &synced).unwrap();

    // The user renames it; the location field still shows the old value.
    update_event(
        &conn,
        &id,
        &EventInput {
            title: "Daily sync".into(),
            original: Some(Box::new(shown.clone())),
            ..shown
        },
    )
    .unwrap();
    let saved = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!(saved.title, "Daily sync");
    assert_eq!(saved.location, "Room 4");
    assert!(saved.ics.contains("LOCATION:Room 4"));
    assert!(saved.recurring);
}

#[test]
fn a_stale_editor_keeps_alerts_a_sync_brought() {
    let conn = conn();
    let id = synced_custom_repeat(&conn);
    let opened = store::event(&conn, &id).unwrap().unwrap();
    let shown = EventInput {
        title: opened.title.clone(),
        start: opened.start_at,
        end: opened.end_at,
        repeat: CUSTOM_REPEAT.into(),
        alerts: Some(None),
        ..Default::default()
    };
    // Another client sets an alert while the editor is open.
    let mut synced = opened.clone();
    synced.alerts = Some(vec![30]);
    store::save_event(&conn, &synced).unwrap();

    update_event(
        &conn,
        &id,
        &EventInput {
            title: "Daily sync".into(),
            original: Some(Box::new(shown.clone())),
            ..shown
        },
    )
    .unwrap();
    let saved = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!(saved.title, "Daily sync");
    assert_eq!(saved.alerts, Some(vec![30]));
}

#[test]
fn a_rename_keeps_a_utc_series_in_utc() {
    let conn = conn();
    let calendars = crate::caldav::store::reconcile_calendars(
        &conn,
        "dav-1",
        &[crate::caldav::Calendar {
            url: "https://dav.example.com/cal/".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:utc\r\nDTSTART:20261005T090000Z\r\nDTEND:20261005T100000Z\r\nRRULE:FREQ=WEEKLY\r\nSUMMARY:Sync\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let mut event = crate::caldav::ics::event_from_ics(ics).unwrap();
    event.id = "event-utc".into();
    event.calendar = calendars[0].id.clone();
    store::save_event(&conn, &event).unwrap();
    assert_eq!(event.tzid, "");

    update_event(
        &conn,
        "event-utc",
        &EventInput {
            title: "Weekly sync".into(),
            start: event.start_at,
            end: event.end_at,
            repeat: "weekly".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let saved = store::event(&conn, "event-utc").unwrap().unwrap();
    assert!(
        saved.ics.contains("DTSTART:20261005T090000Z"),
        "{}",
        saved.ics
    );
    assert!(saved.ics.contains("SUMMARY:Weekly sync"));
}

/// Three synced calendars, Work, Home and Club, with the custom-repeat
/// event in Work.
fn two_calendars(conn: &Connection) -> (String, String, String) {
    let id = synced_custom_repeat(conn);
    let calendars = crate::caldav::store::reconcile_calendars(
        conn,
        "dav-1",
        &[
            crate::caldav::Calendar {
                url: "https://dav.example.com/cal/".into(),
                name: "Work".into(),
                ..Default::default()
            },
            crate::caldav::Calendar {
                url: "https://dav.example.com/home/".into(),
                name: "Home".into(),
                ..Default::default()
            },
            crate::caldav::Calendar {
                url: "https://dav.example.com/club/".into(),
                name: "Club".into(),
                ..Default::default()
            },
        ],
    )
    .unwrap();
    let id_of = |name: &str| {
        calendars
            .iter()
            .find(|c| c.name == name)
            .unwrap()
            .id
            .clone()
    };
    (id, id_of("Work"), id_of("Home"))
}

fn move_to(conn: &Connection, id: &str, calendar: &str) -> Value {
    let event = store::event(conn, id).unwrap().unwrap();
    update_event(
        conn,
        id,
        &EventInput {
            title: event.title.clone(),
            start: event.start_at,
            end: event.end_at,
            repeat: CUSTOM_REPEAT.into(),
            calendar: Some(calendar.into()),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn moving_again_before_a_move_lands_retargets_the_deletion() {
    let conn = conn();
    let (id, work, home) = two_calendars(&conn);
    let result = move_to(&conn, &id, &home);
    assert_eq!(result["moved_from"], work.as_str());
    let club = crate::caldav::store::all_calendars(&conn)
        .unwrap()
        .into_iter()
        .find(|c| c.name == "Club")
        .unwrap()
        .id;
    move_to(&conn, &id, &club);
    let tombstone = &crate::caldav::store::pending(&conn, &work).unwrap()[0];
    assert_eq!(tombstone.state, crate::caldav::store::DELETED);
    // Waits for the copy in Club, not the one in Home that was never sent.
    assert_eq!(
        tombstone.moved_to,
        "https://dav.example.com/club/standup.ics"
    );
    assert!(
        crate::caldav::store::pending(&conn, &home)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_picker_left_as_it_opened_is_not_a_move() {
    let conn = conn();
    let (id, work, home) = two_calendars(&conn);
    let event = store::event(&conn, &id).unwrap().unwrap();
    let shown = EventInput {
        title: event.title.clone(),
        start: event.start_at,
        end: event.end_at,
        repeat: CUSTOM_REPEAT.into(),
        calendar: Some(work.clone()),
        ..Default::default()
    };
    // Moved to Home elsewhere while this editor was open on Work.
    move_to(&conn, &id, &home);
    update_event(
        &conn,
        &id,
        &EventInput {
            title: "Renamed".into(),
            original: Some(Box::new(shown.clone())),
            ..shown
        },
    )
    .unwrap();
    let saved = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!(
        (saved.title.as_str(), saved.calendar.as_str()),
        ("Renamed", home.as_str())
    );
}

#[test]
fn unsent_events_outlive_a_calendar_gone_from_its_server() {
    let conn = conn();
    let (id, _work, home) = two_calendars(&conn);
    let created = create_event(
        &conn,
        &EventInput {
            title: "Offline".into(),
            start: OCT_1,
            end: OCT_1 + 3600,
            calendar: Some(home.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let offline = created["event"]["id"].as_str().unwrap().to_string();
    // The server now lists Work only.
    crate::caldav::store::reconcile_calendars(
        &conn,
        "dav-1",
        &[crate::caldav::Calendar {
            url: "https://dav.example.com/cal/".into(),
            name: "Work".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    let kept = store::event(&conn, &offline)
        .unwrap()
        .expect("unsent event kept");
    assert_eq!((kept.calendar.as_str(), kept.ics.as_str()), ("", ""));
    assert!(store::event(&conn, &id).unwrap().is_some());
}

#[test]
fn an_unsent_move_to_a_calendar_that_goes_leaves_one_copy() {
    let conn = conn();
    let (id, work, home) = two_calendars(&conn);
    move_to(&conn, &id, &home);
    crate::caldav::store::drop_calendar(&conn, &home).unwrap();
    let kept = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!(kept.calendar, "");
    // Work lets go of its copy, rather than listing it again beside this one.
    let left = crate::caldav::store::pending(&conn, &work).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].state, crate::caldav::store::DELETED);
    assert_eq!(left[0].moved_to, "");
}

#[test]
fn moving_back_before_a_sync_updates_the_original() {
    let conn = conn();
    let (id, work, home) = two_calendars(&conn);
    move_to(&conn, &id, &home);
    move_to(&conn, &id, &work);
    let back = crate::caldav::store::object_for_event(&conn, &id)
        .unwrap()
        .unwrap();
    assert_eq!(back.calendar, work);
    assert_eq!(back.state, crate::caldav::store::CHANGED);
    assert_eq!(back.etag, "\"1\"");
    assert!(
        crate::caldav::store::pending(&conn, &home)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn discarding_a_move_keeps_the_original() {
    let conn = conn();
    let (id, work, home) = two_calendars(&conn);
    move_to(&conn, &id, &home);
    crate::caldav::store::set_enabled(&conn, &home, false).unwrap();
    // No deletion is left to send from Work, which lists everything again.
    assert!(
        crate::caldav::store::pending(&conn, &work)
            .unwrap()
            .is_empty()
    );
    let work = crate::caldav::store::calendar(&conn, &work)
        .unwrap()
        .unwrap();
    assert_eq!((work.ctag.as_str(), work.listed_at), ("", 0));
}

const INVITE: &str = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-cal\r\n\
DTSTART:20261008T170000Z\r\nDTEND:20261008T180000Z\r\nSUMMARY:Review\r\n\
ORGANIZER:mailto:maya@example.com\r\nATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:sam@example.org\r\n\
END:VEVENT\r\nEND:VCALENDAR\r\n";

/// A synced calendar, chosen (or not) for accepted invitations.
fn invite_calendar(conn: &Connection, chosen: bool) -> crate::caldav::store::DavCalendar {
    let calendar = crate::caldav::store::reconcile_calendars(
        conn,
        "dav-1",
        &[crate::caldav::Calendar {
            url: "https://dav.example.com/cal/".into(),
            name: "Work".into(),
            ..Default::default()
        }],
    )
    .unwrap()
    .remove(0);
    if chosen {
        store::setting_set(conn, INVITE_CALENDAR_SETTING_KEY, &json!(calendar.id)).unwrap();
    }
    calendar
}

fn accept(conn: &Connection, response: Response) -> Option<CalendarEvent> {
    let invite = crate::calendar::parse_invite(INVITE).unwrap();
    record_invite_event(conn, "acct", "acct#INBOX#t.1", "inv@x", &invite, response).unwrap();
    store::invite_event(conn, "acct", "inv-cal").unwrap()
}

#[test]
fn an_accepted_invitation_is_filed_in_the_calendar_chosen_for_them() {
    let conn = conn();
    let calendar = invite_calendar(&conn, true);
    let filed = accept(&conn, Response::Accepted).unwrap();
    assert_eq!(filed.calendar, calendar.id);
    // Under the organizer's UID, so their updates and other clients find it.
    let object = crate::caldav::store::object_for_event(&conn, &filed.id)
        .unwrap()
        .unwrap();
    assert_eq!(object.url, "https://dav.example.com/cal/inv-cal.ics");
    assert_eq!(object.state, crate::caldav::store::CREATED);

    // Sent, then declined: the server copy goes too.
    crate::caldav::store::save_object(
        &conn,
        &crate::caldav::store::DavObject {
            etag: "\"1\"".into(),
            state: String::new(),
            ..object.clone()
        },
    )
    .unwrap();
    assert_eq!(accept(&conn, Response::Declined), None);
    let left = crate::caldav::store::object(&conn, &calendar.id, &object.url)
        .unwrap()
        .unwrap();
    assert_eq!(left.state, crate::caldav::store::DELETED);
}

#[test]
fn an_invitation_stays_here_without_a_usable_chosen_calendar() {
    let conn = conn();
    invite_calendar(&conn, false);
    assert_eq!(accept(&conn, Response::Accepted).unwrap().calendar, "");

    let conn = self::conn();
    invite_calendar(&conn, true);
    conn.execute("UPDATE dav_calendars SET read_only = 1", [])
        .unwrap();
    assert_eq!(accept(&conn, Response::Accepted).unwrap().calendar, "");
}

fn titles(conn: &Connection) -> Vec<String> {
    let day = 1_791_417_600; // 2026-10-08
    let payload = events_payload(conn, day, day + 86_400, false).unwrap();
    payload["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["title"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn this_devices_calendar_switched_off_keeps_its_events_out_of_sight() {
    let conn = conn();
    let calendar = invite_calendar(&conn, false);
    let input = EventInput {
        title: "Picnic".into(),
        start: 1_791_450_000,
        end: 1_791_453_600,
        ..Default::default()
    };
    create_event(&conn, &input).unwrap();
    store::setting_set(&conn, LOCAL_CALENDAR_SETTING_KEY, &json!(false)).unwrap();
    assert!(titles(&conn).is_empty());

    // With no calendar to use instead, it is back.
    conn.execute("UPDATE dav_calendars SET read_only = 1", [])
        .unwrap();
    assert_eq!(titles(&conn), ["Picnic"]);
    conn.execute("UPDATE dav_calendars SET read_only = 0", [])
        .unwrap();

    // An accepted invitation goes in a synced calendar, though the account
    // was told to use this device.
    store::set_account_pref_json(&conn, "acct", "invite_calendar", Some(json!(""))).unwrap();
    let filed = accept(&conn, Response::Accepted).unwrap();
    assert_eq!(filed.calendar, calendar.id);
    assert_eq!(titles(&conn), ["Review"]);

    store::setting_set(&conn, LOCAL_CALENDAR_SETTING_KEY, &json!(true)).unwrap();
    assert_eq!(titles(&conn), ["Picnic", "Review"]);
}

#[test]
fn an_unanswered_invitation_shows_once_with_this_devices_calendar_off() {
    let conn = conn();
    let calendar = invite_calendar(&conn, false);
    store::setting_set(&conn, LOCAL_CALENDAR_SETTING_KEY, &json!(false)).unwrap();
    let ics = INVITE.replace("METHOD:REQUEST\r\n", "");
    for (id, calendar, uid, response) in [
        ("here", "", "inv-cal", "needs-action"),
        ("there", calendar.id.as_str(), "", ""),
    ] {
        let mut event = crate::caldav::ics::event_from_ics(&ics).unwrap();
        event.id = id.into();
        event.account = "acct".into();
        event.calendar = calendar.into();
        event.invite_uid = uid.into();
        event.response = response.into();
        store::save_event(&conn, &event).unwrap();
        assert_eq!(titles(&conn), ["Review"], "{id}");
    }
}

#[test]
fn one_accepted_date_still_shows_with_this_devices_calendar_off() {
    let conn = conn();
    invite_calendar(&conn, false);
    store::setting_set(&conn, LOCAL_CALENDAR_SETTING_KEY, &json!(false)).unwrap();
    let mut invite = crate::calendar::parse_invite(INVITE).unwrap();
    invite.recurrence_id = invite.start;
    record_invite_event(
        &conn,
        "acct",
        "acct#INBOX#t.1",
        "inv@x",
        &invite,
        Response::Accepted,
    )
    .unwrap();
    assert_eq!(titles(&conn), ["Review"]);
}

#[test]
fn the_servers_own_copy_of_an_invitation_becomes_the_filed_one() {
    let conn = conn();
    let id = synced_event(
        &conn,
        &INVITE
            .replace("METHOD:REQUEST\r\n", "")
            .replace("SUMMARY:Review", "SUMMARY:Review (server)"),
    );
    // Its calendar is the one chosen for invitations.
    let calendar = store::event(&conn, &id).unwrap().unwrap().calendar;
    store::setting_set(&conn, INVITE_CALENDAR_SETTING_KEY, &json!(calendar)).unwrap();
    let filed = accept(&conn, Response::Tentative).unwrap();
    assert_eq!(filed.id, id);
    assert_eq!(filed.response, "tentative");
    assert_eq!(filed.title, "Review");
    let object = crate::caldav::store::object_for_event(&conn, &id)
        .unwrap()
        .unwrap();
    assert_eq!(object.state, crate::caldav::store::CHANGED);
    assert_eq!(store::all_events(&conn).unwrap().len(), 1);
}

#[test]
fn a_servers_copy_outside_the_chosen_calendar_is_left_be() {
    let conn = conn();
    let id = synced_event(&conn, &INVITE.replace("METHOD:REQUEST\r\n", ""));
    // Chosen: this device.
    let filed = accept(&conn, Response::Accepted).unwrap();
    assert_ne!(filed.id, id);
    assert_eq!(filed.calendar, "");
    let copy = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!(copy.invite_uid, "");
    assert_eq!(
        crate::caldav::store::object_for_event(&conn, &id)
            .unwrap()
            .unwrap()
            .state,
        ""
    );
}

#[test]
fn an_invitations_own_notes_go_to_its_calendar() {
    let conn = conn();
    let calendar = invite_calendar(&conn, false);
    let invite = crate::calendar::parse_invite(&INVITE.replace(
        "SUMMARY:Review",
        "SUMMARY:Review\r\nDESCRIPTION:Agenda attached",
    ))
    .unwrap();
    record_invite_event(&conn, "acct", "", "inv@x", &invite, Response::Accepted).unwrap();
    let filed = store::invite_event(&conn, "acct", "inv-cal")
        .unwrap()
        .unwrap();
    // Notes written while it was here...
    update_event(
        &conn,
        &filed.id,
        &EventInput {
            notes: "Bring slides".into(),
            ..input("Ignored", 1, 2)
        },
    )
    .unwrap();
    // ...go with it, unchanged by the move itself.
    update_event(
        &conn,
        &filed.id,
        &EventInput {
            notes: "Bring slides".into(),
            calendar: Some(calendar.id.clone()),
            ..input("Ignored", 1, 2)
        },
    )
    .unwrap();
    let moved = store::event(&conn, &filed.id).unwrap().unwrap();
    assert!(
        moved.ics.contains("DESCRIPTION:Bring slides"),
        "{}",
        moved.ics
    );
    assert!(!moved.ics.contains("Agenda attached"));

    // The organizer's next revision keeps them on the server's copy too.
    let mut revised = invite.clone();
    revised.summary = "Review (moved)".into();
    revised.ics = invite
        .ics
        .replace("SUMMARY:Review", "SUMMARY:Review (moved)");
    record_invite_event(&conn, "acct", "", "inv@x", &revised, Response::Accepted).unwrap();
    let updated = store::event(&conn, &filed.id).unwrap().unwrap();
    assert_eq!(updated.notes, "Bring slides");
    assert!(
        updated.ics.contains("DESCRIPTION:Bring slides"),
        "{}",
        updated.ics
    );
    assert!(updated.ics.contains("SUMMARY:Review (moved)"));
}

#[test]
fn an_accepted_invitation_moves_between_calendars() {
    let conn = conn();
    let calendar = invite_calendar(&conn, false);
    let filed = accept(&conn, Response::Accepted).unwrap();
    let edit = |calendar: &str| EventInput {
        notes: "Bring slides".into(),
        calendar: Some(calendar.into()),
        ..input("Ignored", 1, 2)
    };

    update_event(&conn, &filed.id, &edit(&calendar.id)).unwrap();
    let moved = store::event(&conn, &filed.id).unwrap().unwrap();
    assert_eq!(moved.calendar, calendar.id);
    assert_eq!(moved.title, "Review");
    assert_eq!(moved.invite_uid, "inv-cal");
    assert!(moved.ics.contains("UID:inv-cal"));
    assert!(moved.ics.contains("DESCRIPTION:Bring slides"));
    let object = crate::caldav::store::object_for_event(&conn, &filed.id)
        .unwrap()
        .unwrap();
    assert_eq!(object.url, "https://dav.example.com/cal/inv-cal.ics");

    // Back before it was sent: nothing is left to send or delete.
    update_event(&conn, &filed.id, &edit("")).unwrap();
    let back = store::event(&conn, &filed.id).unwrap().unwrap();
    assert_eq!(back.calendar, "");
    assert!(back.ics.contains("UID:inv-cal"));
    assert!(
        crate::caldav::store::pending(&conn, &calendar.id)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn one_date_of_an_invitation_stays_on_this_device() {
    let conn = conn();
    let calendar = invite_calendar(&conn, true);
    let invite = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "", "inv@x", &invite, Response::Accepted).unwrap();
    let filed = store::invite_occurrence_event(&conn, "acct", "inv-s", invite.recurrence_id)
        .unwrap()
        .unwrap();
    assert_eq!(filed.calendar, "");
    assert_eq!(event_json(&filed)["invite_occurrence"], true);
    let edit = EventInput {
        calendar: Some(calendar.id.clone()),
        ..input("Ignored", 1, 2)
    };
    assert!(update_event(&conn, &filed.id, &edit).is_err());
}

#[test]
fn an_accounts_own_choice_of_calendar_comes_before_the_app_wide_one() {
    let conn = conn();
    let calendars = crate::caldav::store::reconcile_calendars(
        &conn,
        "dav-1",
        &[
            crate::caldav::Calendar {
                url: "https://dav.example.com/work/".into(),
                name: "Work".into(),
                ..Default::default()
            },
            crate::caldav::Calendar {
                url: "https://dav.example.com/home/".into(),
                name: "Home".into(),
                ..Default::default()
            },
        ],
    )
    .unwrap();
    let (work, home) = (&calendars[0], &calendars[1]);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    store::setting_set(&conn, INVITE_CALENDAR_SETTING_KEY, &json!(work.id)).unwrap();
    let filed_in = |pref: Option<Value>| {
        conn.execute("DELETE FROM events", []).unwrap();
        conn.execute("DELETE FROM dav_objects", []).unwrap();
        store::set_account_pref_json(&conn, "acct", "invite_calendar", pref).unwrap();
        accept(&conn, Response::Accepted).unwrap().calendar
    };
    assert_eq!(filed_in(None), work.id);
    assert_eq!(filed_in(Some(json!(home.id))), home.id);
    assert_eq!(filed_in(Some(json!(""))), "");
    // A calendar that can no longer take them: the app-wide one instead.
    assert_eq!(filed_in(Some(json!("gone"))), work.id);
}

/// The invitation mail, downloaded into `account`'s inbox.
fn invite_mail(conn: &Connection, account: &str, ics: &str) {
    let invite = crate::calendar::parse_invite(ics).unwrap();
    let json = json!({ "message_id": "inv@x", "invite": invite });
    conn.execute(
        "INSERT INTO messages (account, folder, msg_id, uid, from_addr, thread_key, json)
         VALUES (?1, 'INBOX', '7', 7, 'maya@example.com', 'msg:inv@x', ?2)",
        rusqlite::params![account, json.to_string()],
    )
    .unwrap();
}

#[test]
fn an_invitation_answered_on_another_device_links_to_its_mail_here() {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    invite_mail(&conn, "acct", INVITE);
    // Not answered anywhere: a plain event, and the card still asks.
    let id = synced_event(&conn, &INVITE.replace("METHOD:REQUEST\r\n", ""));
    assert!(!link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(store::event(&conn, &id).unwrap().unwrap().invite_uid, "");

    // Answered maybe elsewhere: linked, to the mail, with that answer.
    let answered = INVITE
        .replace("METHOD:REQUEST\r\n", "")
        .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=TENTATIVE");
    conn.execute("UPDATE events SET ics = ?1", [&answered])
        .unwrap();
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    let linked = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!(linked.invite_uid, "inv-cal");
    assert_eq!(linked.account, "acct");
    assert_eq!(linked.response, "tentative");
    assert_eq!(linked.message_id, "inv@x");
    assert_eq!(
        linked.thread_id,
        crate::mail_model::format_thread_id("acct", "INBOX", "msg:inv@x")
    );
    assert_eq!(
        store::invite_response(&conn, "acct", "inv-cal", 0)
            .unwrap()
            .unwrap()
            .response,
        "tentative"
    );

    // Unlinked again (taken out here), and answered otherwise elsewhere: the
    // answer kept for the mail follows the server's.
    conn.execute(
        "UPDATE events SET invite_uid = '', account = '', ics = ?1",
        [&answered.replace("PARTSTAT=TENTATIVE", "PARTSTAT=ACCEPTED")],
    )
    .unwrap();
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(
        store::invite_response(&conn, "acct", "inv-cal", 0)
            .unwrap()
            .unwrap()
            .response,
        "accepted"
    );
    // Nothing to send: the server has it so.
    assert_eq!(
        crate::caldav::store::object_for_event(&conn, &id)
            .unwrap()
            .unwrap()
            .state,
        ""
    );
}

#[test]
fn only_the_organizers_request_links_a_synced_event() {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    invite_mail(
        &conn,
        "acct",
        &INVITE.replace(
            "ORGANIZER:mailto:maya@example.com",
            "ORGANIZER:mailto:eve@example.net",
        ),
    );
    synced_event(
        &conn,
        &INVITE
            .replace("METHOD:REQUEST\r\n", "")
            .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED"),
    );
    assert!(!link_synced_invite(&conn, "inv-cal").unwrap());
}

#[test]
fn an_invitation_another_calendar_also_has_shows_once() {
    let conn = conn();
    // Google's own copy, in the primary calendar...
    synced_event(&conn, &INVITE.replace("METHOD:REQUEST\r\n", ""));
    // ...and the invitation, accepted into another one.
    let other = crate::caldav::store::reconcile_calendars(
        &conn,
        "dav-1",
        &[
            crate::caldav::Calendar {
                url: "https://dav.example.com/cal/".into(),
                name: "Work".into(),
                ..Default::default()
            },
            crate::caldav::Calendar {
                url: "https://dav.example.com/team/".into(),
                name: "Team".into(),
                ..Default::default()
            },
        ],
    )
    .unwrap()
    .remove(1);
    let mut invite = crate::calendar::parse_invite(INVITE).unwrap();
    invite.uid = "inv-cal".into();
    // Filed straight into Team, as a chosen calendar would have it.
    let filed = CalendarEvent {
        id: "event-filed".into(),
        account: "acct".into(),
        invite_uid: invite.uid.clone(),
        response: "accepted".into(),
        calendar: other.id.clone(),
        ics: invite.ics.clone(),
        start_at: invite.start,
        end_at: invite.end,
        title: invite.summary.clone(),
        ..Default::default()
    };
    store::save_event(&conn, &filed).unwrap();

    let payload = events_payload(&conn, OCT_1, OCT_1 + 30 * DAY, false).unwrap();
    let items = payload["events"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{payload}");
    assert_eq!(items[0]["id"], "event-filed");
    assert_eq!(items[0]["source"], "invite");
    // Google's copy is still there, untouched.
    assert_eq!(store::all_events(&conn).unwrap().len(), 2);
}

#[test]
fn a_hidden_local_invitation_leaves_the_synced_copy_visible_with_its_answer() {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    let dav_account = caldav::store::DavAccount {
        id: "dav-1".into(),
        username: "sam@example.org".into(),
        ..Default::default()
    };
    caldav::store::save_account(&conn, &dav_account).unwrap();
    let request = INVITE
        .replace("UID:inv-cal", "UID:review_R20261008T170000@google.com")
        .replace("END:VEVENT", "RRULE:FREQ=WEEKLY;COUNT=3\r\nEND:VEVENT");
    let remote = synced_event(&conn, &request.replace("METHOD:REQUEST\r\n", ""));
    let remote = store::event(&conn, &remote).unwrap().unwrap();
    let invite = crate::calendar::parse_invite(&request).unwrap();
    record_invite_event(&conn, "acct", "", "inv@x", &invite, Response::Tentative).unwrap();
    let filed = store::invite_event(&conn, "acct", &invite.uid)
        .unwrap()
        .unwrap();
    assert!(filed.calendar.is_empty());

    let feed = |hidden: &[&str]| {
        events_view_payload(&conn, OCT_1, OCT_1 + 30 * DAY, false, hidden, None).unwrap()
    };
    for (hidden, expected) in [
        (&[][..], &filed),
        (&[""][..], &remote),
        (&[remote.calendar.as_str()][..], &filed),
    ] {
        let payload = feed(hidden);
        let items = payload["events"].as_array().unwrap();
        assert_eq!(items.len(), 3, "{payload}");
        for (index, item) in items.iter().enumerate() {
            assert_eq!(item["start"], invite.start + index as i64 * 7 * DAY);
            assert_eq!(item["id"], expected.id);
            assert_eq!(item["calendar"], expected.calendar);
            assert_eq!(item["response"], "tentative");
        }
    }
    assert_eq!(feed(&["", &remote.calendar])["events"], json!([]));

    let answers = || {
        feed(&[""])["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["response"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let hidden = CalendarEvent {
        ics: filed.ics.replace("END:VEVENT", "SEQUENCE:1\r\nEND:VEVENT"),
        ..filed
    };
    store::save_event(&conn, &hidden).unwrap();
    assert_eq!(answers(), ["tentative"; 3], "older synced copy");

    let unanswered = CalendarEvent {
        response: "needs-action".into(),
        ..hidden.clone()
    };
    store::save_event(&conn, &unanswered).unwrap();
    assert_eq!(answers(), ["needs-action"; 3]);
    store::save_event(&conn, &hidden).unwrap();

    let mut updated = remote.clone();
    updated.ics = remote
        .ics
        .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED");
    store::save_event(&conn, &updated).unwrap();
    assert_eq!(answers(), ["accepted"; 3], "new answer on the server");
    store::save_event(&conn, &remote).unwrap();

    // A Google collection outside the user's primary calendar is someone else's.
    caldav::store::save_account(
        &conn,
        &caldav::store::DavAccount {
            google: true,
            ..dav_account.clone()
        },
    )
    .unwrap();
    assert_eq!(answers(), [""; 3]);
    caldav::store::save_account(&conn, &dav_account).unwrap();

    let override_ics = format!(
        "BEGIN:VEVENT\r\nUID:{}\r\nRECURRENCE-ID:20261015T170000Z\r\n\
         DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n\
         ATTENDEE;PARTSTAT=ACCEPTED:mailto:sam@example.org\r\nEND:VEVENT\r\n",
        invite.uid,
    );
    updated.ics = remote
        .ics
        .replace("END:VCALENDAR", &format!("{override_ics}END:VCALENDAR"));
    store::save_event(&conn, &updated).unwrap();
    assert_eq!(
        answers(),
        ["tentative", "accepted", "tentative"],
        "server occurrence answer"
    );

    store::save_event(
        &conn,
        &CalendarEvent {
            response: "accepted".into(),
            ..hidden.clone()
        },
    )
    .unwrap();
    let mut date = occurrence_at("20261015T170000Z", "DTSTART:20261015T170000Z\r\n");
    date.uid.clone_from(&invite.uid);
    record_invite_event(&conn, "acct", "", "inv@x", &date, Response::Tentative).unwrap();
    let unanswered_override = override_ics.replace("PARTSTAT=ACCEPTED", "PARTSTAT=NEEDS-ACTION");
    for (series_answer, expected) in [
        ("ACCEPTED", vec!["accepted", "tentative", "accepted"]),
        ("DECLINED", vec!["tentative"]),
    ] {
        updated.ics = remote
            .ics
            .replace(
                "PARTSTAT=NEEDS-ACTION",
                &format!("PARTSTAT={series_answer}"),
            )
            .replace(
                "END:VCALENDAR",
                &format!("{unanswered_override}END:VCALENDAR"),
            );
        store::save_event(&conn, &updated).unwrap();
        assert_eq!(
            answers(),
            expected,
            "an unanswered override keeps its own RSVP"
        );
    }
    store::save_event(&conn, &hidden).unwrap();
    store::save_event(&conn, &remote).unwrap();

    record_invite_event(&conn, "acct", "", "inv@x", &date, Response::Declined).unwrap();
    assert_eq!(
        answers(),
        ["tentative"; 2],
        "a locally declined occurrence stays out"
    );

    // Hiding the filed calendar must not bring a declined invitation back.
    store::save_event(
        &conn,
        &CalendarEvent {
            response: "declined".into(),
            ..hidden
        },
    )
    .unwrap();
    assert_eq!(feed(&[""])["events"], json!([]));
}

#[test]
fn linking_applies_a_newer_revision_already_downloaded() {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    // The organizer's second revision, moved an hour later, is the mail here.
    let revised = INVITE
        .replace("SUMMARY:Review", "SUMMARY:Review\r\nSEQUENCE:2")
        .replace("DTSTART:20261008T170000Z", "DTSTART:20261008T180000Z")
        .replace("DTEND:20261008T180000Z", "DTEND:20261008T190000Z");
    invite_mail(&conn, "acct", &revised);
    // The synced copy is the first revision, accepted elsewhere.
    let id = synced_event(
        &conn,
        &INVITE
            .replace("METHOD:REQUEST\r\n", "")
            .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED"),
    );
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    let linked = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!(linked.start_at, OCT_1 + 7 * DAY + 18 * 3600);
    // The answer was to the first revision: the second still asks.
    assert_eq!(
        store::invite_response(&conn, "acct", "inv-cal", 0)
            .unwrap()
            .unwrap()
            .sequence,
        0
    );
}

#[test]
fn linking_tries_every_calendars_copy() {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    invite_mail(&conn, "acct", INVITE);
    // An older copy still awaiting an answer...
    synced_event(&conn, &INVITE.replace("METHOD:REQUEST\r\n", ""));
    // ...and one answered elsewhere, in another calendar.
    let team = crate::caldav::store::reconcile_calendars(
        &conn,
        "dav-1",
        &[
            crate::caldav::Calendar {
                url: "https://dav.example.com/cal/".into(),
                name: "Work".into(),
                ..Default::default()
            },
            crate::caldav::Calendar {
                url: "https://dav.example.com/team/".into(),
                name: "Team".into(),
                ..Default::default()
            },
        ],
    )
    .unwrap()
    .remove(1);
    let mut answered = crate::caldav::ics::event_from_ics(
        &INVITE
            .replace("METHOD:REQUEST\r\n", "")
            .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED"),
    )
    .unwrap();
    answered.id = "event-team".into();
    answered.calendar = team.id.clone();
    store::save_event(&conn, &answered).unwrap();
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(
        store::invite_event(&conn, "acct", "inv-cal")
            .unwrap()
            .unwrap()
            .id,
        "event-team"
    );
}

#[test]
fn moving_an_invitation_where_its_server_has_a_copy_takes_that_copy() {
    let conn = conn();
    let copy = synced_event(&conn, &INVITE.replace("METHOD:REQUEST\r\n", ""));
    let calendar = store::event(&conn, &copy).unwrap().unwrap().calendar;
    let filed = accept(&conn, Response::Accepted).unwrap();
    assert_eq!(filed.calendar, "");
    update_event(
        &conn,
        &filed.id,
        &EventInput {
            calendar: Some(calendar.clone()),
            ..input("Ignored", 1, 2)
        },
    )
    .unwrap();
    assert_eq!(store::event(&conn, &copy).unwrap(), None);
    let moved = store::event(&conn, &filed.id).unwrap().unwrap();
    assert_eq!(moved.calendar, calendar);
    let object = crate::caldav::store::object_for_event(&conn, &filed.id)
        .unwrap()
        .unwrap();
    assert_eq!(object.url, "https://dav.example.com/cal/standup.ics");
    assert_eq!(object.state, crate::caldav::store::CHANGED);
    assert_eq!(object.etag, "\"1\"");
}

#[test]
fn an_encrypted_invitation_stays_on_this_device() {
    let conn = conn();
    invite_calendar(&conn, true);
    let invite = crate::calendar::parse_invite(INVITE).unwrap();
    let json = json!({ "message_id": "inv@x", "invite": invite, "crypto": { "encrypted": true } });
    conn.execute(
        "INSERT INTO messages (account, folder, msg_id, uid, json) VALUES ('acct', 'INBOX', '7', 7, ?1)",
        [json.to_string()],
    )
    .unwrap();
    assert_eq!(accept(&conn, Response::Accepted).unwrap().calendar, "");
}

#[test]
fn linking_keeps_an_answer_given_here_to_a_newer_revision() {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    invite_mail(&conn, "acct", INVITE);
    store::record_invite_response(&conn, "acct", "inv-cal", 0, "tentative", 2).unwrap();
    let id = synced_event(
        &conn,
        &INVITE
            .replace("METHOD:REQUEST\r\n", "")
            .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED"),
    );
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(
        store::event(&conn, &id).unwrap().unwrap().response,
        "tentative"
    );
    let recorded = store::invite_response(&conn, "acct", "inv-cal", 0)
        .unwrap()
        .unwrap();
    assert_eq!(
        (recorded.response.as_str(), recorded.sequence),
        ("tentative", 2)
    );
}

#[test]
fn a_filed_invitation_is_the_mail_accounts_whatever_calendar_it_is_in() {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    // Filed in a calendar whose own account is another attendee, who declined.
    crate::caldav::store::save_account(
        &conn,
        &crate::caldav::store::DavAccount {
            id: "dav-1".into(),
            username: "lee@example.net".into(),
            ..Default::default()
        },
    )
    .unwrap();
    invite_calendar(&conn, true);
    let declined_by_lee = INVITE.replace(
        "END:VEVENT",
        "ATTENDEE;PARTSTAT=DECLINED:mailto:lee@example.net\r\nEND:VEVENT",
    );
    let invite = crate::calendar::parse_invite(&declined_by_lee).unwrap();
    record_invite_event(&conn, "acct", "", "inv@x", &invite, Response::Accepted).unwrap();
    let payload = events_payload(&conn, OCT_1, OCT_1 + 30 * DAY, false).unwrap();
    assert_eq!(payload["events"].as_array().unwrap().len(), 1, "{payload}");
}

#[test]
fn filing_onto_a_copy_with_a_newer_revision_keeps_it() {
    let conn = conn();
    let id = synced_event(
        &conn,
        &INVITE
            .replace("METHOD:REQUEST\r\n", "")
            .replace("SUMMARY:Review", "SUMMARY:Review (moved)\r\nSEQUENCE:3"),
    );
    let calendar = store::event(&conn, &id).unwrap().unwrap().calendar;
    store::setting_set(&conn, INVITE_CALENDAR_SETTING_KEY, &json!(calendar)).unwrap();
    let filed = accept(&conn, Response::Accepted).unwrap();
    assert_eq!(filed.id, id);
    assert_eq!(filed.title, "Review (moved)");
    assert_eq!(filed.response, "accepted");
}

#[test]
fn moving_onto_a_copy_with_a_newer_revision_keeps_it() {
    let conn = conn();
    let copy = synced_event(
        &conn,
        &INVITE
            .replace("METHOD:REQUEST\r\n", "")
            .replace("SUMMARY:Review", "SUMMARY:Review (moved)\r\nSEQUENCE:3"),
    );
    let calendar = store::event(&conn, &copy).unwrap().unwrap().calendar;
    let filed = accept(&conn, Response::Accepted).unwrap();
    update_event(
        &conn,
        &filed.id,
        &EventInput {
            notes: "Bring slides".into(),
            calendar: Some(calendar),
            ..input("Ignored", 1, 2)
        },
    )
    .unwrap();
    let moved = store::event(&conn, &filed.id).unwrap().unwrap();
    assert_eq!(moved.title, "Review (moved)");
    assert_eq!(moved.notes, "Bring slides");
    assert!(moved.ics.contains("DESCRIPTION:Bring slides"));
    assert_eq!(moved.invite_uid, "inv-cal");
}

#[test]
fn an_accepted_reinvitation_shows_whatever_its_attendee_line_says() {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    // The organizer's copy still has the earlier decline.
    let invite = crate::calendar::parse_invite(
        &INVITE.replace("PARTSTAT=NEEDS-ACTION;RSVP=TRUE", "PARTSTAT=DECLINED"),
    )
    .unwrap();
    record_invite_event(&conn, "acct", "", "inv@x", &invite, Response::Accepted).unwrap();
    let payload = events_payload(&conn, OCT_1, OCT_1 + 30 * DAY, false).unwrap();
    assert_eq!(payload["events"].as_array().unwrap().len(), 1, "{payload}");
}

#[test]
fn a_newer_copy_elsewhere_shows_and_a_declined_invitation_does_not() {
    let conn = conn();
    // The server had the organizer's reschedule before its mail came here.
    synced_event(
        &conn,
        &INVITE
            .replace("METHOD:REQUEST\r\n", "")
            .replace("SUMMARY:Review", "SUMMARY:Review (moved)\r\nSEQUENCE:2"),
    );
    let filed = accept(&conn, Response::Accepted).unwrap();
    let titles = |conn: &Connection| {
        events_payload(conn, OCT_1, OCT_1 + 30 * DAY, false).unwrap()["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["title"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let mut shown = titles(&conn);
    shown.sort();
    assert_eq!(shown, vec!["Review", "Review (moved)"]);

    conn.execute(
        "UPDATE events SET response = 'declined' WHERE id = ?1",
        [&filed.id],
    )
    .unwrap();
    assert_eq!(titles(&conn), vec!["Review (moved)"]);
}

#[test]
fn an_encrypted_message_with_the_invitation_only_attached_stays_here() {
    let conn = conn();
    invite_calendar(&conn, true);
    // No parsed invitation kept with it: only the message's own encryption.
    let json = json!({ "message_id": "inv@x", "crypto": { "encrypted": true } });
    conn.execute(
        "INSERT INTO messages (account, folder, msg_id, uid, json) VALUES ('acct', 'INBOX', '7', 7, ?1)",
        [json.to_string()],
    )
    .unwrap();
    assert_eq!(accept(&conn, Response::Accepted).unwrap().calendar, "");
}

#[test]
fn a_decline_here_gives_way_to_a_newer_revision_accepted_elsewhere() {
    let conn = conn();
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    invite_mail(&conn, "acct", INVITE);
    store::record_invite_response(&conn, "acct", "inv-cal", 0, "declined", 0).unwrap();
    let id = synced_event(
        &conn,
        &INVITE
            .replace("METHOD:REQUEST\r\n", "")
            .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED"),
    );
    // The same revision: the decline here stands.
    assert!(!link_synced_invite(&conn, "inv-cal").unwrap());
    conn.execute(
        "UPDATE events SET ics = replace(ics, 'SUMMARY:Review', 'SUMMARY:Review' || char(13) || char(10) || 'SEQUENCE:1')",
        [],
    )
    .unwrap();
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(
        store::event(&conn, &id).unwrap().unwrap().response,
        "accepted"
    );
}

/// Copies of one accepted invitation in two synced calendars, with its mail:
/// `event-standup` in Work, `event-team` in Team, the one chosen for
/// invitations. Returns the two calendars' ids.
fn accepted_in_two_calendars(conn: &Connection) -> (String, String) {
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
        [],
    )
    .unwrap();
    invite_mail(conn, "acct", INVITE);
    let accepted = INVITE
        .replace("METHOD:REQUEST\r\n", "")
        .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED");
    synced_event(conn, &accepted);
    let calendars = crate::caldav::store::reconcile_calendars(
        conn,
        "dav-1",
        &["cal", "team"].map(|name| crate::caldav::Calendar {
            url: format!("https://dav.example.com/{name}/"),
            name: name.into(),
            ..Default::default()
        }),
    )
    .unwrap();
    let mut copy = crate::caldav::ics::event_from_ics(&accepted).unwrap();
    copy.id = "event-team".into();
    copy.calendar = calendars[1].id.clone();
    store::save_event(conn, &copy).unwrap();
    crate::caldav::store::save_object(
        conn,
        &crate::caldav::store::DavObject {
            calendar: calendars[1].id.clone(),
            url: "https://dav.example.com/team/inv-cal.ics".into(),
            etag: "\"1\"".into(),
            local_id: copy.id,
            ..Default::default()
        },
    )
    .unwrap();
    store::setting_set(conn, INVITE_CALENDAR_SETTING_KEY, &json!(calendars[1].id)).unwrap();
    (calendars[0].id.clone(), calendars[1].id.clone())
}

fn shown_in(conn: &Connection) -> Vec<String> {
    events_payload(conn, OCT_1, OCT_1 + 30 * DAY, false).unwrap()["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["calendar"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn object_state(conn: &Connection, id: &str) -> String {
    crate::caldav::store::object_for_event(conn, id)
        .unwrap()
        .unwrap()
        .state
}

#[test]
fn linking_prefers_the_copy_in_the_calendar_chosen_for_invitations() {
    let conn = conn();
    let (_, team) = accepted_in_two_calendars(&conn);
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(shown_in(&conn), [team]);
    assert_eq!(object_state(&conn, "event-team"), "");
}

/// The invitation as filed in Work, with `response` and `notes`.
fn filed_in_work(conn: &Connection, response: &str, notes: &str) {
    conn.execute(
        "UPDATE events SET invite_uid = 'inv-cal', account = 'acct', response = ?1, notes = ?2
         WHERE id = 'event-standup'",
        [response, notes],
    )
    .unwrap();
    store::record_invite_response(conn, "acct", "inv-cal", 0, response, 0).unwrap();
}

fn filed_event(conn: &Connection) -> CalendarEvent {
    store::invite_event(conn, "acct", "inv-cal")
        .unwrap()
        .unwrap()
}

#[test]
fn an_invitation_linked_elsewhere_moves_to_the_chosen_calendars_copy() {
    let conn = conn();
    let (work, team) = accepted_in_two_calendars(&conn);
    filed_in_work(&conn, "accepted", "");
    assert_eq!(shown_in(&conn), [work.clone()]);
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(shown_in(&conn), [team]);
    // The invitation keeps its id; the other calendar keeps its copy, and
    // nothing is sent to either.
    assert_eq!(filed_event(&conn).id, "event-standup");
    let released = store::event(&conn, "event-team").unwrap().unwrap();
    assert_eq!(released.calendar, work);
    assert_eq!(released.invite_uid, "");
    let object = |id: &str| {
        crate::caldav::store::object_for_event(&conn, id)
            .unwrap()
            .unwrap()
    };
    assert_eq!(
        object("event-team").url,
        "https://dav.example.com/cal/standup.ics"
    );
    assert_eq!(
        object("event-standup").url,
        "https://dav.example.com/team/inv-cal.ics"
    );
    assert_eq!(object_state(&conn, "event-standup"), "");
    assert_eq!(object_state(&conn, "event-team"), "");
    // Settled: linking again changes nothing.
    assert!(!link_synced_invite(&conn, "inv-cal").unwrap());
}

#[test]
fn an_unsent_answer_and_notes_move_to_the_chosen_calendars_copy() {
    let conn = conn();
    let (_, team) = accepted_in_two_calendars(&conn);
    filed_in_work(&conn, "tentative", "Bring slides");
    crate::caldav::store::mark_changed(&conn, "event-standup").unwrap();
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    let filed = filed_event(&conn);
    assert_eq!(filed.calendar, team);
    assert_eq!(filed.response, "tentative");
    assert_eq!(filed.notes, "Bring slides");
    assert!(filed.ics.contains("DESCRIPTION:Bring slides"));
    assert_eq!(
        object_state(&conn, &filed.id),
        crate::caldav::store::CHANGED
    );
    // The write its server kept refusing is given up, and that server's
    // version read again.
    let left = crate::caldav::store::object_for_event(&conn, "event-team")
        .unwrap()
        .unwrap();
    assert_eq!((left.state.as_str(), left.etag.as_str()), ("", ""));
}

#[test]
fn an_answer_given_elsewhere_on_the_chosen_calendars_copy_stands() {
    let conn = conn();
    accepted_in_two_calendars(&conn);
    filed_in_work(&conn, "tentative", "Bring slides");
    // Even with an edit of the notes still to send.
    crate::caldav::store::mark_changed(&conn, "event-standup").unwrap();
    conn.execute("UPDATE invite_responses SET responded_at = 1", [])
        .unwrap();
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    let filed = filed_event(&conn);
    assert_eq!(filed.response, "accepted");
    // Notes written here still go along.
    assert_eq!(filed.notes, "Bring slides");
    assert_eq!(
        object_state(&conn, &filed.id),
        crate::caldav::store::CHANGED
    );
    let recorded = store::invite_response(&conn, "acct", "inv-cal", 0).unwrap();
    assert_eq!(recorded.unwrap().response, "accepted");
}

#[test]
fn an_answer_changed_here_outlives_the_chosen_calendars_older_one() {
    let conn = conn();
    accepted_in_two_calendars(&conn);
    conn.execute("UPDATE events SET updated_at = 1", [])
        .unwrap();
    // Sent to Work already.
    filed_in_work(&conn, "tentative", "");
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    let filed = filed_event(&conn);
    assert_eq!(filed.response, "tentative");
    assert_eq!(
        object_state(&conn, &filed.id),
        crate::caldav::store::CHANGED
    );
}

#[test]
fn a_copy_not_uploaded_yet_is_still_created() {
    let conn = conn();
    accepted_in_two_calendars(&conn);
    filed_in_work(&conn, "accepted", "Bring slides");
    conn.execute(
        "UPDATE dav_objects SET state = 'created' WHERE local_id = 'event-team'",
        [],
    )
    .unwrap();
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(
        object_state(&conn, &filed_event(&conn).id),
        crate::caldav::store::CREATED
    );
}

#[test]
fn an_older_copy_in_the_chosen_calendar_does_not_undo_a_newer_revision() {
    let conn = conn();
    let (_, team) = accepted_in_two_calendars(&conn);
    filed_in_work(&conn, "accepted", "");
    let mut filed = filed_event(&conn);
    filed.ics = filed
        .ics
        .replace("SUMMARY:Review", "SUMMARY:Review\r\nSEQUENCE:2")
        .replace("DTSTART:20261008T170000Z", "DTSTART:20261008T173000Z")
        .replace("PARTSTAT=ACCEPTED", "PARTSTAT=NEEDS-ACTION");
    filed.start_at += 1800;
    store::save_event(&conn, &filed).unwrap();
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    let moved = filed_event(&conn);
    assert_eq!(
        (moved.calendar.clone(), moved.start_at),
        (team.clone(), filed.start_at)
    );
    assert_eq!(
        object_state(&conn, &moved.id),
        crate::caldav::store::CHANGED
    );
    assert_eq!(shown_in(&conn), [team]);
    // Work's copy keeps that revision, still asking: it was never answered.
    let released = store::event(&conn, "event-team").unwrap().unwrap();
    assert!(released.ics.contains("SEQUENCE:2"));
    assert!(released.ics.contains("PARTSTAT=NEEDS-ACTION"));
}

#[test]
fn an_invitation_the_user_moved_stays_where_they_put_it() {
    let conn = conn();
    let (work, _) = accepted_in_two_calendars(&conn);
    filed_in_work(&conn, "accepted", "");
    conn.execute(
        "UPDATE events SET calendar = '' WHERE id = 'event-standup'",
        [],
    )
    .unwrap();
    conn.execute(
        "DELETE FROM dav_objects WHERE local_id = 'event-standup'",
        [],
    )
    .unwrap();
    move_to(&conn, "event-standup", &work);
    assert!(!link_synced_invite(&conn, "inv-cal").unwrap());
    // Deleted and brought back, too.
    let deleted = delete_event(&conn, "event-standup").unwrap();
    restore_event(&conn, &deleted["restore"]).unwrap();
    assert!(!link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(filed_event(&conn).calendar, work);
}

#[test]
fn dates_taken_out_of_either_copy_stay_out() {
    let conn = conn();
    let (work, team) = accepted_in_two_calendars(&conn);
    let weekly = |ics: &str, extra: &str| {
        ics.replace(
            "SUMMARY:Review",
            &format!("SUMMARY:Review\r\nRRULE:FREQ=WEEKLY;COUNT=3\r\n{extra}"),
        )
    };
    for (id, extra) in [
        ("event-standup", "EXDATE:20261015T170000Z"),
        ("event-team", "SEQUENCE:1\r\nEXDATE:20261022T170000Z"),
    ] {
        let mut event = store::event(&conn, id).unwrap().unwrap();
        event.ics = weekly(&event.ics, extra);
        event.recurring = true;
        store::save_event(&conn, &event).unwrap();
    }
    filed_in_work(&conn, "accepted", "");
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(shown_in(&conn), [team]);
    let released = store::event(&conn, "event-team").unwrap().unwrap();
    assert_eq!(released.calendar, work);
    assert!(released.recurring);
}

/// Both copies as a weekly series whose 15 Oct the organizer moved, with the
/// user's answer to that date on each: (Work's, Team's).
fn weekly_with_a_moved_date(conn: &Connection, work: &str, team: &str) {
    for (id, partstat) in [("event-standup", work), ("event-team", team)] {
        let mut event = store::event(conn, id).unwrap().unwrap();
        let moved = format!(
            "END:VEVENT\r\nBEGIN:VEVENT\r\nUID:inv-cal\r\n\
             RECURRENCE-ID:20261015T170000Z\r\nDTSTART:20261015T190000Z\r\n\
             DTEND:20261015T200000Z\r\nSUMMARY:Review\r\n\
             ORGANIZER:mailto:maya@example.com\r\n\
             ATTENDEE;PARTSTAT={partstat}:mailto:sam@example.org\r\n\
             END:VEVENT\r\nEND:VCALENDAR"
        );
        event.ics = event
            .ics
            .replace(
                "SUMMARY:Review",
                "SUMMARY:Review\r\nRRULE:FREQ=WEEKLY;COUNT=3",
            )
            .replace("END:VEVENT\r\nEND:VCALENDAR", &moved);
        event.recurring = true;
        store::save_event(conn, &event).unwrap();
    }
}

#[test]
fn a_moved_date_declined_here_stays_out_of_the_chosen_calendars_copy() {
    let conn = conn();
    accepted_in_two_calendars(&conn);
    weekly_with_a_moved_date(&conn, "ACCEPTED", "ACCEPTED");
    filed_in_work(&conn, "accepted", "");
    let mut filed = filed_event(&conn);
    let date = OCT_1 + 14 * DAY + 17 * 3600;
    filed.ics = invitations::without_moved(&filed.ics, date, false);
    filed.ics = recurrence::without_occurrence(&filed.ics, date, false).unwrap();
    store::save_event(&conn, &filed).unwrap();
    store::record_invite_response(&conn, "acct", "inv-cal", date, "declined", 0).unwrap();
    assert_eq!(shown_in(&conn).len(), 2);
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(shown_in(&conn).len(), 2);
}

#[test]
fn a_date_declined_in_another_app_is_not_answered_over() {
    // Nothing to add to the copy: nothing is sent.
    let conn = conn();
    accepted_in_two_calendars(&conn);
    weekly_with_a_moved_date(&conn, "ACCEPTED", "DECLINED");
    filed_in_work(&conn, "accepted", "");
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    let id = filed_event(&conn).id;
    assert_eq!(object_state(&conn, &id), "");

    // Something to add: that date goes up as it was answered there.
    let conn = super::conn();
    accepted_in_two_calendars(&conn);
    weekly_with_a_moved_date(&conn, "ACCEPTED", "DECLINED");
    filed_in_work(&conn, "accepted", "Bring slides");
    assert!(link_synced_invite(&conn, "inv-cal").unwrap());
    let id = filed_event(&conn).id;
    assert_eq!(object_state(&conn, &id), crate::caldav::store::CHANGED);
    let sent = crate::caldav::sync::outgoing(&conn, &id).unwrap().unwrap();
    assert!(sent.contains("PARTSTAT=DECLINED"), "{sent}");
}

#[test]
fn choosing_another_calendar_later_leaves_invitations_filed_here_where_they_are() {
    let conn = conn();
    let (work, team) = accepted_in_two_calendars(&conn);
    store::setting_set(&conn, INVITE_CALENDAR_SETTING_KEY, &json!(work)).unwrap();
    assert_eq!(accept(&conn, Response::Accepted).unwrap().calendar, work);
    store::setting_set(&conn, INVITE_CALENDAR_SETTING_KEY, &json!(team)).unwrap();
    assert!(!link_synced_invite(&conn, "inv-cal").unwrap());
    assert_eq!(filed_event(&conn).calendar, work);
}
