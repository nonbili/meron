use super::*;
use crate::imap::MessageHeader;

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn
}

fn header(uid: u32) -> MessageHeader {
    MessageHeader {
        uid,
        seen: true,
        subject: "quote".into(),
        message_id: format!("<{uid}@example.com>"),
        ..Default::default()
    }
}

fn sent_rule() -> Rule {
    Rule {
        id: "sent".into(),
        sent: true,
        star: true,
        tags: vec!["client".into()],
        ..Default::default()
    }
}

/// A rule moving what `accounts` send to account `b`'s Sent.
fn archive_rule(accounts: Vec<String>) -> Rule {
    Rule {
        move_to: "folder".into(),
        folder: "Sent".into(),
        folder_account: "b".into(),
        accounts,
        ..sent_rule()
    }
}

fn received_rule() -> Rule {
    Rule {
        id: "received".into(),
        mark_read: true,
        ..Default::default()
    }
}

/// One read of `folder` that finds `uids`, as a sync or the read after a
/// send does it. Answers with what it took for newly sent.
fn read(conn: &Connection, folder: &str, uids: &[u32], uid_next: u32) -> Vec<u32> {
    let batch: Vec<MessageHeader> = uids.iter().map(|uid| header(*uid)).collect();
    let sent = new_sent_uids(conn, "a", folder, 7, uid_next, &batch).unwrap();
    crate::store::upsert_messages(conn, "a", folder, &batch).unwrap();
    apply_sent_rules(conn, "a", folder, 7, &sent).unwrap();
    crate::store::set_folder_state(conn, "a", folder, 7, uid_next).unwrap();
    sent
}

#[test]
fn old_rules_are_for_received_mail_and_sent_rules_are_limited() {
    let old: Rule = serde_json::from_str(r#"{"id":"old","star":true}"#).unwrap();
    assert!(!old.sent);
    let conn = db();
    let refused = [
        Rule {
            mark_read: true,
            ..sent_rule()
        },
        Rule {
            move_to: "trash".into(),
            ..sent_rule()
        },
        Rule {
            move_to: "archive".into(),
            ..sent_rule()
        },
        // Within the account, or from every account, which takes in the one
        // it moves to.
        Rule {
            move_to: "folder".into(),
            folder: "Sent".into(),
            accounts: vec!["a".into()],
            ..sent_rule()
        },
        archive_rule(vec![]),
        archive_rule(vec!["a".into(), "b".into()]),
        Rule {
            trigger: RuleTrigger::Age,
            delay_seconds: 60,
            ..sent_rule()
        },
        Rule {
            delay_seconds: 60,
            ..sent_rule()
        },
    ];
    for rule in refused {
        assert!(set_rules(&conn, vec![rule.clone()]).is_err(), "{rule:?}");
    }
    assert!(set_rules(&conn, vec![sent_rule()]).unwrap()[0].sent);
}

#[test]
fn sent_rules_run_once_on_copies_the_sent_folder_gains() {
    let conn = db();
    set_rules(&conn, vec![sent_rule(), received_rule()]).unwrap();
    // The first read is the mailbox as it was, not mail just sent.
    assert!(read(&conn, "Sent", &[1, 2], 3).is_empty());
    assert!(pending_rule_actions(&conn, "a", "Sent").unwrap().is_empty());

    assert_eq!(read(&conn, "Sent", &[2, 3], 4), vec![3]);
    let actions = pending_rule_actions(&conn, "a", "Sent").unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].uid, 3);
    assert!(actions[0].star);
    // Only the rule for sent mail: the other would have marked it read.
    assert!(!actions[0].mark_read);
    assert_eq!(actions[0].rule_ids, vec!["sent".to_string()]);
    let tagged: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM message_tags WHERE tag = 'client' AND tag_key = '3@example.com'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tagged, 1);

    // Reading the same tail again finds nothing new.
    finish_rule_actions(&conn, "a", "Sent", &[3], 0).unwrap();
    assert!(read(&conn, "Sent", &[2, 3], 4).is_empty());
    assert!(pending_rule_actions(&conn, "a", "Sent").unwrap().is_empty());
}

#[test]
fn only_live_sent_rules_for_the_account_count() {
    let conn = db();
    set_rules(&conn, vec![received_rule()]).unwrap();
    assert!(!has_sent_rules(&conn, "a").unwrap());
    let mut rule = Rule {
        accounts: vec!["b".into()],
        ..sent_rule()
    };
    set_rules(&conn, vec![rule.clone()]).unwrap();
    assert!(!has_sent_rules(&conn, "a").unwrap());
    assert!(has_sent_rules(&conn, "b").unwrap());
    rule.disabled = true;
    set_rules(&conn, vec![rule]).unwrap();
    assert!(!has_sent_rules(&conn, "b").unwrap());
}

#[test]
fn a_copy_already_seen_elsewhere_on_the_account_is_still_sent() {
    let conn = db();
    set_rules(&conn, vec![sent_rule()]).unwrap();
    read(&conn, "Sent", &[1], 2);
    // Mail to oneself, in the Inbox before its Sent copy is read.
    crate::store::upsert_messages(&conn, "a", "INBOX", &[header(2)]).unwrap();
    assert_eq!(read(&conn, "Sent", &[2], 3), vec![2]);
    assert_eq!(pending_rule_actions(&conn, "a", "Sent").unwrap().len(), 1);
}

#[test]
fn sent_rules_leave_received_mail_alone_and_the_other_way_round() {
    let conn = db();
    set_rules(&conn, vec![sent_rule(), received_rule()]).unwrap();
    crate::store::upsert_messages(&conn, "a", "INBOX", &[header(1)]).unwrap();
    apply_rules(&conn, "a", "INBOX", 7, &[1]).unwrap();
    apply_due_rules(&conn, "a", "INBOX", 7, i64::MAX / 2).unwrap();
    let actions = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert_eq!(actions.len(), 1);
    assert!(actions[0].mark_read && !actions[0].star);
    assert_eq!(actions[0].rule_ids, vec!["received".to_string()]);
}

#[test]
fn a_sent_rule_run_by_hand_looks_in_the_sent_folder() {
    let conn = db();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, email, display_name, avatar_url, config, created_at, updated_at)
         VALUES('a', 'imap', 'imap', 'a', '', '', '{}', 0, 0)",
        [],
    )
    .unwrap();
    let folder = |name: &str, special_use: Option<&str>| crate::imap::Folder {
        name: name.into(),
        display_name: name.into(),
        special_use: special_use.map(str::to_string),
        ..Default::default()
    };
    crate::store::upsert_folders(
        &conn,
        "a",
        &[folder("INBOX", None), folder("Sent Items", Some("sent"))],
    )
    .unwrap();
    let id = set_rules(&conn, vec![sent_rule()]).unwrap()[0].id.clone();
    read(&conn, "Sent Items", &[1, 2], 3);
    crate::store::upsert_messages(&conn, "a", "INBOX", &[header(9)]).unwrap();
    crate::store::set_folder_state(&conn, "a", "INBOX", 7, 10).unwrap();
    assert_eq!(
        saved_rule_folder(&conn, &id, "a").unwrap().as_deref(),
        Some("Sent Items")
    );
    assert_eq!(count_existing_rule_matches(&conn, &id).unwrap(), 2);
    assert_eq!(
        queue_existing_rule(&conn, &id).unwrap(),
        vec![("a".to_string(), 2)]
    );
    assert_eq!(
        pending_rule_actions(&conn, "a", "Sent Items")
            .unwrap()
            .len(),
        2
    );
    assert!(
        pending_rule_actions(&conn, "a", "INBOX")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_sent_rule_moves_mail_to_another_account_by_copying_it_then_trashing_it() {
    let conn = db();
    let local = Rule {
        folder_account: crate::store::LOCAL_ACCOUNT_ID.into(),
        folder: "Archive".into(),
        accounts: vec![],
        ..archive_rule(vec![])
    };
    let rule = archive_rule(vec!["a".into()]);
    for rule in [local, rule.clone()] {
        assert!(clean_rule(rule.clone()).is_ok(), "{rule:?}");
    }
    set_rules(&conn, vec![rule]).unwrap();
    read(&conn, "Sent", &[1], 2);
    assert_eq!(read(&conn, "Sent", &[2], 3), vec![2]);
    let actions = pending_rule_actions(&conn, "a", "Sent").unwrap();
    assert_eq!(actions.len(), 1);
    assert!(actions[0].trash && actions[0].target.is_empty());
    assert_eq!(
        actions[0].copies,
        vec![RuleCopy {
            account: "b".into(),
            folder: "Sent".into(),
            verify: true,
            appended: false,
        }]
    );

    // A retry after the target took the copy doesn't save it again blind.
    let copy = actions[0].copies[0].clone();
    note_rule_copy_appended(&conn, "a", "Sent", &[2], 0, &copy).unwrap();
    let actions = pending_rule_actions(&conn, "a", "Sent").unwrap();
    assert!(actions[0].copies[0].appended);
}

#[test]
fn a_sent_rule_never_moves_mail_within_its_account() {
    let conn = db();
    // As one saved by hand might, around the checks.
    let rule = Rule {
        move_to: "folder".into(),
        folder: "Sent".into(),
        folder_account: "a".into(),
        ..sent_rule()
    };
    crate::store::setting_set(&conn, RULES_KEY, &stored_rules(&[rule])).unwrap();
    read(&conn, "Sent", &[1], 2);
    read(&conn, "Sent", &[2], 3);
    let actions = pending_rule_actions(&conn, "a", "Sent").unwrap();
    assert_eq!(actions.len(), 1);
    assert!(!actions[0].moves() && actions[0].copies.is_empty());
}

#[test]
fn sent_rules_may_not_move_mail_round_in_a_loop() {
    let conn = db();
    let to = |id: &str, from: &str, account: &str| Rule {
        id: id.into(),
        folder_account: account.into(),
        ..archive_rule(vec![from.into()])
    };
    let (a_to_b, b_to_c, c_to_a) = (to("ab", "a", "b"), to("bc", "b", "c"), to("ca", "c", "a"));
    // A chain is fine.
    set_rules(&conn, vec![a_to_b.clone(), b_to_c.clone()]).unwrap();
    let cycle = vec![a_to_b.clone(), b_to_c.clone(), c_to_a.clone()];
    assert!(set_rules(&conn, cycle.clone()).is_err());
    // Merged from another device, the last by ID gives way.
    let merged = set_merged_rules(&conn, cycle).unwrap();
    let off: Vec<_> = merged.iter().filter(|rule| rule.disabled).collect();
    assert_eq!(off.len(), 1);
    assert_eq!(off[0].id, "ca");
    // A move to Local Folders, or to a folder that isn't Sent, ends a path.
    for folder in [
        Rule {
            folder_account: crate::store::LOCAL_ACCOUNT_ID.into(),
            ..c_to_a.clone()
        },
        Rule {
            folder: "Archive".into(),
            ..c_to_a.clone()
        },
    ] {
        set_rules(&conn, vec![a_to_b.clone(), b_to_c.clone(), folder]).unwrap();
    }
    // A copy back into Sent closes a loop with a move; copies alone don't.
    let copy = |id: &str, from: &str, account: &str| Rule {
        id: id.into(),
        accounts: vec![from.into()],
        copy_account: account.into(),
        copy_folder: "Sent".into(),
        ..sent_rule()
    };
    assert!(set_rules(&conn, vec![a_to_b.clone(), copy("copy", "b", "a")]).is_err());
    set_rules(&conn, vec![copy("ab", "a", "b"), copy("ba", "b", "a")]).unwrap();
}

#[test]
fn a_sent_move_reads_as_a_copy_to_older_releases_and_back_as_a_move() {
    let rule = clean_rule(archive_rule(vec!["a".into()])).unwrap();
    let value = rule.compat_value();
    // What a release from before such moves reads: the rule off, with a copy
    // to the same folder as the action a rule needs.
    assert_eq!(value["disabled"], true);
    assert_eq!(value["move_to"], "");
    assert_eq!(value["copy_account"], "b");
    assert_eq!(value["copy_folder"], "Sent");
    let read: Rule = serde_json::from_value(value).unwrap();
    assert_eq!(clean_rule(read).unwrap(), rule);

    // A rule that copies elsewhere keeps its copy, and older releases that.
    let copying = clean_rule(Rule {
        copy_account: "c".into(),
        copy_folder: "Projects".into(),
        ..rule.clone()
    })
    .unwrap();
    let value = copying.compat_value();
    assert_eq!(value["copy_account"], "c");
    let read: Rule = serde_json::from_value(value).unwrap();
    assert_eq!(clean_rule(read).unwrap(), copying);

    // One that is off stays off.
    let off = Rule {
        disabled: true,
        ..rule.clone()
    };
    let read: Rule = serde_json::from_value(off.compat_value()).unwrap();
    assert_eq!(clean_rule(read).unwrap(), off);

    // And so does the store.
    let conn = db();
    set_rules(&conn, vec![rule.clone(), copying.clone()]).unwrap();
    assert_eq!(rules(&conn).unwrap(), vec![rule, copying]);
}

#[test]
fn a_copy_and_a_move_to_one_folder_make_one_copy_that_is_read_back() {
    let conn = db();
    let copy = Rule {
        id: "copy".into(),
        accounts: vec!["a".into()],
        copy_account: "b".into(),
        copy_folder: "Sent".into(),
        ..sent_rule()
    };
    set_rules(&conn, vec![copy, archive_rule(vec!["a".into()])]).unwrap();
    read(&conn, "Sent", &[1], 2);
    read(&conn, "Sent", &[2], 3);
    let actions = pending_rule_actions(&conn, "a", "Sent").unwrap();
    assert_eq!(actions[0].copies.len(), 1);
    assert!(actions[0].copies[0].verify);
}
