use super::*;

fn header(uid: u32, subject: &str, from: &str) -> imap::MessageHeader {
    imap::MessageHeader {
        uid,
        subject: subject.to_string(),
        from_name: from.to_string(),
        thread_key: subject.to_lowercase(),
        ..Default::default()
    }
}

/// `(uid, subject, from)` of every cached message in `folder`, by UID.
fn cached(conn: &rusqlite::Connection, folder: &str) -> Vec<(u32, String, String)> {
    let mut stmt = conn
        .prepare(
            "SELECT uid, subject, from_name FROM messages
                 WHERE account = 'acct' AND folder = ?1 ORDER BY uid",
        )
        .unwrap();
    stmt.query_map([folder], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn moved(batch: Option<Vec<imap::MessageHeader>>) -> MovedCopies {
    MovedCopies {
        batch: batch.map(|messages| imap::RecentBatch {
            without_structures: false,
            uidvalidity: 1,
            uid_next: 10,
            messages,
        }),
        uids: vec![9],
        _snapshot_guard: None,
    }
}

// UIDs are per folder: the moved message's old UID 3 names another message
// in the target. Relabeling the source row used to overwrite that one.
#[test]
fn settling_a_move_keeps_the_target_message_sharing_the_source_uid() {
    let conn = store::open_at(":memory:").unwrap();
    for folder in ["Work", "INBOX"] {
        store::ensure_folder(&conn, "acct", folder).unwrap();
    }
    store::upsert_messages(&conn, "acct", "Work", &[header(3, "Lunch", "Noah")]).unwrap();
    let q4 = header(3, "Q4 sync", "Sophia");
    store::upsert_messages(&conn, "acct", "INBOX", std::slice::from_ref(&q4)).unwrap();

    moved(Some(vec![q4, header(9, "Lunch", "Noah")]))
        .settle(&conn, "acct", "Work", "INBOX", &[3])
        .unwrap();

    assert_eq!(cached(&conn, "Work"), vec![]);
    assert_eq!(
        cached(&conn, "INBOX"),
        vec![
            (3, "Q4 sync".to_string(), "Sophia".to_string()),
            (9, "Lunch".to_string(), "Noah".to_string()),
        ]
    );
}

// Mail that arrived in the target since its last sync shows up in the
// re-read too. Stored there it would count as seen, and the target's own
// sync would never run its rules or announce it.
#[test]
fn settling_a_move_leaves_new_arrivals_to_the_targets_own_sync() {
    let conn = store::open_at(":memory:").unwrap();
    for folder in ["Work", "INBOX"] {
        store::ensure_folder(&conn, "acct", folder).unwrap();
    }
    store::upsert_messages(&conn, "acct", "Work", &[header(3, "Lunch", "Noah")]).unwrap();
    store::upsert_messages(&conn, "acct", "INBOX", &[header(2, "Q4 sync", "Sophia")]).unwrap();
    store::set_folder_state(&conn, "acct", "INBOX", 1, 5).unwrap();
    let arrival = header(7, "Automatic reply: Newsletter", "Lucas");

    let batch = vec![
        header(2, "Q4 sync", "Sophia"),
        arrival.clone(),
        header(9, "Lunch", "Noah"),
    ];
    moved(Some(batch.clone()))
        .settle(&conn, "acct", "Work", "INBOX", &[3])
        .unwrap();

    assert_eq!(
        cached(&conn, "INBOX"),
        vec![
            (2, "Q4 sync".to_string(), "Sophia".to_string()),
            (9, "Lunch".to_string(), "Noah".to_string()),
        ]
    );
    assert_eq!(
        store::get_folder_state(&conn, "acct", "INBOX").unwrap(),
        Some((1, 7))
    );
    let first_seen: Vec<u32> = store::first_seen_messages(&conn, "acct", "INBOX", 7, 10, &batch)
        .unwrap()
        .into_iter()
        .map(|message| message.uid)
        .collect();
    assert_eq!(first_seen, vec![7]);
}

// UIDNEXT comes from the SELECT: mail arriving before the FETCH after it
// is past it, and is no less new for that.
#[test]
fn a_refreshed_window_leaves_mail_past_uidnext_to_the_folders_own_sync() {
    let conn = store::open_at(":memory:").unwrap();
    store::set_folder_state(&conn, "acct", "INBOX", 1, 5).unwrap();
    let batch = imap::RecentBatch {
        without_structures: false,
        uidvalidity: 1,
        uid_next: 10,
        messages: vec![
            header(4, "Q4 sync", "Sophia"),
            header(9, "Lunch", "Noah"),
            header(12, "Automatic reply", "Lucas"),
        ],
    };
    store_refreshed_window(&conn, "acct", "INBOX", &batch, Some(&[9])).unwrap();
    assert_eq!(
        cached(&conn, "INBOX"),
        vec![
            (4, "Q4 sync".to_string(), "Sophia".to_string()),
            (9, "Lunch".to_string(), "Noah".to_string())
        ]
    );
    assert_eq!(
        store::get_folder_state(&conn, "acct", "INBOX").unwrap(),
        Some((1, 12))
    );
}

// The window of a re-read is as short as a sync's: moving on past mail it
// stopped short of would keep the rules from ever running on that.
#[test]
fn a_refreshed_window_does_not_move_past_mail_it_stopped_short_of() {
    let conn = store::open_at(":memory:").unwrap();
    store::set_folder_state(&conn, "acct", "INBOX", 1, 5).unwrap();
    let batch = imap::RecentBatch {
        without_structures: false,
        uidvalidity: 1,
        uid_next: 150,
        messages: (110..150).map(|uid| header(uid, "Lunch", "Noah")).collect(),
    };
    store_refreshed_window(&conn, "acct", "INBOX", &batch, Some(&[149])).unwrap();
    assert_eq!(
        store::get_folder_state(&conn, "acct", "INBOX").unwrap(),
        Some((1, 5))
    );
}

// Copies not told apart from other mail: one without a Message-ID may be
// a copy, which must not count as new mail, while mail with one the
// account has never seen can't be.
#[test]
fn a_refresh_with_unknown_copies_leaves_out_only_mail_new_to_the_account() {
    let conn = store::open_at(":memory:").unwrap();
    store::set_folder_state(&conn, "acct", "INBOX", 1, 5).unwrap();
    let mut arrival = header(6, "Automatic reply", "Lucas");
    arrival.message_id = "<reply@example.com>".into();
    let batch = imap::RecentBatch {
        without_structures: false,
        uidvalidity: 1,
        uid_next: 8,
        messages: vec![
            header(4, "Q4 sync", "Sophia"),
            arrival,
            header(7, "Lunch", "Noah"),
        ],
    };
    store_refreshed_window(&conn, "acct", "INBOX", &batch, None).unwrap();
    assert_eq!(
        cached(&conn, "INBOX"),
        vec![
            (4, "Q4 sync".to_string(), "Sophia".to_string()),
            (7, "Lunch".to_string(), "Noah".to_string())
        ]
    );
    assert_eq!(
        store::get_folder_state(&conn, "acct", "INBOX").unwrap(),
        Some((1, 6))
    );
}

// Two new messages with one Message-ID: storing either would have both
// taken as seen.
#[test]
fn a_refresh_leaves_out_every_new_message_sharing_an_identity() {
    let conn = store::open_at(":memory:").unwrap();
    store::set_folder_state(&conn, "acct", "INBOX", 1, 5).unwrap();
    let twin = |uid| {
        let mut message = header(uid, "Automatic reply", "Lucas");
        message.message_id = "<reply@example.com>".into();
        message
    };
    let batch = imap::RecentBatch {
        without_structures: false,
        uidvalidity: 1,
        uid_next: 9,
        messages: vec![twin(6), twin(7), header(8, "Lunch", "Noah")],
    };
    store_refreshed_window(&conn, "acct", "INBOX", &batch, Some(&[8])).unwrap();
    assert_eq!(
        cached(&conn, "INBOX"),
        vec![(8, "Lunch".to_string(), "Noah".to_string())]
    );
}

// In Sent everything past UIDNEXT counts as sent, seen or not: nothing is
// left out there, or a moved copy would be.
#[test]
fn a_refresh_of_sent_leaves_nothing_out() {
    let conn = store::open_at(":memory:").unwrap();
    store::ensure_folder(&conn, "acct", "Sent").unwrap();
    conn.execute(
        "UPDATE folders SET special_use = '\\Sent' WHERE account = 'acct' AND name = 'Sent'",
        [],
    )
    .unwrap();
    assert_eq!(store::folder_role(&conn, "acct", "Sent").unwrap(), "sent");
    store::set_folder_state(&conn, "acct", "Sent", 1, 5).unwrap();
    let mut sent = header(6, "Report", "Me");
    sent.message_id = "<report@example.com>".into();
    let batch = imap::RecentBatch {
        without_structures: false,
        uidvalidity: 1,
        uid_next: 8,
        messages: vec![sent, header(7, "Lunch", "Noah")],
    };
    store_refreshed_window(&conn, "acct", "Sent", &batch, Some(&[7])).unwrap();
    assert_eq!(cached(&conn, "Sent").len(), 2);
    assert_eq!(
        store::get_folder_state(&conn, "acct", "Sent").unwrap(),
        Some((1, 8))
    );
}

// Without a re-read the copy is left for the next sync to find, under the
// UID the server gave it; the source row must not stand in for it.
#[test]
fn settling_a_move_without_a_reread_leaves_the_target_alone() {
    let conn = store::open_at(":memory:").unwrap();
    for folder in ["Work", "INBOX"] {
        store::ensure_folder(&conn, "acct", folder).unwrap();
    }
    store::upsert_messages(&conn, "acct", "Work", &[header(3, "Lunch", "Noah")]).unwrap();
    store::upsert_messages(&conn, "acct", "INBOX", &[header(3, "Q4 sync", "Sophia")]).unwrap();

    moved(None)
        .settle(&conn, "acct", "Work", "INBOX", &[3])
        .unwrap();

    assert_eq!(cached(&conn, "Work"), vec![]);
    assert_eq!(
        cached(&conn, "INBOX"),
        vec![(3, "Q4 sync".to_string(), "Sophia".to_string())]
    );
}
