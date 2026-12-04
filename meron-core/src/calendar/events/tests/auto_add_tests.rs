use super::*;

const MAYA: &str = "maya@example.com";
const INBOX: &str = "INBOX";

fn request(sequence: i64, start: &str, summary: &str) -> Invite {
    crate::calendar::parse_invite(&format!(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-a\r\n\
         SEQUENCE:{sequence}\r\nDTSTART:{start}\r\nDTEND:{start}\r\nSUMMARY:{summary}\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    ))
    .unwrap()
}

fn cancel(sequence: i64) -> Invite {
    crate::calendar::parse_invite(&format!(
        "BEGIN:VCALENDAR\r\nMETHOD:CANCEL\r\nBEGIN:VEVENT\r\nUID:inv-a\r\n\
         SEQUENCE:{sequence}\r\nDTSTART:20261008T100000Z\r\nSTATUS:CANCELLED\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    ))
    .unwrap()
}

fn switch_on(conn: &Connection) {
    store::setting_set(conn, AUTO_ADD_INVITES_SETTING_KEY, &serde_json::json!(true)).unwrap();
}

fn filed(conn: &Connection) -> Option<store::CalendarEvent> {
    store::invite_event(conn, "acct", "inv-a").unwrap()
}

#[test]
fn an_unanswered_invitation_stays_out_of_the_calendar_while_the_setting_is_off() {
    let conn = conn();
    auto_file_invite(
        &conn,
        "acct",
        INBOX,
        MAYA,
        "m1",
        &request(0, "20261008T100000Z", "Review"),
    )
    .unwrap();
    assert_eq!(filed(&conn), None);
}

#[test]
fn an_unanswered_invitation_goes_in_the_calendar_on_this_device() {
    let conn = conn();
    switch_on(&conn);
    let invite = request(0, "20261008T100000Z", "Review");
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &invite).unwrap();
    let event = filed(&conn).unwrap();
    assert_eq!(event.title, "Review");
    assert_eq!(event.start_at, invite.start);
    assert_eq!(event.response, AUTO_ADDED_RESPONSE);
    assert_eq!(event.calendar, "");
    assert_eq!(event.message_id, "m1");
    // Nothing is answered for the user.
    assert_eq!(
        store::invite_response(&conn, "acct", "inv-a", 0).unwrap(),
        None
    );

    // Read again, it is not filed twice.
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &invite).unwrap();
    assert_eq!(filed(&conn).unwrap().id, event.id);
}

#[test]
fn the_organizers_revision_moves_an_added_invitation_and_a_cancel_takes_it_out() {
    let conn = conn();
    switch_on(&conn);
    auto_file_invite(
        &conn,
        "acct",
        INBOX,
        MAYA,
        "m1",
        &request(0, "20261008T100000Z", "Review"),
    )
    .unwrap();
    let added = filed(&conn).unwrap();

    // Someone else's copy of a newer revision does not move it.
    let moved = request(1, "20261008T140000Z", "Review (moved)");
    auto_file_invite(&conn, "acct", INBOX, "lee@example.com", "m2", &moved).unwrap();
    assert_eq!(filed(&conn).unwrap().start_at, added.start_at);

    auto_file_invite(&conn, "acct", INBOX, MAYA, "m2", &moved).unwrap();
    let updated = filed(&conn).unwrap();
    assert_eq!(updated.id, added.id);
    assert_eq!(updated.title, "Review (moved)");
    assert_eq!(updated.start_at, moved.start);
    assert_eq!(updated.response, AUTO_ADDED_RESPONSE);

    auto_file_invite(&conn, "acct", INBOX, MAYA, "m3", &cancel(2)).unwrap();
    assert_eq!(filed(&conn), None);
}

#[test]
fn answering_an_added_invitation_files_it_as_the_answer() {
    let conn = conn();
    switch_on(&conn);
    let invite = request(0, "20261008T100000Z", "Review");
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &invite).unwrap();

    record_invite_event(&conn, "acct", "t", "m1", &invite, Response::Accepted).unwrap();
    let answered = filed(&conn).unwrap();
    assert_eq!(answered.response, "accepted");
    assert_eq!(
        store::all_events(&conn)
            .unwrap()
            .iter()
            .filter(|event| event.invite_uid == "inv-a")
            .count(),
        1,
        "the unanswered copy gives way to the answered one"
    );
}

#[test]
fn a_declined_invitation_is_not_added_again() {
    let conn = conn();
    switch_on(&conn);
    let invite = request(0, "20261008T100000Z", "Review");
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &invite).unwrap();
    store::record_invite_response(&conn, "acct", "inv-a", 0, "declined", 0).unwrap();
    record_invite_event(&conn, "acct", "t", "m1", &invite, Response::Declined).unwrap();
    assert_eq!(filed(&conn), None);

    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &invite).unwrap();
    assert_eq!(filed(&conn), None);
}

#[test]
fn the_users_own_meeting_is_not_added() {
    let conn = conn();
    switch_on(&conn);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'Maya@example.com')",
        [],
    )
    .unwrap();
    // The copy of the invitation the user sent, in Sent or the Inbox alike.
    let invite = request(0, "20261008T100000Z", "Review");
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &invite).unwrap();
    assert_eq!(filed(&conn), None);
}

#[test]
fn an_invitation_in_sent_trash_or_junk_is_not_added() {
    let conn = conn();
    switch_on(&conn);
    let invite = request(0, "20261008T100000Z", "Review");
    for folder in ["Sent", "Trash", "Junk", "[Gmail]/Spam", "Drafts"] {
        auto_file_invite(&conn, "acct", folder, MAYA, "m1", &invite).unwrap();
        assert_eq!(filed(&conn), None, "{folder}");
    }
    // A folder of the user's own is as good as the Inbox.
    auto_file_invite(&conn, "acct", "Projects", MAYA, "m1", &invite).unwrap();
    assert!(filed(&conn).is_some());
}

#[test]
fn answering_keeps_the_notes_and_alerts_given_meanwhile() {
    let conn = conn();
    switch_on(&conn);
    let invite = request(0, "20261008T100000Z", "Review");
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &invite).unwrap();
    let mut added = filed(&conn).unwrap();
    added.notes = "Bring the slides".into();
    added.alerts = Some(vec![30]);
    store::save_event(&conn, &added).unwrap();

    record_invite_event(&conn, "acct", "t", "m1", &invite, Response::Accepted).unwrap();
    let answered = filed(&conn).unwrap();
    assert_eq!(answered.response, "accepted");
    assert_eq!(answered.notes, "Bring the slides");
    assert_eq!(answered.alerts, Some(vec![30]));
}

#[test]
fn an_added_invitation_stays_on_this_device_until_answered() {
    let conn = conn();
    switch_on(&conn);
    let work = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:standup\r\nDTSTART:20261005T090000Z\r\nDTEND:20261005T091500Z\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    let work = store::event(&conn, &work).unwrap().unwrap().calendar;
    auto_file_invite(
        &conn,
        "acct",
        INBOX,
        MAYA,
        "m1",
        &request(0, "20261008T100000Z", "Review"),
    )
    .unwrap();
    let added = filed(&conn).unwrap();
    let moved = update_event(
        &conn,
        &added.id,
        &EventInput {
            title: added.title.clone(),
            start: added.start_at,
            end: added.end_at,
            calendar: Some(work),
            ..Default::default()
        },
    );
    assert!(
        moved.unwrap_err().to_string().contains("unanswered"),
        "refused for being unanswered"
    );
    assert_eq!(filed(&conn).unwrap().calendar, "");
}

fn series() -> Invite {
    crate::calendar::parse_invite(&SERIES.replace("RRULE:", "SEQUENCE:0\r\nRRULE:")).unwrap()
}

fn added_series(conn: &Connection) -> store::CalendarEvent {
    store::invite_event(conn, "acct", "inv-s").unwrap().unwrap()
}

#[test]
fn a_cancellation_downloaded_first_keeps_the_request_out() {
    let conn = conn();
    switch_on(&conn);
    store::save_cached_message(
        &conn,
        "acct",
        INBOX,
        2,
        &crate::parse::Message {
            from_addr: MAYA.into(),
            message_id: "m2".into(),
            invite: Some(cancel(1)),
            ..Default::default()
        },
    )
    .unwrap();
    let invite = request(0, "20261008T100000Z", "Review");
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &invite).unwrap();
    assert_eq!(filed(&conn), None);
}

#[test]
fn a_stale_cancellation_leaves_a_reissued_meeting() {
    let conn = conn();
    switch_on(&conn);
    let reissued = request(2, "20261008T140000Z", "Review again");
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m3", &reissued).unwrap();
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m2", &cancel(1)).unwrap();
    assert_eq!(filed(&conn).unwrap().title, "Review again");
}

#[test]
fn an_attendee_line_already_declined_is_not_added() {
    let conn = conn();
    switch_on(&conn);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.com')",
        [],
    )
    .unwrap();
    let invite = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-a\r\n\
         DTSTART:20261008T100000Z\r\nDTEND:20261008T110000Z\r\nSUMMARY:Review\r\n\
         ORGANIZER:mailto:maya@example.com\r\n\
         ATTENDEE;PARTSTAT=DECLINED:mailto:sam@example.com\r\n\
         END:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &invite).unwrap();
    assert_eq!(filed(&conn), None);
}

#[test]
fn the_organizer_moves_or_cancels_one_date_of_an_added_series() {
    let conn = conn();
    switch_on(&conn);
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &series()).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1), week(2)]);

    let moved = occurrence_at(
        "20261015T170000Z",
        "SEQUENCE:1\r\nDTSTART:20261015T200000Z\r\nDTEND:20261015T210000Z\r\n",
    );
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m2", &moved).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1) + 3 * 3600, week(2)]);
    assert_eq!(added_series(&conn).response, AUTO_ADDED_RESPONSE);

    let mut called_off = occurrence_at(
        "20261022T170000Z",
        "SEQUENCE:1\r\nDTSTART:20261022T170000Z\r\nSTATUS:CANCELLED\r\n",
    );
    called_off.method = "cancel".into();
    called_off.cancelled = true;
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m3", &called_off).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1) + 3 * 3600]);

    // Answering the series keeps both.
    record_invite_event(&conn, "acct", "t", "m1", &series(), Response::Accepted).unwrap();
    assert_eq!(added_series(&conn).response, "accepted");
    assert_eq!(starts(&conn), vec![week(0), week(1) + 3 * 3600]);
}

#[test]
fn an_added_invitation_is_kept_up_to_date_once_the_setting_is_off() {
    let conn = conn();
    switch_on(&conn);
    auto_file_invite(
        &conn,
        "acct",
        INBOX,
        MAYA,
        "m1",
        &request(0, "20261008T100000Z", "Review"),
    )
    .unwrap();
    store::setting_set(
        &conn,
        AUTO_ADD_INVITES_SETTING_KEY,
        &serde_json::json!(false),
    )
    .unwrap();

    let moved = request(1, "20261008T140000Z", "Review (moved)");
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m2", &moved).unwrap();
    assert_eq!(filed(&conn).unwrap().start_at, moved.start);
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m3", &cancel(2)).unwrap();
    assert_eq!(filed(&conn), None);
}

fn download(conn: &Connection, uid: u32, from: &str, message_id: &str, invite: Invite) {
    store::save_cached_message(
        conn,
        "acct",
        INBOX,
        uid,
        &crate::parse::Message {
            from_addr: from.into(),
            message_id: message_id.into(),
            invite: Some(invite),
            ..Default::default()
        },
    )
    .unwrap();
}

#[test]
fn a_forwarded_cancellation_downloaded_first_does_not_keep_the_request_out() {
    let conn = conn();
    switch_on(&conn);
    download(&conn, 2, "lee@example.com", "m2", cancel(1));
    download(
        &conn,
        1,
        MAYA,
        "m1",
        request(0, "20261008T100000Z", "Review"),
    );
    assert!(filed(&conn).is_some());
}

#[test]
fn a_date_moved_before_the_series_downloaded_is_moved_once_it_is() {
    let conn = conn();
    switch_on(&conn);
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let moved = occurrence_at(
        "20261015T170000Z",
        "SEQUENCE:1\r\nDTSTART:20261015T200000Z\r\nDTEND:20261015T210000Z\r\n",
    );
    download(&conn, 2, MAYA, "m2", moved);
    download(&conn, 1, MAYA, "m1", series());
    assert_eq!(starts(&conn), vec![week(0), week(1) + 3 * 3600, week(2)]);
}

#[test]
fn a_date_moved_inside_an_unchanged_series_moves() {
    let conn = conn();
    switch_on(&conn);
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &series()).unwrap();
    let with_override = crate::calendar::parse_invite(&SERIES.replace(
        "END:VEVENT\r\nEND:VCALENDAR",
        "SEQUENCE:0\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID:20261015T170000Z\r\nSEQUENCE:1\r\nDTSTART:20261015T200000Z\r\n\
         DTEND:20261015T210000Z\r\nSUMMARY:Review\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR",
    ))
    .unwrap();
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m2", &with_override).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1) + 3 * 3600, week(2)]);
}

#[test]
fn a_series_with_a_date_already_declined_is_left_to_the_answer_flow() {
    let conn = conn();
    switch_on(&conn);
    let date = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    store::record_invite_response(&conn, "acct", "inv-s", date.recurrence_id, "declined", 0)
        .unwrap();
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &series()).unwrap();
    assert!(
        store::invite_event(&conn, "acct", "inv-s")
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_message_removed_while_downloading_adds_nothing() {
    let conn = conn();
    switch_on(&conn);
    store::remember_removed_uids(&conn, "acct", INBOX, &[1]).unwrap();
    download(
        &conn,
        1,
        MAYA,
        "m1",
        request(0, "20261008T100000Z", "Review"),
    );
    assert_eq!(filed(&conn), None);
}

#[test]
fn declined_on_another_device_takes_the_unanswered_event_out() {
    let conn = conn();
    switch_on(&conn);
    conn.execute(
        "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.com')",
        [],
    )
    .unwrap();
    download(
        &conn,
        1,
        MAYA,
        "m1",
        request(0, "20261008T100000Z", "Review"),
    );
    assert!(filed(&conn).is_some());
    synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:inv-a\r\nSEQUENCE:0\r\n\
         DTSTART:20261008T100000Z\r\nDTEND:20261008T100000Z\r\nSUMMARY:Review\r\n\
         ORGANIZER:mailto:maya@example.com\r\n\
         ATTENDEE;PARTSTAT=DECLINED:mailto:sam@example.com\r\n\
         END:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    link_synced_invite(&conn, "inv-a").unwrap();
    assert_eq!(filed(&conn), None);
    assert_eq!(
        store::invite_response(&conn, "acct", "inv-a", 0)
            .unwrap()
            .unwrap()
            .response,
        "declined"
    );
}

#[test]
fn a_date_moved_then_called_off_goes() {
    let conn = conn();
    switch_on(&conn);
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m1", &series()).unwrap();
    let moved = occurrence_at(
        "20261015T170000Z",
        "SEQUENCE:1\r\nDTSTART:20261015T200000Z\r\nDTEND:20261015T210000Z\r\n",
    );
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m2", &moved).unwrap();
    let mut called_off = occurrence_at(
        "20261015T170000Z",
        "SEQUENCE:2\r\nDTSTART:20261015T200000Z\r\nSTATUS:CANCELLED\r\n",
    );
    called_off.method = "cancel".into();
    called_off.cancelled = true;
    auto_file_invite(&conn, "acct", INBOX, MAYA, "m3", &called_off).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2)]);
}
