use super::*;
use crate::imap::{MessageHeader, Recipient};

const ME: &str = "me@example.com";
const ALICE: &str = "alice@example.net";

fn people_conn() -> Connection {
    let conn = test_conn();
    for (id, email) in [("acct", ME), ("other", "me@example.org")] {
        conn.execute(
            "INSERT INTO accounts(id, engine, provider, email, display_name, config)
             VALUES(?1, 'mail', 'custom', ?2, '', '{}')",
            params![id, email],
        )
        .unwrap();
    }
    conn
}

/// Mail from `from` to `to`, `to` separated by spaces; a subject per uid.
fn mail(uid: u32, from: &str, to: &str, date: i64) -> MessageHeader {
    MessageHeader {
        uid,
        subject: format!("Subject {uid}"),
        from_addr: from.into(),
        to: to
            .split_whitespace()
            .map(|addr| Recipient {
                name: String::new(),
                addr: addr.into(),
            })
            .collect(),
        date,
        thread_key: format!("t{uid}@example.com"),
        ..Default::default()
    }
}

fn put(conn: &Connection, account: &str, folder: &str, messages: &[MessageHeader]) {
    upsert_messages(conn, account, folder, messages).unwrap();
}

fn picked(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(account, folder)| (account.to_string(), folder.to_string()))
        .collect()
}

fn listing(
    conn: &Connection,
    folders: &[(String, String)],
    query: &str,
    limit: usize,
    apart: bool,
) -> Result<PeopleList> {
    let filter = PeopleFilter {
        query: query.into(),
        listing: split(apart),
        ..Default::default()
    };
    people(conn, folders, &filter, limit)
}

/// Accounts kept `apart` or not, and no automated mail taken in.
fn split(apart: bool) -> Listing {
    Listing {
        apart,
        ..Default::default()
    }
}

fn addrs(list: &PeopleList) -> Vec<&str> {
    list.people.iter().map(|p| p.addr.as_str()).collect()
}

fn uids(page: &[PersonMail]) -> Vec<u32> {
    page.iter().map(|mail| mail.header.uid).collect()
}

#[test]
fn people_are_those_of_one_to_one_mail() {
    let conn = people_conn();
    put(
        &conn,
        "acct",
        "INBOX",
        &[
            mail(1, ALICE, ME, 10),
            // Never written to, and synced before mailing lists were told.
            mail(2, "news@example.net", ME, 20),
            // Group mail is not Bob's, though he was written to in it.
            mail(3, "bob@example.net", &format!("{ME} {ALICE}"), 30),
        ],
    );
    put(
        &conn,
        "acct",
        "Sent",
        &[
            mail(4, ME, ALICE, 40),
            mail(5, ME, &format!("bob@example.net {ALICE}"), 50),
            // Only in Sent, so not in a list of the inbox.
            mail(6, ME, "carol@example.net", 60),
        ],
    );
    let inbox = picked(&[("acct", "inbox")]);
    let list = listing(&conn, &inbox, "", 10, false).unwrap();
    assert_eq!(addrs(&list), [ALICE]);
    let alice = &list.people[0];
    assert_eq!(
        (
            alice.date,
            alice.subject.as_str(),
            alice.outgoing,
            alice.unread
        ),
        (40, "Subject 4", true, 1)
    );
    // The conversation has the reply in Sent, and no group mail.
    let (page, next, _) = person_mail_page(
        &conn,
        &inbox,
        Listing::default(),
        "ALICE@example.net",
        None,
        10,
    )
    .unwrap();
    assert_eq!((uids(&page), next), (vec![1, 4], None));

    let both = picked(&[("acct", "INBOX"), ("acct", "Sent")]);
    let list = listing(&conn, &both, "", 1, false).unwrap();
    assert_eq!((addrs(&list), list.more), (vec!["carol@example.net"], true));
    // Alice's, though she isn't on this page.
    assert_eq!(list.unread, 1);
    assert_eq!(
        addrs(&listing(&conn, &both, "Alic", 10, false).unwrap()),
        [ALICE]
    );
}

#[test]
fn a_conversation_spans_accounts_without_copies_junk_trash_or_drafts() {
    let conn = people_conn();
    let copy = |uid, seen| MessageHeader {
        uid,
        seen,
        ..mail(1, ALICE, ME, 10)
    };
    put(&conn, "acct", "INBOX", &[copy(1, true)]);
    put(&conn, "acct", "[Gmail]/All Mail", &[copy(71, false)]);
    // Two alike in one folder are two messages.
    put(&conn, "acct", "Archive", &[copy(8, true), copy(9, true)]);
    put(&conn, "acct", "Trash", &[mail(2, ALICE, ME, 20)]);
    put(&conn, "acct", "Junk", &[mail(3, ALICE, ME, 30)]);
    put(&conn, "acct", "Drafts", &[mail(4, ME, ALICE, 40)]);
    put(
        &conn,
        "other",
        "Sent",
        &[mail(5, "me@example.org", ALICE, 50)],
    );

    let folders = picked(&[("acct", "INBOX"), ("other", "INBOX")]);
    let (page, _, _) =
        person_mail_page(&conn, &folders, Listing::default(), ALICE, None, 10).unwrap();
    assert_eq!(page.len(), 3);
    // The unread copy stands for the read one.
    assert!(uids(&page).contains(&71) && uids(&page).contains(&5));
    assert_eq!(
        listing(&conn, &folders, "", 10, false).unwrap().people[0].unread,
        1
    );
    // Written to from where the newest message is, not the first account.
    let last = |folders: &[(String, String)]| {
        let list = listing(&conn, folders, "", 10, false).unwrap();
        list.people[0].last_account_id.clone()
    };
    assert_eq!(last(&folders), "other");
    assert_eq!(last(&picked(&[("acct", "INBOX")])), "acct");
    // Both accounts are told of, whichever a page has mail of.
    let (page, _, accounts) =
        person_mail_page(&conn, &folders, Listing::default(), ALICE, None, 1).unwrap();
    assert_eq!(
        (uids(&page), accounts),
        (vec![5], vec!["acct".into(), "other".into()])
    );
    // An account the smart folder has no folder of stays out.
    let one = picked(&[("acct", "INBOX")]);
    let (page, _, accounts) =
        person_mail_page(&conn, &one, Listing::default(), ALICE, None, 10).unwrap();
    assert_eq!((page.len(), accounts), (2, vec!["acct".to_string()]));
}

#[test]
fn accounts_kept_apart_list_someone_once_for_each() {
    let conn = people_conn();
    put(&conn, "acct", "INBOX", &[mail(1, ALICE, ME, 10)]);
    put(&conn, "acct", "Sent", &[mail(2, ME, ALICE, 20)]);
    put(
        &conn,
        "other",
        "INBOX",
        &[
            mail(3, ALICE, "me@example.org", 30),
            // The same message came to both accounts.
            mail(1, ALICE, ME, 10),
        ],
    );
    put(
        &conn,
        "other",
        "Sent",
        &[mail(5, "me@example.org", "bob@example.net", 5)],
    );
    let folders = picked(&[("acct", "INBOX"), ("other", "INBOX")]);
    let list = listing(&conn, &folders, "", 10, true).unwrap();
    let rows: Vec<_> = list
        .people
        .iter()
        .map(|p| (p.addr.as_str(), p.account_id.as_deref(), p.date, p.unread))
        .collect();
    assert_eq!(
        rows,
        [(ALICE, Some("other"), 30, 2), (ALICE, Some("acct"), 20, 1)]
    );
    let together = listing(&conn, &folders, "", 10, false).unwrap();
    assert_eq!(together.people.len(), 1);
    assert_eq!(
        (together.people[0].account_id.as_deref(), together.unread),
        (None, 2)
    );
}

#[test]
fn alike_messages_to_two_people_are_no_copies() {
    let conn = people_conn();
    let to = |uid, addr| MessageHeader {
        subject: "Invitation".into(),
        seen: true,
        ..mail(uid, ME, addr, 10)
    };
    let bob = "bob@example.net";
    put(&conn, "acct", "Sent", &[to(1, ALICE), to(2, bob)]);
    put(
        &conn,
        "acct",
        "[Gmail]/All Mail",
        &[to(71, bob), to(72, ALICE)],
    );
    put(&conn, "other", "Sent", &[to(5, "carol@example.net")]);
    let folders = picked(&[("acct", "Sent"), ("other", "Sent")]);
    let list = listing(&conn, &folders, "", 10, false).unwrap();
    let mut found = addrs(&list);
    found.sort();
    assert_eq!(found, [ALICE, bob, "carol@example.net"]);
    let (page, _, _) =
        person_mail_page(&conn, &folders, Listing::default(), bob, None, 10).unwrap();
    assert_eq!(page.len(), 1);
}

#[test]
fn a_conversation_pages_back_past_mail_of_one_moment() {
    let conn = people_conn();
    let inbox = picked(&[("acct", "INBOX")]);
    let rows: Vec<_> = (1..=5).map(|uid| mail(uid, ALICE, ME, 10)).collect();
    put(&conn, "acct", "INBOX", &rows);
    let mut pages = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let (page, next, _) = person_mail_page(
            &conn,
            &inbox,
            Listing::default(),
            ALICE,
            cursor.as_deref(),
            2,
        )
        .unwrap();
        pages.push(uids(&page));
        // One that arrives meanwhile is on no older page.
        put(&conn, "acct", "INBOX", &[mail(9, ALICE, ME, 90)]);
        match next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(pages, [vec![4, 5], vec![2, 3], vec![1]]);
}

#[test]
fn people_match_capitals_sqlite_does_not_fold() {
    let conn = people_conn();
    put(
        &conn,
        "acct",
        "INBOX",
        &[mail(1, "Élodie@example.net", ME, 10)],
    );
    put(
        &conn,
        "acct",
        "Sent",
        &[mail(2, ME, "élodie@example.net", 20)],
    );
    let inbox = picked(&[("acct", "INBOX")]);
    let list = listing(&conn, &inbox, "", 10, false).unwrap();
    assert_eq!(list.people.len(), 1);
    let (page, _, _) = person_mail_page(
        &conn,
        &inbox,
        Listing::default(),
        &list.people[0].addr,
        None,
        10,
    )
    .unwrap();
    assert_eq!(uids(&page), [1, 2]);
}

/// An edit by the core, such as a renamed folder, keeps how a view is grouped.
#[test]
fn a_view_keeps_its_grouping_when_its_folder_is_renamed() {
    let conn = people_conn();
    let views = json!([{ "id": "v", "name": "People", "groupBy": "person",
        "include": ["automated", "newer"],
        "folders": [{ "accountId": "acct", "folderId": "Old" }] }]);
    setting_set(&conn, CUSTOM_VIEWS_KEY, &views).unwrap();
    rename_view_folders(&conn, "acct", &[("Old".into(), "New".into())]).unwrap();
    let view = &custom_views(&conn).unwrap()[0];
    assert_eq!(view.group_by, "person");
    assert_eq!(view.include, ["automated", "newer"]);
    let listing = Listing {
        automated: true,
        ..Default::default()
    };
    assert_eq!(view.listing(), listing);
    assert_eq!(view.folders[0].folder_id, "New");
}

#[test]
fn unread_people_are_listed_and_marked_with_every_copy() {
    let conn = people_conn();
    let bob = "bob@example.net";
    put(
        &conn,
        "acct",
        "INBOX",
        &[
            mail(1, ALICE, ME, 10),
            MessageHeader {
                seen: true,
                ..mail(2, bob, ME, 20)
            },
            // Counted nowhere: never written to, and several recipients.
            mail(3, "news@example.net", ME, 30),
            mail(4, ALICE, &format!("{ME} {bob}"), 40),
        ],
    );
    let copy = MessageHeader {
        uid: 71,
        ..mail(1, ALICE, ME, 10)
    };
    put(&conn, "acct", "[Gmail]/All Mail", &[copy]);
    // What the user wrote is not unread, whatever the server says.
    put(
        &conn,
        "acct",
        "Sent",
        &[mail(5, ME, ALICE, 50), mail(6, ME, bob, 5)],
    );
    put(
        &conn,
        "other",
        "INBOX",
        &[mail(7, ALICE, "me@example.org", 5)],
    );
    let inbox = picked(&[("acct", "INBOX")]);

    let mut filter = PeopleFilter {
        unread: true,
        ..Default::default()
    };
    assert_eq!(addrs(&people(&conn, &inbox, &filter, 10).unwrap()), [ALICE]);
    // Whose conversation is open stays.
    filter.keep = Some(("Bob@example.net".into(), None));
    let list = people(&conn, &inbox, &filter, 10).unwrap();
    assert_eq!((addrs(&list), list.unread), (vec![ALICE, bob], 1));
    // Older than the page reaches, too.
    put(&conn, "acct", "INBOX", &[mail(8, ALICE, ME, 60)]);
    let list = people(&conn, &inbox, &filter, 1).unwrap();
    assert_eq!((addrs(&list), list.more), (vec![ALICE, bob], false));
    update_message_seen(&conn, "acct", "INBOX", 8, true).unwrap();

    let place = |folder: &str| ("acct".to_string(), folder.to_string());
    let unread = people_unread(&conn, &inbox, Listing::default(), &UnreadOnly::default()).unwrap();
    let expected = [
        (place("INBOX"), vec![1]),
        (place("[Gmail]/All Mail"), vec![71]),
    ];
    assert_eq!(unread, expected.into());
    for ((account, folder), uids) in unread {
        for uid in uids {
            update_message_seen(&conn, &account, &folder, uid, true).unwrap();
        }
    }
    assert_eq!(listing(&conn, &inbox, "", 10, false).unwrap().unread, 0);
}

#[test]
fn one_persons_or_one_messages_unread_mail_is_told_apart() {
    let conn = people_conn();
    let bob = "bob@example.net";
    let inbox = [
        mail(1, ALICE, ME, 10),
        mail(2, ALICE, ME, 20),
        mail(3, bob, ME, 30),
    ];
    put(&conn, "acct", "INBOX", &inbox);
    let copy = MessageHeader {
        uid: 71,
        ..mail(1, ALICE, ME, 10)
    };
    put(&conn, "acct", "[Gmail]/All Mail", &[copy]);
    put(
        &conn,
        "acct",
        "Sent",
        &[mail(5, ME, ALICE, 5), mail(6, ME, bob, 5)],
    );
    put(
        &conn,
        "other",
        "INBOX",
        &[mail(8, ALICE, "me@example.org", 40)],
    );
    let folders = picked(&[("acct", "INBOX"), ("other", "INBOX")]);

    let unread = |apart, person: Option<(&str, Option<&str>)>, message: Option<(&str, u32)>| {
        let only = UnreadOnly {
            person: person.map(|(addr, account)| (addr.into(), account.map(str::to_string))),
            messages: message.map(|(folder, uid)| vec![("acct".into(), folder.into(), uid)]),
        };
        let found = people_unread(&conn, &folders, split(apart), &only).unwrap();
        let mut uids: Vec<u32> = found.into_values().flatten().collect();
        uids.sort();
        uids
    };
    assert_eq!(unread(false, Some((ALICE, None)), None), [1, 2, 8, 71]);
    assert_eq!(unread(true, Some((ALICE, Some("other"))), None), [8]);
    // Not of the grouping any more: nothing, rather than more than was asked.
    assert_eq!(unread(true, Some((ALICE, None)), None), [0; 0]);
    // With its copy, whichever of them is named.
    assert_eq!(unread(false, None, Some(("INBOX", 1))), [1, 71]);
    assert_eq!(unread(false, None, Some(("[Gmail]/All Mail", 71))), [1, 71]);
    assert_eq!(unread(false, None, Some(("INBOX", 99))), [0; 0]);
    // The user's own, marked unread by hand.
    assert_eq!(unread(false, None, Some(("Sent", 5))), [5]);
    // Whoever it is with, listed by then or not.
    put(
        &conn,
        "acct",
        "Archive",
        &[mail(9, "carol@example.net", ME, 60)],
    );
    put(
        &conn,
        "acct",
        "Sent",
        &[mail(7, ME, "carol@example.net", 5)],
    );
    assert_eq!(unread(false, None, Some(("Archive", 9))), [9]);
    assert_eq!(
        unread(false, Some(("carol@example.net", None)), None),
        [0; 0]
    );
    // Two alike in one folder are two messages, each with a copy of its own.
    let alike = |uid| MessageHeader {
        subject: "Away".into(),
        ..mail(uid, ALICE, ME, 50)
    };
    put(&conn, "acct", "INBOX", &[alike(11), alike(12)]);
    put(&conn, "acct", "[Gmail]/All Mail", &[alike(81), alike(82)]);
    assert_eq!(unread(false, None, Some(("INBOX", 12))), [12, 82]);
}

#[test]
fn moving_a_person_takes_their_mail_in_the_picked_folders() {
    let conn = people_conn();
    put(
        &conn,
        "acct",
        "INBOX",
        &[
            mail(1, ALICE, ME, 10),
            mail(2, ALICE, ME, 20),
            // Group mail is no part of it.
            mail(3, ALICE, &format!("{ME} bob@example.net"), 30),
        ],
    );
    put(&conn, "acct", "Archive", &[mail(4, ALICE, ME, 5)]);
    put(&conn, "acct", "Sent", &[mail(5, ME, ALICE, 40)]);
    put(
        &conn,
        "other",
        "INBOX",
        &[mail(6, ALICE, "me@example.org", 50)],
    );
    let place = |account: &str, folder: &str| (account.to_string(), folder.to_string());
    // Sent is picked too, and stays all the same.
    let folders = picked(&[("acct", "inbox"), ("acct", "Sent"), ("other", "INBOX")]);
    let all = person_placed(&conn, &folders, split(false), "Alice@example.net", None).unwrap();
    assert_eq!(
        all.into_iter().collect::<Vec<_>>(),
        [
            (place("acct", "INBOX"), vec![1, 2]),
            (place("other", "INBOX"), vec![6])
        ]
    );
    let one = person_placed(&conn, &folders, split(true), ALICE, Some("other")).unwrap();
    assert_eq!(
        one.into_iter().collect::<Vec<_>>(),
        [(place("other", "INBOX"), vec![6])]
    );
    let placed = |apart| -> Vec<u32> {
        let list = listing(&conn, &folders, "", 10, apart).unwrap();
        list.people.iter().map(|p| p.placed).collect()
    };
    assert_eq!((placed(false), placed(true)), (vec![3], vec![1, 2]));
    // As many as before, but not the same: the user hasn't seen it.
    let key = || {
        let list = listing(&conn, &folders, "", 10, false).unwrap();
        list.people[0].placed_key.clone()
    };
    let seen = key();
    assert_eq!(
        placed_key(&person_placed(&conn, &folders, split(false), ALICE, None).unwrap()),
        seen
    );
    delete_messages_by_uid(&conn, "acct", "INBOX", &[2]).unwrap();
    put(&conn, "acct", "INBOX", &[mail(7, ALICE, ME, 60)]);
    assert_eq!((placed(false), key() == seen), (vec![3], false));
}

#[test]
fn someone_who_writes_first_is_listed_but_no_newsletter_is() {
    let conn = people_conn();
    let sent = |uid, from: &str, list| MessageHeader {
        mailing_list: Some(list),
        ..mail(uid, from, ME, i64::from(uid))
    };
    let dana = "dana@example.net";
    put(
        &conn,
        "acct",
        "INBOX",
        &[
            sent(1, dana, false),
            // Bulk mail of hers is no part of the conversation.
            sent(2, dana, true),
            sent(3, "news@example.net", true),
            sent(4, "no-reply@example.net", false),
            sent(5, ALICE, true),
        ],
    );
    let inbox = picked(&[("acct", "INBOX")]);
    let list = || listing(&conn, &inbox, "", 10, false).unwrap();
    let conversation = |addr| {
        uids(
            &person_mail_page(&conn, &inbox, Listing::default(), addr, None, 10)
                .unwrap()
                .0,
        )
    };
    let found = list();
    assert_eq!(addrs(&found), [dana]);
    assert_eq!(
        (found.people[0].unread, found.people[0].placed, found.unread),
        (1, 1, 1)
    );
    assert_eq!(conversation(dana), [1]);
    let unread = people_unread(&conn, &inbox, Listing::default(), &UnreadOnly::default()).unwrap();
    assert_eq!(unread.into_values().collect::<Vec<_>>(), [[1]]);

    // Once written to, someone's mail all counts, list or not.
    put(
        &conn,
        "acct",
        "Sent",
        &[mail(20, ME, ALICE, 20), mail(21, ME, dana, 21)],
    );
    assert_eq!(addrs(&list()), [dana, ALICE]);
    assert_eq!(conversation(dana), [1, 2, 21]);
}

#[test]
fn automated_mail_and_newsletters_are_listed_where_taken_in() {
    let conn = people_conn();
    let sent = |uid, from: &str, list| MessageHeader {
        mailing_list: list,
        ..mail(uid, from, ME, i64::from(uid))
    };
    let (dana, news, codes) = (
        "dana@example.net",
        "news@example.net",
        "no-reply@example.net",
    );
    put(
        &conn,
        "acct",
        "INBOX",
        &[
            sent(1, dana, Some(false)),
            sent(2, news, Some(true)),
            // Codes, and a newsletter from the same address.
            sent(3, codes, Some(false)),
            sent(4, codes, Some(true)),
            // Synced before the headers that tell were read.
            sent(5, "old@example.net", None),
        ],
    );
    let inbox = picked(&[("acct", "INBOX")]);
    let check = |automated, newsletters, expected: &[(&str, &[u32])]| {
        let listing = Listing {
            automated,
            newsletters,
            ..Default::default()
        };
        let filter = PeopleFilter {
            listing,
            ..Default::default()
        };
        let list = people(&conn, &inbox, &filter, 10).unwrap();
        let found: Vec<_> = list
            .people
            .iter()
            .map(|person| {
                let page = person_mail_page(&conn, &inbox, listing, &person.addr, None, 10);
                let shown = uids(&page.unwrap().0);
                // What is counted and what would be moved is what is shown.
                assert_eq!(person.unread as usize, shown.len());
                let placed = person_placed(&conn, &inbox, listing, &person.addr, None).unwrap();
                assert_eq!(placed.into_values().collect::<Vec<_>>(), [shown.clone()]);
                (person.addr.as_str(), shown)
            })
            .collect();
        let expected: Vec<_> = expected
            .iter()
            .map(|(addr, uids)| (*addr, uids.to_vec()))
            .collect();
        assert_eq!(found, expected);
        let unread = people_unread(&conn, &inbox, listing, &UnreadOnly::default()).unwrap();
        let marked: usize = unread.values().map(Vec::len).sum();
        assert_eq!(marked, list.unread as usize);
    };
    let old = ("old@example.net", &[5][..]);
    check(false, false, &[(dana, &[1])]);
    check(true, false, &[(codes, &[3]), (dana, &[1])]);
    check(
        false,
        true,
        &[old, (codes, &[4]), (news, &[2]), (dana, &[1])],
    );
    check(
        true,
        true,
        &[old, (codes, &[3, 4]), (news, &[2]), (dana, &[1])],
    );
}
