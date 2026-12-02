use super::*;

fn occurrence(extra: &str) -> crate::calendar::Invite {
    crate::calendar::parse_invite(&format!(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID:20261015T170000Z\r\n{extra}SUMMARY:Review\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    ))
    .unwrap()
}

#[test]
fn an_answer_about_one_occurrence_leaves_the_rest_of_the_series() {
    let conn = conn();
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    assert_eq!(starts(&conn), vec![week(0), week(1), week(2)]);

    // The second week moved an hour later, and accepted.
    let moved = occurrence("DTSTART:20261015T180000Z\r\nDTEND:20261015T190000Z\r\n");
    assert_eq!(moved.recurrence_id, week(1));
    record_invite_event(&conn, "acct", "t", "m", &moved, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1) + 3600, week(2)]);

    // Then declined: that week alone goes.
    record_invite_event(&conn, "acct", "t", "m", &moved, Response::Declined).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2)]);
    let event = store::invite_event(&conn, "acct", "inv-s")
        .unwrap()
        .unwrap();
    assert_eq!(event.response, "accepted", "the series' own answer stands");
}

#[test]
fn a_changed_occurrence_shows_its_own_title_and_location() {
    let conn = conn();
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let moved =
        occurrence("DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\nLOCATION:Room 9\r\n");
    let mut moved_ics = moved.clone();
    moved_ics.ics = moved
        .ics
        .replace("SUMMARY:Review", "SUMMARY:Review (offsite)");
    record_invite_event(&conn, "acct", "t", "m", &moved_ics, Response::Accepted).unwrap();
    let payload = events_payload(&conn, OCT_1, OCT_1 + 60 * DAY, false).unwrap();
    let items = payload["events"].as_array().unwrap();
    let details: Vec<(&str, &str)> = items
        .iter()
        .map(|item| {
            (
                item["title"].as_str().unwrap(),
                item["location"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        details,
        vec![
            ("Review", ""),
            ("Review (offsite)", "Room 9"),
            ("Review", "")
        ]
    );
}

#[test]
fn removing_a_cancelled_occurrence_keeps_the_rest_and_stops_offering_it() {
    let conn = conn();
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let cancel = crate::calendar::parse_invite(&format!(
        "BEGIN:VCALENDAR\r\nMETHOD:CANCEL\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID:20261015T170000Z\r\nDTSTART:20261015T170000Z\r\nSTATUS:CANCELLED\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    ))
    .unwrap();
    crate::store::save_cached_message(
        &conn,
        "acct",
        "INBOX",
        7,
        &crate::parse::Message {
            body: "Cancelled".into(),
            invite: Some(cancel.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let mine = std::collections::HashSet::new();
    let offered = crate::calendar::invite_json_for(&conn, "acct", &cancel, &mine);
    assert_ne!(offered["event_id"], "");

    crate::calendar::remove_from_calendar(
        &conn,
        "acct#INBOX#7",
        std::path::Path::new("/nonexistent"),
    )
    .unwrap();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    assert_eq!(starts(&conn), vec![week(0), week(2)]);
    let after = crate::calendar::invite_json_for(&conn, "acct", &cancel, &mine);
    assert_eq!(after["event_id"], "", "the occurrence is already out");
}

#[test]
fn occurrences_answered_without_their_series_stand_alone_and_fold_in_later() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\nLOCATION:Room 9\r\n",
    );
    let third = occurrence_at(
        "20261022T170000Z",
        "DTSTART:20261022T170000Z\r\nDTEND:20261022T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Accepted).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &third, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(1), week(2)]);

    // Declining one date leaves the other.
    record_invite_event(&conn, "acct", "t", "m", &third, Response::Declined).unwrap();
    assert_eq!(starts(&conn), vec![week(1)]);

    // Accepting the series takes the lone occurrence in, keeping its details.
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1), week(2)]);
    assert!(
        store::invite_occurrence_events(&conn, "acct", "inv-s")
            .unwrap()
            .is_empty()
    );
    let payload = events_payload(&conn, OCT_1, OCT_1 + 60 * DAY, false).unwrap();
    assert_eq!(payload["events"][1]["location"], "Room 9");

    // Declining the series takes everything.
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Declined).unwrap();
    assert!(starts(&conn).is_empty());
}

#[test]
fn a_moved_occurrence_at_a_newer_sequence_replaces_the_original() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series =
        crate::calendar::parse_invite(&SERIES.replace("RRULE:", "SEQUENCE:0\r\nRRULE:")).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let moved = occurrence_at(
        "20261015T170000Z",
        "SEQUENCE:1\r\nDTSTART:20261015T200000Z\r\nDTEND:20261015T210000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &moved, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1) + 3 * 3600, week(2)]);
}

#[test]
fn moving_an_occurrence_across_a_dst_change_keeps_the_series_wall_clock_time() {
    let conn = conn();
    let tz: Tz = "America/New_York".parse().unwrap();
    let at = |day: u32, hour: u32| {
        tz.with_ymd_and_hms(2026, 10, day, hour, 0, 0)
            .single()
            .unwrap()
            .timestamp()
    };
    let nov = |day: u32, hour: u32| {
        tz.with_ymd_and_hms(2026, 11, day, hour, 0, 0)
            .single()
            .unwrap()
            .timestamp()
    };
    let event = store::save_event(
        &conn,
        &CalendarEvent {
            id: "event-dst".into(),
            title: "Run".into(),
            start_at: at(30, 9),
            end_at: at(30, 10),
            recurring: true,
            rrule: "daily".into(),
            tzid: "America/New_York".into(),
            ..Default::default()
        },
    )
    .unwrap();
    // The Oct 31 09:00 occurrence moved a day on, to Nov 1 09:00 (after the
    // clocks go back).
    let input = EventInput {
        occurrence_start: at(31, 9),
        repeat: "daily".into(),
        ..input("Run", nov(1, 9), nov(1, 10))
    };
    let moved = series_input(&event, &input);
    assert_eq!(moved.start, at(31, 9), "still 09:00, a day later");
    assert_eq!(moved.end - moved.start, 3600);
}

#[test]
fn an_occurrence_declined_then_accepted_is_back_and_can_be_cancelled() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Declined).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1), week(2)]);
    let event = store::invite_event(&conn, "acct", "inv-s")
        .unwrap()
        .unwrap();
    assert!(!excludes_occurrence(&event, week(1)));
}

#[test]
fn an_occurrence_keeps_its_own_answer() {
    let conn = conn();
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Tentative).unwrap();
    let payload = events_payload(&conn, OCT_1, OCT_1 + 60 * DAY, false).unwrap();
    let answers: Vec<&str> = payload["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["response"].as_str().unwrap())
        .collect();
    assert_eq!(answers, vec!["accepted", "tentative", "accepted"]);
}

#[test]
fn editing_a_repeating_event_keeps_the_zone_it_was_made_in() {
    let conn = conn();
    store::save_event(
        &conn,
        &CalendarEvent {
            id: "event-tz".into(),
            title: "Run".into(),
            start_at: OCT_1,
            end_at: OCT_1 + 3600,
            recurring: true,
            rrule: "daily".into(),
            tzid: "Pacific/Chatham".into(),
            ..Default::default()
        },
    )
    .unwrap();
    update_event(
        &conn,
        "event-tz",
        &EventInput {
            repeat: "daily".into(),
            ..input("Long run", OCT_1, OCT_1 + 3600)
        },
    )
    .unwrap();
    let saved = store::event(&conn, "event-tz").unwrap().unwrap();
    assert_eq!(saved.title, "Long run");
    assert_eq!(saved.tzid, "Pacific/Chatham");
}

#[test]
fn answering_the_series_again_keeps_the_dates_already_dealt_with() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    // The second week declined, the third moved an hour and accepted.
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    let third = occurrence_at(
        "20261022T170000Z",
        "DTSTART:20261022T180000Z\r\nDTEND:20261022T190000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Declined).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &third, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2) + 3600]);

    record_invite_event(&conn, "acct", "t", "m", &series, Response::Tentative).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2) + 3600]);
}

#[test]
fn accepting_one_date_of_a_listed_exdate_keeps_the_others_excluded() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(&SERIES.replace(
        "RRULE:FREQ=WEEKLY;COUNT=3\r\n",
        "RRULE:FREQ=WEEKLY;COUNT=4\r\nEXDATE:20261015T170000Z,20261022T170000Z\r\n",
    ))
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(3)]);
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1), week(3)]);
}

#[test]
fn a_declined_rdate_occurrence_goes() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(&SERIES.replace(
        "RRULE:FREQ=WEEKLY;COUNT=3\r\n",
        "RDATE:20261015T170000Z\r\n",
    ))
    .unwrap();
    assert!(series.recurring);
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1)]);
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Declined).unwrap();
    assert_eq!(starts(&conn), vec![week(0)]);
}

#[test]
fn an_occurrence_moved_before_the_series_start_is_still_found() {
    let conn = conn();
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    // The first week, moved back into September.
    let early = occurrence_at(
        "20261008T170000Z",
        "DTSTART:20260924T170000Z\r\nDTEND:20260924T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &early, Response::Accepted).unwrap();
    let sept = OCT_1 - 30 * DAY;
    let payload = events_payload(&conn, sept, OCT_1, false).unwrap();
    let found: Vec<i64> = payload["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["start"].as_i64().unwrap())
        .collect();
    assert_eq!(found, vec![OCT_1 - 7 * DAY + 17 * 3600]);
}

#[test]
fn a_date_declined_before_the_series_stays_out_once_it_is_accepted() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    // What `respond` records for a decline about one date.
    store::record_invite_response(&conn, "acct", "inv-s", week(1), "declined", 0).unwrap();
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Declined).unwrap();

    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2)]);
}

#[test]
fn turning_an_occurrence_all_day_moves_the_series_by_whole_dates() {
    let conn = conn();
    let tz: Tz = "America/New_York".parse().unwrap();
    let local = |month: u32, day: u32, hour: u32| {
        tz.with_ymd_and_hms(2026, month, day, hour, 0, 0)
            .single()
            .unwrap()
            .timestamp()
    };
    let utc_date = |month: u32, day: u32| {
        chrono::NaiveDate::from_ymd_opt(2026, month, day)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp()
    };
    let event = store::save_event(
        &conn,
        &CalendarEvent {
            id: "event-convert".into(),
            title: "Run".into(),
            start_at: local(10, 1, 9),
            end_at: local(10, 1, 10),
            recurring: true,
            rrule: "daily".into(),
            tzid: "America/New_York".into(),
            ..Default::default()
        },
    )
    .unwrap();

    // The Nov 5 occurrence (after the clocks went back) made all-day, same date.
    let all_day = series_input(
        &event,
        &EventInput {
            all_day: true,
            occurrence_start: local(11, 5, 9),
            repeat: "daily".into(),
            ..input("Run", utc_date(11, 5), utc_date(11, 6))
        },
    );
    assert_eq!(all_day.start, utc_date(10, 1));
    assert_eq!(all_day.end, utc_date(10, 2));

    // And back: an all-day series made timed on one occurrence, a day later.
    let all_day_event = CalendarEvent {
        start_at: utc_date(10, 1),
        end_at: utc_date(10, 2),
        all_day: true,
        tzid: "America/New_York".into(),
        ..event
    };
    let timed = series_input(
        &all_day_event,
        &EventInput {
            occurrence_start: utc_date(11, 5),
            repeat: "daily".into(),
            ..input("Run", local(11, 6, 9), local(11, 6, 10))
        },
    );
    assert_eq!(timed.start, local(10, 2, 9));
    assert_eq!(timed.end - timed.start, 3600);
}

#[test]
fn an_update_that_excludes_an_answered_occurrence_keeps_it_out() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T180000Z\r\nDTEND:20261015T190000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1) + 3600, week(2)]);

    // The organizer then drops that date from the series.
    let update = crate::calendar::parse_invite(&SERIES.replace(
        "RRULE:FREQ=WEEKLY;COUNT=3\r\n",
        "RRULE:FREQ=WEEKLY;COUNT=3\r\nEXDATE:20261015T170000Z\r\nSEQUENCE:1\r\n",
    ))
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &update, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2)]);
}

#[test]
fn a_cancelled_override_is_not_shown() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(&SERIES.replace(
        "END:VEVENT\r\nEND:VCALENDAR",
        "END:VEVENT\r\nBEGIN:VEVENT\r\nUID:inv-s\r\nRECURRENCE-ID:20261015T170000Z\r\n\
         DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\nSTATUS:CANCELLED\r\n\
         SUMMARY:Review\r\nEND:VEVENT\r\nEND:VCALENDAR",
    ))
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2)]);
}

#[test]
fn a_moved_rdate_occurrence_replaces_the_original() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(&SERIES.replace(
        "RRULE:FREQ=WEEKLY;COUNT=3\r\n",
        "RDATE:20261015T170000Z\r\n",
    ))
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let moved = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T190000Z\r\nDTEND:20261015T200000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &moved, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1) + 2 * 3600]);
}

#[test]
fn an_occurrence_update_keeps_the_zone_it_defines() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    // 12:00 in a zone the update alone defines, the way Thunderbird names
    // one: its own TZID, pointing at São Paulo (UTC-3, no DST).
    let moved = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VTIMEZONE\r\nTZID:Custom Three\r\n\
         X-LIC-LOCATION:America/Sao_Paulo\r\nBEGIN:STANDARD\r\nDTSTART:19700101T000000\r\n\
         TZOFFSETFROM:-0300\r\nTZOFFSETTO:-0300\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID:20261015T170000Z\r\nDTSTART;TZID=Custom Three:20261016T120000\r\n\
         DTEND;TZID=Custom Three:20261016T130000\r\nSUMMARY:Review\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &moved, Response::Accepted).unwrap();
    // 12:00 -03:00 on the 16th is 15:00Z, 22 hours after the original 17:00Z.
    assert_eq!(moved.start, week(1) + 22 * 3600);
    assert_eq!(starts(&conn), vec![week(0), week(1) + 22 * 3600, week(2)]);
}

#[test]
fn a_cancelled_lone_occurrence_stays_out_when_the_series_is_accepted() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Accepted).unwrap();
    let cancel = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:CANCEL\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID:20261015T170000Z\r\nDTSTART:20261015T170000Z\r\nSTATUS:CANCELLED\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    crate::store::save_cached_message(
        &conn,
        "acct",
        "INBOX",
        8,
        &crate::parse::Message {
            body: "Cancelled".into(),
            invite: Some(cancel),
            ..Default::default()
        },
    )
    .unwrap();
    crate::calendar::remove_from_calendar(
        &conn,
        "acct#INBOX#8",
        std::path::Path::new("/nonexistent"),
    )
    .unwrap();
    assert!(starts(&conn).is_empty());

    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2)]);
}

#[test]
fn an_occurrence_made_all_day_is_all_day_on_its_date() {
    let conn = conn();
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let all_day = occurrence_at(
        "20261015T170000Z",
        "DTSTART;VALUE=DATE:20261015\r\nDTEND;VALUE=DATE:20261016\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &all_day, Response::Accepted).unwrap();
    let payload = events_payload(&conn, OCT_1, OCT_1 + 60 * DAY, false).unwrap();
    let items = payload["events"].as_array().unwrap();
    assert_eq!(items.len(), 3, "{payload}");
    let day = items.iter().find(|item| item["all_day"] == true).unwrap();
    assert_eq!(day["start"], OCT_1 + 14 * DAY);
    assert_eq!(day["end"], OCT_1 + 15 * DAY);
    assert_eq!(
        items.iter().filter(|item| item["all_day"] == false).count(),
        2
    );
}

#[test]
fn a_this_and_future_override_keeps_every_later_occurrence() {
    let conn = conn();
    let series = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-f\r\n\
         DTSTART:20261008T170000Z\r\nDTEND:20261008T180000Z\r\nSUMMARY:Daily\r\n\
         RRULE:FREQ=DAILY;COUNT=5\r\nORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\n\
         BEGIN:VEVENT\r\nUID:inv-f\r\nRECURRENCE-ID;RANGE=THISANDFUTURE:20261009T170000Z\r\n\
         DTSTART:20261009T190000Z\r\nDTEND:20261009T200000Z\r\nSUMMARY:Daily\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    assert_eq!(starts(&conn).len(), 5);
}

#[test]
fn an_all_day_this_and_future_override_makes_every_later_occurrence_all_day() {
    let conn = conn();
    let series = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-d\r\n\
         DTSTART:20261008T170000Z\r\nDTEND:20261008T180000Z\r\nSUMMARY:Daily\r\n\
         RRULE:FREQ=DAILY;COUNT=5\r\nORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\n\
         BEGIN:VEVENT\r\nUID:inv-d\r\nRECURRENCE-ID;RANGE=THISANDFUTURE:20261009T170000Z\r\n\
         DTSTART;VALUE=DATE:20261009\r\nDTEND;VALUE=DATE:20261010\r\nSUMMARY:Daily\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let payload = events_payload(&conn, OCT_1, OCT_1 + 30 * DAY, false).unwrap();
    let items: Vec<(i64, i64, bool)> = payload["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["start"].as_i64().unwrap(),
                item["end"].as_i64().unwrap(),
                item["all_day"].as_bool().unwrap(),
            )
        })
        .collect();
    let day = |n: i64| OCT_1 + (7 + n) * DAY;
    assert_eq!(
        items,
        vec![
            (day(0) + 17 * 3600, day(0) + 18 * 3600, false),
            (day(1), day(2), true),
            (day(2), day(3), true),
            (day(3), day(4), true),
            (day(4), day(5), true),
        ]
    );
}

#[test]
fn a_this_and_future_override_lends_its_length_to_every_later_occurrence() {
    let conn = conn();
    let series = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-l\r\n\
         DTSTART:20261008T170000Z\r\nDTEND:20261008T180000Z\r\nSUMMARY:Daily\r\n\
         RRULE:FREQ=DAILY;COUNT=4\r\nORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\n\
         BEGIN:VEVENT\r\nUID:inv-l\r\nRECURRENCE-ID;RANGE=THISANDFUTURE:20261009T170000Z\r\n\
         DTSTART:20261009T170000Z\r\nDTEND:20261009T190000Z\r\nSUMMARY:Daily\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let payload = events_payload(&conn, OCT_1, OCT_1 + 30 * DAY, false).unwrap();
    let lengths: Vec<i64> = payload["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["end"].as_i64().unwrap() - item["start"].as_i64().unwrap())
        .collect();
    assert_eq!(lengths, vec![3600, 7200, 7200, 7200]);
}

#[test]
fn occurrences_starting_together_get_their_own_keys() {
    let conn = conn();
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    // The second week moved onto the third's start, for longer.
    let moved = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261022T170000Z\r\nDTEND:20261022T190000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &moved, Response::Accepted).unwrap();
    let payload = events_payload(&conn, OCT_1, OCT_1 + 60 * DAY, false).unwrap();
    let keys: Vec<&str> = payload["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys.len(), 3);
    let unique: std::collections::HashSet<&&str> = keys.iter().collect();
    assert_eq!(unique.len(), 3, "{keys:?}");
}

#[test]
fn an_occurrence_moved_onto_another_keeps_both() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let moved = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261022T170000Z\r\nDTEND:20261022T180000Z\r\nLOCATION:Room 9\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &moved, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2), week(2)]);
}

#[test]
fn an_all_day_this_and_future_override_counts_dates_across_spring_forward() {
    let conn = conn();
    let series = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-dst\r\n\
         DTSTART;TZID=America/New_York:20260305T090000\r\n\
         DTEND;TZID=America/New_York:20260305T100000\r\nSUMMARY:Daily\r\n\
         RRULE:FREQ=DAILY;COUNT=5\r\nORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\n\
         BEGIN:VEVENT\r\nUID:inv-dst\r\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE;TZID=America/New_York:20260307T090000\r\n\
         DTSTART;VALUE=DATE:20260307\r\nDTEND;VALUE=DATE:20260308\r\nSUMMARY:Daily\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let march = |day: u32| {
        chrono::NaiveDate::from_ymd_opt(2026, 3, day)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp()
    };
    let payload = events_payload(&conn, march(1), march(20), false).unwrap();
    let all_day: Vec<i64> = payload["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["all_day"] == true)
        .map(|item| item["start"].as_i64().unwrap())
        .collect();
    assert_eq!(all_day, vec![march(7), march(8), march(9)]);
}

#[test]
fn cancelling_this_and_future_takes_out_the_rest_of_the_series() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let cancel = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:CANCEL\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE:20261015T170000Z\r\n\
         DTSTART:20261015T170000Z\r\nSTATUS:CANCELLED\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &cancel, Response::Declined).unwrap();
    assert_eq!(starts(&conn), vec![week(0)]);
    let event = store::invite_event(&conn, "acct", "inv-s")
        .unwrap()
        .unwrap();
    assert!(excludes_occurrence(&event, week(1)));
    assert!(excludes_occurrence(&event, week(2)));
    assert!(!excludes_occurrence(&event, week(0)));
}

#[test]
fn a_series_cut_short_stays_cut_when_answered_again() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let cancel = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:CANCEL\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE:20261015T170000Z\r\n\
         DTSTART:20261015T170000Z\r\nSTATUS:CANCELLED\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &cancel, Response::Declined).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Tentative).unwrap();
    assert_eq!(starts(&conn), vec![week(0)]);
}

#[test]
fn cancelling_this_and_future_takes_out_later_lone_occurrences() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    for (rid, start) in [
        ("20261008T170000Z", "20261008"),
        ("20261015T170000Z", "20261015"),
        ("20261022T170000Z", "20261022"),
    ] {
        let occurrence = occurrence_at(
            rid,
            &format!("DTSTART:{start}T170000Z\r\nDTEND:{start}T180000Z\r\n"),
        );
        record_invite_event(&conn, "acct", "t", "m", &occurrence, Response::Accepted).unwrap();
    }
    assert_eq!(starts(&conn), vec![week(0), week(1), week(2)]);
    let cancel = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:CANCEL\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE:20261015T170000Z\r\n\
         DTSTART:20261015T170000Z\r\nSTATUS:CANCELLED\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    assert!(cancel.this_and_future);
    record_invite_event(&conn, "acct", "t", "m", &cancel, Response::Declined).unwrap();
    assert_eq!(starts(&conn), vec![week(0)]);
}

#[test]
fn a_this_and_future_cancellation_before_the_series_keeps_the_rest_out() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Accepted).unwrap();
    let cancel = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:CANCEL\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE:20261015T170000Z\r\n\
         DTSTART:20261015T170000Z\r\nSTATUS:CANCELLED\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    crate::store::save_cached_message(
        &conn,
        "acct",
        "INBOX",
        9,
        &crate::parse::Message {
            body: "Cancelled".into(),
            invite: Some(cancel),
            ..Default::default()
        },
    )
    .unwrap();
    crate::calendar::remove_from_calendar(
        &conn,
        "acct#INBOX#9",
        std::path::Path::new("/nonexistent"),
    )
    .unwrap();
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0)]);
}

#[test]
fn an_answered_invitation_can_be_put_back_without_answering_again() {
    let conn = conn();
    let invite = crate::calendar::parse_invite(SERIES).unwrap();
    crate::store::save_cached_message(
        &conn,
        "acct",
        "INBOX",
        10,
        &crate::parse::Message {
            body: "Invitation".into(),
            message_id: "inv@x".into(),
            invite: Some(invite.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let missing = std::path::Path::new("/nonexistent");
    // Not answered yet: nothing to put back.
    assert!(crate::calendar::add_to_calendar(&conn, "acct#INBOX#10", "t", missing).is_err());

    store::record_invite_response(&conn, "acct", "inv-s", 0, "tentative", 0).unwrap();
    let id = crate::calendar::add_to_calendar(&conn, "acct#INBOX#10", "t", missing).unwrap();
    let event = store::invite_event(&conn, "acct", "inv-s")
        .unwrap()
        .unwrap();
    assert_eq!(event.id, id);
    assert_eq!(event.response, "tentative");
    assert_eq!(event.message_id, "inv@x");
}

const MOVED_ON: &str = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-m\r\n\
     SEQUENCE:0\r\nDTSTART:20261008T170000Z\r\nDTEND:20261008T180000Z\r\nSUMMARY:Daily\r\n\
     RRULE:FREQ=DAILY;COUNT=5\r\nORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\n\
     BEGIN:VEVENT\r\nUID:inv-m\r\nSEQUENCE:1\r\n\
     RECURRENCE-ID;RANGE=THISANDFUTURE:20261009T170000Z\r\n\
     DTSTART:20261009T190000Z\r\nDTEND:20261009T200000Z\r\nSUMMARY:Daily\r\n\
     ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

#[test]
fn an_embedded_this_and_future_override_moves_every_later_occurrence() {
    let conn = conn();
    let series = crate::calendar::parse_invite(MOVED_ON).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let day = |n: i64| OCT_1 + (7 + n) * DAY;
    assert_eq!(
        starts(&conn),
        vec![
            day(0) + 17 * 3600,
            day(1) + 19 * 3600,
            day(2) + 19 * 3600,
            day(3) + 19 * 3600,
            day(4) + 19 * 3600,
        ]
    );
}

#[test]
fn a_declined_date_after_a_this_and_future_move_goes() {
    let conn = conn();
    let series = crate::calendar::parse_invite(MOVED_ON).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let third = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-m\r\n\
         RECURRENCE-ID:20261010T170000Z\r\nDTSTART:20261010T190000Z\r\n\
         DTEND:20261010T200000Z\r\nSUMMARY:Daily\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &third, Response::Declined).unwrap();
    let day = |n: i64| OCT_1 + (7 + n) * DAY;
    assert_eq!(
        starts(&conn),
        vec![
            day(0) + 17 * 3600,
            day(1) + 19 * 3600,
            day(3) + 19 * 3600,
            day(4) + 19 * 3600,
        ]
    );
}

#[test]
fn accepting_again_after_a_this_and_future_decline_brings_it_back() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let from_second = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE:20261015T170000Z\r\n\
         DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\nSUMMARY:Review\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    record_invite_event(&conn, "acct", "t", "m", &from_second, Response::Declined).unwrap();
    assert_eq!(starts(&conn), vec![week(0)]);

    // Just the third accepted on its own: back, with the second still out.
    let third = occurrence_at(
        "20261022T170000Z",
        "DTSTART:20261022T170000Z\r\nDTEND:20261022T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &third, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2)]);
    let event = store::invite_event(&conn, "acct", "inv-s")
        .unwrap()
        .unwrap();
    assert!(!excludes_occurrence(&event, week(2)));
    assert!(excludes_occurrence(&event, week(1)));

    // The whole range accepted again: everything is back.
    record_invite_event(&conn, "acct", "t", "m", &from_second, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(1), week(2)]);
}

#[test]
fn notes_on_a_lone_occurrence_join_the_series_it_folds_into() {
    let conn = conn();
    let second = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &second, Response::Accepted).unwrap();
    let alone = store::invite_occurrence_event(&conn, "acct", "inv-s", second.recurrence_id)
        .unwrap()
        .unwrap();
    update_event(
        &conn,
        &alone.id,
        &EventInput {
            notes: "Bring the Q3 numbers".into(),
            ..input("", 1, 2)
        },
    )
    .unwrap();
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let event = store::invite_event(&conn, "acct", "inv-s")
        .unwrap()
        .unwrap();
    assert_eq!(event.notes, "Bring the Q3 numbers");
}

#[test]
fn a_repeating_invitation_without_an_end_lasts_an_instant() {
    let conn = conn();
    let series =
        crate::calendar::parse_invite(&SERIES.replace("DTEND:20261008T180000Z\r\n", "")).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let payload = events_payload(&conn, OCT_1, OCT_1 + 60 * DAY, false).unwrap();
    for item in payload["events"].as_array().unwrap() {
        assert_eq!(item["end"], item["start"], "{payload}");
    }
}

#[test]
fn a_floating_override_in_a_utc_series_is_device_local() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let local_tz = crate::calendar::local_tz();
    let floating = local_tz
        .with_ymd_and_hms(2026, 10, 15, 20, 0, 0)
        .single()
        .unwrap()
        .timestamp();
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let moved = occurrence_at(
        "20261015T170000Z",
        "DTSTART:20261015T200000\r\nDTEND:20261015T210000\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &moved, Response::Accepted).unwrap();
    let mut expected = vec![week(0), floating, week(2)];
    expected.sort();
    assert_eq!(starts(&conn), expected);
}

#[test]
fn a_date_accepted_again_past_a_cut_survives_the_series_being_answered_again() {
    let conn = conn();
    let week = |n: i64| OCT_1 + 7 * DAY + 17 * 3600 + n * 7 * DAY;
    let series = crate::calendar::parse_invite(SERIES).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &series, Response::Accepted).unwrap();
    let from_second = crate::calendar::parse_invite(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:inv-s\r\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE:20261015T170000Z\r\n\
         DTSTART:20261015T170000Z\r\nDTEND:20261015T180000Z\r\nSUMMARY:Review\r\n\
         ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    store::record_invite_response(&conn, "acct", "inv-s", week(1), "declined", 0).unwrap();
    store::mark_this_and_future(&conn, "acct", "inv-s", week(1)).unwrap();
    record_invite_event(&conn, "acct", "t", "m", &from_second, Response::Declined).unwrap();
    let third = occurrence_at(
        "20261022T170000Z",
        "DTSTART:20261022T170000Z\r\nDTEND:20261022T180000Z\r\n",
    );
    record_invite_event(&conn, "acct", "t", "m", &third, Response::Accepted).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2)]);

    record_invite_event(&conn, "acct", "t", "m", &series, Response::Tentative).unwrap();
    assert_eq!(starts(&conn), vec![week(0), week(2)]);
}

/// Every event in the first sixty days from [`OCT_1`], with its own fields.
fn items(conn: &Connection) -> Vec<Value> {
    events_payload(conn, OCT_1, OCT_1 + 60 * DAY, false).unwrap()["events"]
        .as_array()
        .unwrap()
        .clone()
}

fn daily_series(conn: &Connection) -> (String, i64) {
    let first = OCT_1 + 9 * 3600;
    let created = create_event(
        conn,
        &EventInput {
            repeat: "daily".into(),
            ..input("Standup", first, first + 900)
        },
    )
    .unwrap();
    (created["event"]["id"].as_str().unwrap().to_string(), first)
}

#[test]
fn one_occurrence_of_a_series_made_here_changes_on_its_own() {
    let conn = conn();
    let (id, first) = daily_series(&conn);
    let second = items(&conn)[1].clone();
    let rid = second["occurrence"].as_i64().unwrap();
    // Wall-clock days: a DST change could move the instant by an hour.
    assert!((rid - (first + DAY)).abs() <= 3600);

    // Moved to the afternoon, an hour long, with its own title and notes.
    let moved = rid + 5 * 3600;
    update_event(
        &conn,
        &id,
        &EventInput {
            notes: "Demo day".into(),
            repeat: "daily".into(),
            recurrence_id: Some(rid),
            ..input("Standup demo", moved, moved + 3600)
        },
    )
    .unwrap();
    let saved = store::event(&conn, &id).unwrap().unwrap();
    assert_eq!(saved.start_at, first, "the series stays where it was");
    assert_eq!(saved.title, "Standup");
    assert!(saved.recurring);

    let all = items(&conn);
    assert_eq!(all[0]["start"], first);
    assert_eq!(all[0]["title"], "Standup");
    assert_eq!(all[1]["start"], moved);
    assert_eq!(all[1]["end"], moved + 3600);
    assert_eq!(all[1]["title"], "Standup demo");
    assert_eq!(all[1]["notes"], "Demo day");
    // Still named by when the rule puts it, so it can be changed again.
    assert_eq!(all[1]["occurrence"], rid);
    assert_eq!(all[1]["occurrence_changed"], true);
    assert_eq!(all[0]["occurrence_changed"], false);
    assert_eq!(all[2]["title"], "Standup");
    assert!(
        !all.iter().any(|item| item["start"] == rid),
        "not shown twice"
    );

    // Changed again: the newer change replaces the first.
    update_event(
        &conn,
        &id,
        &EventInput {
            repeat: "daily".into(),
            recurrence_id: Some(rid),
            ..input("Standup", rid + 1800, rid + 2700)
        },
    )
    .unwrap();
    let all = items(&conn);
    assert_eq!(all[1]["start"], rid + 1800);
    assert_eq!(all[1]["title"], "Standup");
    assert_eq!(
        all.iter().filter(|item| item["occurrence"] == rid).count(),
        1
    );
}

#[test]
fn one_occurrence_can_be_deleted_and_brought_back() {
    let conn = conn();
    let (id, _) = daily_series(&conn);
    let before = items(&conn);
    let rid = before[2]["occurrence"].as_i64().unwrap();

    let deleted = delete_occurrence(&conn, &id, rid).unwrap();
    let after = items(&conn);
    assert_eq!(after.len(), before.len() - 1);
    assert!(!after.iter().any(|item| item["occurrence"] == rid));
    assert!(
        store::event(&conn, &id).unwrap().is_some(),
        "the series stays"
    );

    // Another date changed before the undo keeps its change.
    let other = before[4]["occurrence"].as_i64().unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(other),
            ..input("Retro", other, other + 900)
        },
    )
    .unwrap();

    restore_event(&conn, &deleted["restore"]).unwrap();
    let restored = items(&conn);
    assert_eq!(restored.len(), before.len());
    assert!(restored.iter().any(|item| item["occurrence"] == rid));
    let retro = restored
        .iter()
        .find(|item| item["occurrence"] == other)
        .unwrap();
    assert_eq!(retro["title"], "Retro");
}

#[test]
fn a_date_of_a_series_that_stopped_repeating_is_refused() {
    let conn = conn();
    let (id, first) = daily_series(&conn);
    let rid = items(&conn)[1]["occurrence"].as_i64().unwrap();
    // Made a one-off elsewhere while the editor was open.
    update_event(&conn, &id, &input("Standup", first, first + 900)).unwrap();
    let err = update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(rid),
            ..input("Changed", rid, rid + 900)
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("does not repeat"), "{err}");
    assert_eq!(store::event(&conn, &id).unwrap().unwrap().title, "Standup");
}

#[test]
fn notes_cleared_for_one_date_stay_cleared() {
    let conn = conn();
    let first = OCT_1 + 9 * 3600;
    let created = create_event(
        &conn,
        &EventInput {
            repeat: "daily".into(),
            notes: "Agenda".into(),
            location: "Room 1".into(),
            ..input("Standup", first, first + 900)
        },
    )
    .unwrap();
    let id = created["event"]["id"].as_str().unwrap().to_string();
    let rid = items(&conn)[1]["occurrence"].as_i64().unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(rid),
            ..input("Standup", rid, rid + 900)
        },
    )
    .unwrap();
    let all = items(&conn);
    assert_eq!(all[1]["notes"], "");
    assert_eq!(all[1]["location"], "");
    assert_eq!(all[2]["notes"], "Agenda");
}

#[test]
fn dates_changed_on_their_own_move_with_the_series() {
    let conn = conn();
    let (id, first) = daily_series(&conn);
    let before = items(&conn);
    let gone = before[1]["occurrence"].as_i64().unwrap();
    let changed = before[2]["occurrence"].as_i64().unwrap();
    delete_occurrence(&conn, &id, gone).unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(changed),
            ..input("Demo", changed + 5 * 3600, changed + 6 * 3600)
        },
    )
    .unwrap();
    // The whole series an hour later.
    update_event(
        &conn,
        &id,
        &EventInput {
            repeat: "daily".into(),
            ..input("Standup", first + 3600, first + 3600 + 900)
        },
    )
    .unwrap();
    let after = items(&conn);
    assert!(
        !after.iter().any(|item| item["occurrence"] == gone + 3600),
        "the excluded date stays out"
    );
    let demo: Vec<_> = after
        .iter()
        .filter(|item| item["occurrence"] == changed + 3600)
        .collect();
    assert_eq!(demo.len(), 1);
    assert_eq!(demo[0]["title"], "Demo");
    assert_eq!(demo[0]["start"], changed + 5 * 3600);
    assert_eq!(after.len(), before.len() - 1);
}

#[test]
fn a_synced_series_moved_here_keeps_its_excluded_dates() {
    let conn = conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:standup\r\nDTSTART:20261005T090000Z\r\nDTEND:20261005T091500Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    delete_occurrence(&conn, &id, OCT_1 + 5 * DAY + 9 * 3600).unwrap();
    assert_eq!(starts(&conn).len(), 4);
    let event = store::event(&conn, &id).unwrap().unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            repeat: event.rrule.clone(),
            calendar: Some(String::new()),
            ..input("Standup", event.start_at, event.end_at)
        },
    )
    .unwrap();
    assert!(
        store::event(&conn, &id)
            .unwrap()
            .unwrap()
            .calendar
            .is_empty()
    );
    assert_eq!(starts(&conn).len(), 4);
}

#[test]
fn a_synced_series_sends_its_changed_occurrence() {
    let conn = conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:standup\r\nDTSTART:20261005T090000Z\r\nDTEND:20261005T091500Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    let rid = OCT_1 + 5 * DAY + 9 * 3600; // 6 October, 09:00Z
    update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(rid),
            ..input("Standup", rid + 3600, rid + 4500)
        },
    )
    .unwrap();
    let saved = store::event(&conn, &id).unwrap().unwrap();
    assert!(
        saved.ics.contains("RECURRENCE-ID:20261006T090000Z"),
        "{}",
        saved.ics
    );
    assert!(
        saved.ics.contains("DTSTART:20261006T100000Z"),
        "{}",
        saved.ics
    );
    let object = crate::caldav::store::object_for_event(&conn, &id)
        .unwrap()
        .unwrap();
    assert_eq!(object.state, crate::caldav::store::CHANGED);
    assert_eq!(starts(&conn).len(), 5);
    assert!(starts(&conn).contains(&(rid + 3600)));

    delete_occurrence(&conn, &id, OCT_1 + 6 * DAY + 9 * 3600).unwrap();
    let saved = store::event(&conn, &id).unwrap().unwrap();
    assert!(
        saved.ics.contains("EXDATE:20261007T090000Z"),
        "{}",
        saved.ics
    );
    assert_eq!(starts(&conn).len(), 4);
}

#[test]
fn one_date_of_an_all_day_series_moves_by_dates() {
    let conn = conn();
    let created = create_event(
        &conn,
        &EventInput {
            title: "Gym".into(),
            start: OCT_1,
            end: OCT_1 + DAY,
            all_day: true,
            repeat: "weekly".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let id = created["event"]["id"].as_str().unwrap().to_string();
    let rid = OCT_1 + 7 * DAY;
    update_event(
        &conn,
        &id,
        &EventInput {
            title: "Gym".into(),
            start: rid + DAY,
            end: rid + 2 * DAY,
            all_day: true,
            recurrence_id: Some(rid),
            ..Default::default()
        },
    )
    .unwrap();
    let ics = store::event(&conn, &id).unwrap().unwrap().ics;
    assert!(ics.contains("RECURRENCE-ID;VALUE=DATE:20261008"), "{ics}");
    let all = items(&conn);
    let starts: Vec<i64> = all
        .iter()
        .map(|item| item["start"].as_i64().unwrap())
        .collect();
    assert_eq!(&starts[..3], &[OCT_1, rid + DAY, OCT_1 + 14 * DAY]);
    assert_eq!(all[1]["all_day"], true);
}

#[test]
fn a_date_the_series_no_longer_has_is_refused() {
    let conn = conn();
    let (id, first) = daily_series(&conn);
    let rid = items(&conn)[1]["occurrence"].as_i64().unwrap();
    // Moved half an hour later elsewhere while the editor was open.
    update_event(
        &conn,
        &id,
        &EventInput {
            repeat: "daily".into(),
            ..input("Standup", first + 1800, first + 2700)
        },
    )
    .unwrap();
    assert!(delete_occurrence(&conn, &id, rid).is_err());
    let malformed = EventInput::from_params(&json!({
        "title": "Changed", "start": rid, "end": rid + 900, "repeat": "daily", "recurrence_id": "soon",
    }));
    assert!(update_event(&conn, &id, &malformed).is_err());
    assert_eq!(store::event(&conn, &id).unwrap().unwrap().title, "Standup");
    // Already deleted: not again.
    let current = items(&conn)[1]["occurrence"].as_i64().unwrap();
    delete_occurrence(&conn, &id, current).unwrap();
    assert!(delete_occurrence(&conn, &id, current).is_err());
}

#[test]
fn a_date_moved_alone_still_follows_the_series_name() {
    let conn = conn();
    let (id, first) = daily_series(&conn);
    let rid = items(&conn)[1]["occurrence"].as_i64().unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(rid),
            ..input("Standup", rid + 3600, rid + 4500)
        },
    )
    .unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            repeat: "daily".into(),
            ..input("Daily sync", first, first + 900)
        },
    )
    .unwrap();
    let moved = items(&conn)
        .into_iter()
        .find(|item| item["occurrence"] == rid)
        .unwrap();
    assert_eq!(moved["title"], "Daily sync");
    assert_eq!(moved["start"], rid + 3600);
}

#[test]
fn the_start_of_a_change_to_all_later_dates_is_not_changed_alone() {
    let conn = conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:standup\r\nDTSTART:20261005T090000Z\r\nDTEND:20261005T091500Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:standup\r\nRECURRENCE-ID;RANGE=THISANDFUTURE:20261007T090000Z\r\nDTSTART:20261007T100000Z\r\nDTEND:20261007T101500Z\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    let rid = OCT_1 + 6 * DAY + 9 * 3600;
    assert!(delete_occurrence(&conn, &id, rid).is_err());
}

#[test]
fn a_date_a_server_changed_keeps_its_own_details_when_moved_again() {
    let conn = conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:standup\r\nDTSTART:20261005T090000Z\r\nDTEND:20261005T091500Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:standup\r\nRECURRENCE-ID:20261007T090000Z\r\nDTSTART:20261007T100000Z\r\nDTEND:20261007T101500Z\r\nSUMMARY:Standup\r\nATTENDEE;CN=Guest:mailto:guest@example.com\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    let rid = OCT_1 + 6 * DAY + 9 * 3600;
    update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(rid),
            ..input("Standup", rid + 2 * 3600, rid + 2 * 3600 + 900)
        },
    )
    .unwrap();
    let ics = store::event(&conn, &id).unwrap().unwrap().ics;
    assert!(ics.contains("mailto:guest@example.com"), "{ics}");
    assert!(ics.contains("TRIGGER:-PT5M"), "{ics}");
    assert_eq!(ics.matches("RECURRENCE-ID").count(), 1, "{ics}");
    assert!(starts(&conn).contains(&(rid + 2 * 3600)));
}

#[test]
fn undoing_a_deleted_date_the_series_moved_away_from_is_refused() {
    let conn = conn();
    let (id, first) = daily_series(&conn);
    let rid = items(&conn)[1]["occurrence"].as_i64().unwrap();
    let deleted = delete_occurrence(&conn, &id, rid).unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            repeat: "daily".into(),
            ..input("Standup", first + 3600, first + 4500)
        },
    )
    .unwrap();
    assert!(restore_event(&conn, &deleted["restore"]).is_err());
}

#[test]
fn a_series_made_a_one_off_drops_its_changed_dates() {
    let conn = conn();
    let (id, first) = daily_series(&conn);
    let rid = items(&conn)[1]["occurrence"].as_i64().unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(rid),
            ..input("Demo", rid + 3600, rid + 4500)
        },
    )
    .unwrap();
    update_event(&conn, &id, &input("Standup", first, first + 900)).unwrap();
    let ics = store::event(&conn, &id).unwrap().unwrap().ics;
    assert!(!ics.contains("RECURRENCE-ID"), "{ics}");
    assert_eq!(items(&conn).len(), 1);
}

#[test]
fn a_date_renamed_alone_moves_with_the_series() {
    let conn = conn();
    let (id, first) = daily_series(&conn);
    let rid = items(&conn)[1]["occurrence"].as_i64().unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(rid),
            ..input("Demo", rid, rid + 900)
        },
    )
    .unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            repeat: "daily".into(),
            ..input("Standup", first + 3600, first + 4500)
        },
    )
    .unwrap();
    let demo = items(&conn)
        .into_iter()
        .find(|item| item["title"] == "Demo")
        .unwrap();
    assert_eq!(demo["start"], rid + 3600);
    assert_eq!(demo["occurrence"], rid + 3600);
    assert_eq!(items(&conn).iter().filter(|i| i["start"] == rid).count(), 0);
}

#[test]
fn a_series_made_all_day_keeps_its_deleted_date_out() {
    let conn = conn();
    let (id, first) = daily_series(&conn);
    let before = items(&conn);
    let rid = before[2]["occurrence"].as_i64().unwrap();
    delete_occurrence(&conn, &id, rid).unwrap();
    let day = first.div_euclid(DAY) * DAY;
    update_event(
        &conn,
        &id,
        &EventInput {
            title: "Standup".into(),
            start: day,
            end: day + DAY,
            all_day: true,
            repeat: "daily".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let after = items(&conn);
    let local_day = |at: i64| {
        chrono::TimeZone::timestamp_opt(&crate::calendar::local_tz(), at, 0)
            .unwrap()
            .date_naive()
    };
    let gone = local_day(rid);
    assert!(
        !after.iter().any(|item| {
            chrono::DateTime::from_timestamp(item["start"].as_i64().unwrap(), 0)
                .unwrap()
                .date_naive()
                == gone
        }),
        "{after:?}"
    );
}

#[test]
fn changing_the_repeat_drops_dates_it_no_longer_has() {
    let conn = conn();
    let (id, first) = daily_series(&conn);
    let rid = items(&conn)[1]["occurrence"].as_i64().unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(rid),
            ..input("Demo", rid + 3600, rid + 4500)
        },
    )
    .unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            repeat: "weekly".into(),
            ..input("Standup", first, first + 900)
        },
    )
    .unwrap();
    assert!(!items(&conn).iter().any(|item| item["title"] == "Demo"));
    assert!(
        !store::event(&conn, &id)
            .unwrap()
            .unwrap()
            .ics
            .contains("RECURRENCE-ID")
    );
}

#[test]
fn dates_after_a_this_and_future_change_are_not_changed_alone() {
    let conn = conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:standup\r\nDTSTART:20261005T090000Z\r\nDTEND:20261005T091500Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:standup\r\nRECURRENCE-ID;RANGE=THISANDFUTURE:20261007T090000Z\r\nDTSTART:20261007T100000Z\r\nDTEND:20261007T101500Z\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    assert!(delete_occurrence(&conn, &id, OCT_1 + 7 * DAY + 9 * 3600).is_err());
    // Before it, still fine.
    delete_occurrence(&conn, &id, OCT_1 + 4 * DAY + 9 * 3600).unwrap();
}

#[test]
fn undoing_a_deleted_date_brings_back_its_alarm() {
    let conn = conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:standup\r\nDTSTART:20261005T090000Z\r\nDTEND:20261005T091500Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:standup\r\nRECURRENCE-ID:20261007T090000Z\r\nDTSTART:20261007T100000Z\r\nDTEND:20261007T101500Z\r\nSUMMARY:Standup\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    let rid = OCT_1 + 6 * DAY + 9 * 3600;
    let deleted = delete_occurrence(&conn, &id, rid).unwrap();
    assert!(
        !store::event(&conn, &id)
            .unwrap()
            .unwrap()
            .ics
            .contains("TRIGGER")
    );
    restore_event(&conn, &deleted["restore"]).unwrap();
    let ics = store::event(&conn, &id).unwrap().unwrap().ics;
    assert!(ics.contains("TRIGGER:-PT5M"), "{ics}");
    assert!(starts(&conn).contains(&(rid + 3600)));
}

#[test]
fn a_synced_series_read_back_with_a_changed_date_keeps_its_repeat() {
    let conn = conn();
    let id = synced_event(
        &conn,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:standup\r\nDTSTART:20261005T090000Z\r\nDTEND:20261005T091500Z\r\nRRULE:FREQ=DAILY\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    let rid = OCT_1 + 6 * DAY + 9 * 3600;
    delete_occurrence(&conn, &id, rid).unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            recurrence_id: Some(rid + DAY),
            ..input("Demo", rid + DAY + 3600, rid + DAY + 4500)
        },
    )
    .unwrap();
    // As the next sync reads it back from its server.
    let sent = store::event(&conn, &id).unwrap().unwrap().ics;
    let read_back = crate::caldav::ics::event_from_ics(&sent).unwrap();
    assert_eq!(read_back.rrule, "daily");
    store::save_event(
        &conn,
        &CalendarEvent {
            id: id.clone(),
            calendar: store::event(&conn, &id).unwrap().unwrap().calendar,
            ..read_back
        },
    )
    .unwrap();

    // Moved to this device, its skipped and changed dates with it.
    let event = store::event(&conn, &id).unwrap().unwrap();
    update_event(
        &conn,
        &id,
        &EventInput {
            repeat: event.rrule.clone(),
            calendar: Some(String::new()),
            ..input("Standup", event.start_at, event.end_at)
        },
    )
    .unwrap();
    let all = items(&conn);
    assert!(!all.iter().any(|item| item["occurrence"] == rid));
    assert!(
        all.iter()
            .any(|item| item["title"] == "Demo" && item["start"] == rid + DAY + 3600)
    );
}
