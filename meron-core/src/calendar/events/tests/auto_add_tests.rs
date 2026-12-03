use super::*;

const MAYA: &str = "maya@example.com";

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
    auto_file_invite(&conn, "acct", MAYA, "m1", &invite).unwrap();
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
    auto_file_invite(&conn, "acct", MAYA, "m1", &invite).unwrap();
    assert_eq!(filed(&conn).unwrap().id, event.id);
}

#[test]
fn the_organizers_revision_moves_an_added_invitation_and_a_cancel_takes_it_out() {
    let conn = conn();
    switch_on(&conn);
    auto_file_invite(
        &conn,
        "acct",
        MAYA,
        "m1",
        &request(0, "20261008T100000Z", "Review"),
    )
    .unwrap();
    let added = filed(&conn).unwrap();

    // Someone else's copy of a newer revision does not move it.
    let moved = request(1, "20261008T140000Z", "Review (moved)");
    auto_file_invite(&conn, "acct", "lee@example.com", "m2", &moved).unwrap();
    assert_eq!(filed(&conn).unwrap().start_at, added.start_at);

    auto_file_invite(&conn, "acct", MAYA, "m2", &moved).unwrap();
    let updated = filed(&conn).unwrap();
    assert_eq!(updated.id, added.id);
    assert_eq!(updated.title, "Review (moved)");
    assert_eq!(updated.start_at, moved.start);
    assert_eq!(updated.response, AUTO_ADDED_RESPONSE);

    auto_file_invite(&conn, "acct", MAYA, "m3", &cancel(2)).unwrap();
    assert_eq!(filed(&conn), None);
}

#[test]
fn answering_an_added_invitation_files_it_as_the_answer() {
    let conn = conn();
    switch_on(&conn);
    let invite = request(0, "20261008T100000Z", "Review");
    auto_file_invite(&conn, "acct", MAYA, "m1", &invite).unwrap();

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
    auto_file_invite(&conn, "acct", MAYA, "m1", &invite).unwrap();
    store::record_invite_response(&conn, "acct", "inv-a", 0, "declined", 0).unwrap();
    record_invite_event(&conn, "acct", "t", "m1", &invite, Response::Declined).unwrap();
    assert_eq!(filed(&conn), None);

    auto_file_invite(&conn, "acct", MAYA, "m1", &invite).unwrap();
    assert_eq!(filed(&conn), None);
}
