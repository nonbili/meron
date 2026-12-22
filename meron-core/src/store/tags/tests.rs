use super::*;
use crate::imap::MessageHeader;
use crate::store::{
    Rule, RuleCopy, apply_rules, count_existing_rule_matches, finish_rule_actions,
    pending_rule_actions, queue_existing_rule, replace_rule_tag, retry_rule_actions, rules,
    set_rules,
};
use crate::test_support::TempDir;

/// Fields drop in order, so the connection closes before its directory goes.
struct TestDb {
    conn: Connection,
    _dir: TempDir,
}

impl std::ops::Deref for TestDb {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.conn
    }
}

fn db() -> TestDb {
    let dir = TempDir::new("tags");
    let conn = crate::store::open_at(dir.join("meron.db")).unwrap();
    TestDb { conn, _dir: dir }
}

fn message(uid: u32, id: &str, server_tags: Option<&[&str]>) -> MessageHeader {
    MessageHeader {
        uid,
        subject: "s".into(),
        thread_key: "t".into(),
        message_id: id.into(),
        server_tags: server_tags.map(|tags| tags.iter().map(|tag| tag.to_string()).collect()),
        ..Default::default()
    }
}

fn tags(conn: &Connection, id: &str) -> Vec<String> {
    tags_by_key(conn, "a", &[id.to_string()])
        .unwrap()
        .remove(id)
        .unwrap_or_default()
}

fn state(conn: &Connection, tag: &str) -> i64 {
    conn.query_row(
        "SELECT state FROM message_tags WHERE tag = ?1",
        [tag],
        |row| row.get(0),
    )
    .unwrap()
}

fn age_tags(conn: &Connection) {
    conn.execute("UPDATE message_tags SET updated_at = 0", [])
        .unwrap();
}

fn upsert(conn: &Connection, folder: &str, messages: &[MessageHeader]) {
    crate::store::upsert_messages(conn, "a", folder, messages).unwrap();
}

#[test]
fn the_key_index_matches_every_query_form() {
    let conn = db();
    for query in [
        format!("SELECT 1 FROM messages WHERE account = 'a' AND uid <> 0 AND {TAG_KEY_SQL} = 'x'"),
        format!(
            "SELECT 1 FROM messages m WHERE m.account = 'a' AND m.uid <> 0 AND {} = 'x'",
            qualified_tag_key("m")
        ),
    ] {
        let plan: String = conn
            .query_row(&format!("EXPLAIN QUERY PLAN {query}"), [], |row| row.get(3))
            .unwrap();
        assert!(plan.contains("messages_tag_key_idx"), "{plan}");
    }
}

#[test]
fn a_keyword_from_another_client_becomes_a_tag_and_leaves_with_it() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "<M@x>", Some(&["todo"]))]);
    assert_eq!(tags(&conn, "m@x"), ["todo"]);
    age_tags(&conn);
    upsert(&conn, "INBOX", &[message(1, "<M@x>", Some(&[]))]);
    assert!(tags(&conn, "m@x").is_empty());
}

#[test]
fn a_copy_that_never_had_the_keyword_keeps_the_tag_and_gets_it_written() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["todo"]))]);
    age_tags(&conn);
    upsert(&conn, "Archive", &[message(9, "m@x", Some(&[]))]);
    upsert(&conn, "Archive", &[message(9, "m@x", Some(&[]))]);
    assert_eq!(tags(&conn, "m@x"), ["todo"]);
    assert_eq!(
        pending_tag_pushes(&conn, "a").unwrap(),
        [TagPush {
            folder: "Archive".into(),
            tag: "todo".into(),
            add: true,
            uids: vec![9],
        }]
    );
}

#[test]
fn a_stale_sync_right_after_a_push_cannot_remove_the_tag() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    change_tags(&conn, "a", &["m@x".into()], &["todo".into()], &[], true).unwrap();
    for push in pending_tag_pushes(&conn, "a").unwrap() {
        record_tag_push(&conn, "a", &push).unwrap();
    }
    settle_pending_tags(&conn, "a", &HashSet::new()).unwrap();
    assert_eq!(state(&conn, "todo"), SYNCED);

    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    assert_eq!(tags(&conn, "m@x"), ["todo"], "echo from before the push");
    assert_eq!(
        pending_tag_pushes(&conn, "a").unwrap().len(),
        1,
        "written again, so server and store converge without another look"
    );
}

#[test]
fn a_stale_sync_right_after_a_removal_cannot_revive_the_tag() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["todo"]))]);
    change_tags(&conn, "a", &["m@x".into()], &[], &["todo".into()], true).unwrap();
    for push in pending_tag_pushes(&conn, "a").unwrap() {
        record_tag_push(&conn, "a", &push).unwrap();
    }
    settle_pending_tags(&conn, "a", &HashSet::new()).unwrap();
    assert_eq!(state(&conn, "todo"), REMOVED);

    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["todo"]))]);
    assert!(tags(&conn, "m@x").is_empty(), "echo from before the push");
    assert_eq!(state(&conn, "todo"), PENDING_REMOVE);
}

#[test]
fn a_tombstone_gives_way_to_a_later_add_and_expires() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["todo"]))]);
    change_tags(&conn, "a", &["m@x".into()], &[], &["todo".into()], true).unwrap();
    for push in pending_tag_pushes(&conn, "a").unwrap() {
        record_tag_push(&conn, "a", &push).unwrap();
    }
    settle_pending_tags(&conn, "a", &HashSet::new()).unwrap();
    change_tags(&conn, "a", &["m@x".into()], &["todo".into()], &[], true).unwrap();
    assert_eq!(tags(&conn, "m@x"), ["todo"], "added back by hand");

    change_tags(&conn, "a", &["m@x".into()], &[], &["todo".into()], true).unwrap();
    settle_pending_tags(&conn, "a", &HashSet::new()).unwrap();
    age_tags(&conn);
    settle_pending_tags(&conn, "a", &HashSet::new()).unwrap();
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM message_tags", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn tag_search_finds_any_copy_and_skips_removed_tags() {
    let conn = db();
    let mut archived = message(9, "m@x", Some(&["todo"]));
    archived.date = 5;
    upsert(&conn, "Archive", &[archived]);
    upsert(&conn, "INBOX", &[message(1, "other@x", Some(&[]))]);
    let folders = ["INBOX".to_string(), "Archive".to_string()];
    let found = |query: &str| {
        crate::store::search_messages_in_folders(&conn, "a", &folders, query, 10, None)
            .unwrap()
            .len()
    };
    assert_eq!(found("tag:todo"), 1);
    assert_eq!(found("tag:other"), 0);
    change_tags(&conn, "a", &["m@x".into()], &[], &["todo".into()], true).unwrap();
    assert_eq!(found("tag:todo"), 0);
}

#[test]
fn a_search_for_several_tags_wants_them_all() {
    let conn = db();
    upsert(
        &conn,
        "INBOX",
        &[
            message(1, "both@x", Some(&["todo", "work"])),
            message(2, "one@x", Some(&["todo"])),
        ],
    );
    let folders = ["INBOX".to_string()];
    let found = |query: &str| {
        crate::store::search_messages_in_folders(&conn, "a", &folders, query, 10, None)
            .unwrap()
            .len()
    };
    assert_eq!(found("tag:todo"), 2);
    assert_eq!(found("tag:todo tag:work"), 1);
    assert_eq!(found("tag:todo tag:absent"), 0);
}

#[test]
fn rules_tag_only_the_new_mail_that_matches() {
    let conn = db();
    let rule = Rule {
        query: "from:billing".into(),
        tags: vec!["Finance".into()],
        ..Default::default()
    };
    assert_eq!(set_rules(&conn, vec![rule]).unwrap()[0].tags, ["finance"]);

    let mut new_bill = message(2, "new@x", Some(&[]));
    new_bill.from_addr = "billing@shop.test".into();
    let mut old_bill = message(1, "old@x", Some(&[]));
    old_bill.from_addr = "billing@shop.test".into();
    let other = message(3, "other@x", Some(&[]));
    upsert(&conn, "INBOX", &[old_bill, new_bill, other]);

    apply_rules(&conn, "a", "INBOX", 1, &[2, 3]).unwrap();
    assert_eq!(tags(&conn, "new@x"), ["finance"]);
    assert!(tags(&conn, "old@x").is_empty(), "already here before");
    assert!(tags(&conn, "other@x").is_empty());
}

#[test]
fn rule_conditions_can_be_negated_and_any_one_enough() {
    use crate::store::RuleCondition;
    let conn = db();
    let condition = |field: &str, value: &str, negate| RuleCondition {
        field: field.into(),
        value: value.into(),
        negate,
        ..Default::default()
    };
    let rule = |id: &str, tag: &str, match_any, conditions| Rule {
        id: id.into(),
        conditions,
        match_any,
        tags: vec![tag.into()],
        ..Default::default()
    };
    set_rules(
        &conn,
        vec![
            rule(
                "all",
                "billing",
                false,
                vec![
                    condition("from", "shop.test", false),
                    condition("subject", "receipt", true),
                ],
            ),
            Rule {
                star: true,
                tags: vec![],
                ..rule(
                    "not",
                    "",
                    false,
                    vec![condition("subject", "nothing like it", true)],
                )
            },
            rule(
                "any",
                "either",
                true,
                vec![
                    condition("from", "boss@work.test", false),
                    condition("subject", "receipt", false),
                ],
            ),
        ],
    )
    .unwrap();
    let mail = |uid, id: &str, from: &str, subject: &str| MessageHeader {
        from_addr: from.into(),
        subject: subject.into(),
        ..message(uid, id, Some(&[]))
    };
    upsert(
        &conn,
        "INBOX",
        &[
            mail(1, "bill@x", "billing@shop.test", "Your bill"),
            mail(2, "receipt@x", "billing@shop.test", "Your receipt"),
            mail(3, "boss@x", "boss@work.test", "Hello"),
            mail(4, "other@x", "ann@example.org", "Hello"),
        ],
    );
    // 5 is already gone again: not having a subject doesn't make it match.
    apply_rules(&conn, "a", "INBOX", 1, &[1, 2, 3, 4, 5]).unwrap();
    assert!(
        pending_rule_actions(&conn, "a", "INBOX")
            .unwrap()
            .iter()
            .all(|action| action.uid != 5)
    );
    assert_eq!(tags(&conn, "bill@x"), ["billing"]);
    assert_eq!(tags(&conn, "receipt@x"), ["either"]);
    assert_eq!(tags(&conn, "boss@x"), ["either"]);
    assert!(tags(&conn, "other@x").is_empty());
}

#[test]
fn a_rule_search_becomes_conditions_and_empty_ones_are_refused() {
    use crate::store::RuleCondition;
    let conn = db();
    let saved = set_rules(
        &conn,
        vec![Rule {
            query: "from:{a b} has:attachment tag:Todo budget".into(),
            star: true,
            ..Default::default()
        }],
    )
    .unwrap();
    let fields: Vec<(&str, &str)> = saved[0]
        .conditions
        .iter()
        .map(|condition| (condition.field.as_str(), condition.value.as_str()))
        .collect();
    assert_eq!(
        fields,
        [
            ("from", "a, b"),
            ("tag", "todo"),
            ("attachment", ""),
            ("words", "budget")
        ]
    );
    assert!(saved[0].query.is_empty());
    let stored = serde_json::to_value(&saved[0]).unwrap();
    assert!(stored.get("query").is_none());

    let with = |field: &str, value: &str| Rule {
        conditions: vec![RuleCondition {
            field: field.into(),
            value: value.into(),
            negate: false,
            ..Default::default()
        }],
        star: true,
        ..Default::default()
    };
    assert!(set_rules(&conn, vec![with("from", " ")]).is_err());
    assert!(set_rules(&conn, vec![with("header", "x")]).is_err());
    assert!(
        set_rules(&conn, vec![with("starred", "ignored")]).unwrap()[0].conditions[0]
            .value
            .is_empty()
    );
}

#[test]
fn a_dangling_and_in_a_rule_search_is_dropped() {
    let conn = db();
    let saved = set_rules(
        &conn,
        vec![Rule {
            query: "from:alice AND".into(),
            star: true,
            ..Default::default()
        }],
    )
    .unwrap();
    let fields: Vec<&str> = saved[0]
        .conditions
        .iter()
        .map(|condition| condition.field.as_str())
        .collect();
    assert_eq!(fields, ["from"]);

    // Stored as nothing but `AND`, it matched nothing, and still does.
    let stored = serde_json::json!([{ "id": "old", "query": "AND", "star": true }]);
    crate::store::setting_set(&conn, "rules", &stored).unwrap();
    let read = rules(&conn).unwrap();
    assert_eq!(read[0].conditions.len(), 1);
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();
    assert!(
        pending_rule_actions(&conn, "a", "INBOX")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_rule_search_that_rows_would_change_stays_whole() {
    let conn = db();
    let query = "from:first from:alice OR to:team from:bob\nAND to:\"Support Team\"";
    let saved = set_rules(
        &conn,
        vec![Rule {
            query: query.into(),
            star: true,
            ..Default::default()
        }],
    )
    .unwrap();
    let only = &saved[0].conditions;
    assert_eq!(only.len(), 1);
    assert_eq!(
        (only[0].field.as_str(), only[0].value.as_str()),
        ("words", query)
    );
}

#[test]
fn older_releases_read_a_rule_as_the_same_search_or_none() {
    use crate::store::RuleCondition;
    let conn = db();
    let condition = |field: &str, value: &str, negate| RuleCondition {
        field: field.into(),
        value: value.into(),
        negate,
        ..Default::default()
    };
    let rule = |match_any, conditions| Rule {
        conditions,
        match_any,
        star: true,
        ..Default::default()
    };
    set_rules(
        &conn,
        vec![
            rule(
                false,
                vec![
                    condition("from", "a, b", false),
                    condition("words", "x y", false),
                ],
            ),
            rule(
                true,
                vec![condition("from", "a", false), condition("to", "b", false)],
            ),
            rule(false, vec![condition("subject", "s", true)]),
            rule(false, vec![]),
            rule(
                false,
                vec![
                    condition("words", "from:\"alice", false),
                    condition("subject", "urgent mail", false),
                ],
            ),
        ],
    )
    .unwrap();
    let stored = crate::store::settings_get(&conn, &["rules".to_string()]).unwrap();
    let queries: Vec<&str> = stored["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| rule["query"].as_str().unwrap())
        .collect();
    assert_eq!(
        queries,
        [
            "from:{a b} AND x y",
            "is:read AND is:unread",
            "is:read AND is:unread",
            "",
            "is:read AND is:unread"
        ]
    );
    let nothing = crate::search_query::SearchQuery::parse(queries[1]);
    assert!(nothing.read && nothing.unread);
    // This release still reads the conditions, not that search.
    let read = rules(&conn).unwrap();
    assert!(read[1].match_any && read[1].conditions.len() == 2);
    assert!(read[2].conditions[0].negate);
    assert!(
        serde_json::to_value(&read[0])
            .unwrap()
            .get("query")
            .is_none()
    );
}

#[test]
fn mail_filed_from_another_folder_has_not_arrived() {
    let conn = db();
    let known = message(1, "m@x", Some(&[]));
    upsert(&conn, "INBOX", std::slice::from_ref(&known));
    let filed = message(7, "m@x", Some(&[]));
    let fresh = message(8, "new@x", Some(&[]));
    let first_seen =
        crate::store::first_seen_messages(&conn, "a", "Archive", 7, 9, &[filed, fresh]).unwrap();
    let uids: Vec<u32> = first_seen.iter().map(|message| message.uid).collect();
    assert_eq!(uids, [8]);
}

#[test]
fn rules_leave_sent_mail_alone_and_refuse_to_be_empty() {
    let conn = db();
    let rule = Rule {
        query: "subject:s".into(),
        tags: vec!["todo".into()],
        ..Default::default()
    };
    set_rules(&conn, vec![rule.clone()]).unwrap();
    upsert(&conn, "Sent", &[message(1, "m@x", Some(&[]))]);
    apply_rules(&conn, "a", "Sent", 1, &[1]).unwrap();
    assert!(tags(&conn, "m@x").is_empty());

    // No search is all new mail; no action is nothing at all.
    let no_search = Rule {
        query: " ".into(),
        ..rule.clone()
    };
    assert!(
        set_rules(&conn, vec![no_search]).unwrap()[0]
            .conditions
            .is_empty()
    );
    let no_tag = Rule {
        tags: vec![],
        ..rule
    };
    assert!(set_rules(&conn, vec![no_tag]).is_err());
}

#[test]
fn renaming_a_tag_moves_it_on_the_server_and_merges_into_an_existing_one() {
    let conn = db();
    upsert(
        &conn,
        "INBOX",
        &[
            message(1, "one@x", Some(&["old"])),
            message(2, "both@x", Some(&["new", "old"])),
            message(3, "other@x", Some(&["keep"])),
        ],
    );
    assert_eq!(replace_tag(&conn, "old", Some("new"), true).unwrap(), ["a"]);
    assert_eq!(tags(&conn, "one@x"), ["new"]);
    assert_eq!(tags(&conn, "both@x"), ["new"]);
    assert_eq!(tags(&conn, "other@x"), ["keep"]);
    assert_eq!(tag_counts(&conn, None).unwrap().get("old"), None);

    let pushes = pending_tag_pushes(&conn, "a").unwrap();
    assert_eq!(pushes.len(), 2);
    assert!(
        pushes
            .iter()
            .any(|push| push.tag == "new" && push.add && push.uids == [1])
    );
    assert!(
        pushes
            .iter()
            .any(|push| push.tag == "old" && !push.add && push.uids == [1, 2])
    );
}

#[test]
fn a_deleted_tag_leaves_every_account_and_stays_gone_through_a_stale_sync() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["old", "keep"]))]);
    crate::store::upsert_messages(&conn, "b", "INBOX", &[message(1, "m@x", Some(&["old"]))])
        .unwrap();
    assert_eq!(replace_tag(&conn, "old", None, true).unwrap(), ["a", "b"]);
    assert_eq!(tags(&conn, "m@x"), ["keep"]);
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["old", "keep"]))]);
    assert_eq!(tags(&conn, "m@x"), ["keep"], "echo from before the push");
}

#[test]
fn replacing_a_tag_with_itself_or_an_unknown_one_changes_nothing() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["todo"]))]);
    assert!(
        replace_tag(&conn, "todo", Some("todo"), true)
            .unwrap()
            .is_empty()
    );
    assert!(replace_tag(&conn, "absent", None, true).unwrap().is_empty());
    assert_eq!(tags(&conn, "m@x"), ["todo"]);
    assert!(pending_tag_pushes(&conn, "a").unwrap().is_empty());
}

#[test]
fn local_mail_renames_without_waiting_for_a_server() {
    let conn = db();
    upsert(&conn, "Notes", &[message(1, "m@x", None)]);
    change_tags(&conn, "a", &["m@x".into()], &["old".into()], &[], false).unwrap();
    replace_tag(&conn, "old", Some("new"), false).unwrap();
    assert_eq!(tags(&conn, "m@x"), ["new"]);
    assert!(!has_pending_tags(&conn, "a").unwrap());
}

#[test]
fn rules_follow_a_rename_and_lose_a_deleted_tag() {
    let conn = db();
    let rule = |query: &str, tags: &[&str]| Rule {
        query: query.into(),
        tags: tags.iter().map(|tag| tag.to_string()).collect(),
        ..Default::default()
    };
    set_rules(
        &conn,
        vec![
            rule("from:a", &["old", "keep"]),
            rule("from:b tag:OLD tag:older", &["keep"]),
            rule("from:c", &["old"]),
        ],
    )
    .unwrap();

    let renamed = replace_rule_tag(&conn, "old", Some("new")).unwrap();
    assert_eq!(renamed[0].tags, ["keep", "new"]);
    let values: Vec<&str> = renamed[1]
        .conditions
        .iter()
        .map(|condition| condition.value.as_str())
        .collect();
    assert_eq!(values, ["b", "new", "older"]);
    assert_eq!(renamed[2].tags, ["new"]);

    let deleted = replace_rule_tag(&conn, "new", None).unwrap();
    assert_eq!(deleted.len(), 2, "a rule with nothing left to do is gone");
    assert_eq!(deleted[0].tags, ["keep"]);
    assert_eq!(rules(&conn).unwrap().len(), 2);
}

#[test]
fn deleting_a_tag_turns_off_rules_for_mail_without_it() {
    use crate::store::RuleCondition;
    let conn = db();
    let rule = |negate| Rule {
        conditions: vec![RuleCondition {
            field: "tag".into(),
            value: "old".into(),
            negate,
            ..Default::default()
        }],
        star: true,
        ..Default::default()
    };
    let words = Rule {
        conditions: vec![RuleCondition {
            field: "words".into(),
            value: "tag:old".into(),
            negate: true,
            ..Default::default()
        }],
        star: true,
        ..Default::default()
    };
    set_rules(&conn, vec![rule(true), rule(false), words]).unwrap();
    let kept = replace_rule_tag(&conn, "old", None).unwrap();
    assert!(kept[0].disabled, "would now take all mail");
    assert!(!kept[1].disabled, "takes no mail, as before");
    assert!(kept[2].disabled);
}

#[test]
fn a_deleted_tag_leaves_a_rule_its_other_actions() {
    let conn = db();
    let rule = Rule {
        query: "from:a".into(),
        tags: vec!["old".into()],
        star: true,
        ..Default::default()
    };
    set_rules(&conn, vec![rule]).unwrap();
    let kept = replace_rule_tag(&conn, "old", None).unwrap();
    assert_eq!(kept.len(), 1);
    assert!(kept[0].tags.is_empty() && kept[0].star);
}

#[test]
fn rules_may_do_anything_but_nothing() {
    let conn = db();
    let rule = |move_to: &str, folder: &str| Rule {
        query: "from:a".into(),
        move_to: move_to.into(),
        folder: folder.into(),
        ..Default::default()
    };
    assert!(set_rules(&conn, vec![rule("", "")]).is_err());
    assert!(set_rules(&conn, vec![rule("folder", " ")]).is_err());
    assert!(set_rules(&conn, vec![rule("somewhere", "")]).is_err());
    let kept = set_rules(
        &conn,
        vec![rule("trash", "stray"), rule("folder", " Work ")],
    )
    .unwrap();
    assert_eq!(kept[0].folder, "");
    assert_eq!(kept[1].folder, "Work");
}

#[test]
fn matching_rules_add_up_and_the_first_move_wins() {
    let conn = db();
    let rule = |query: &str| Rule {
        query: query.into(),
        ..Default::default()
    };
    set_rules(
        &conn,
        vec![
            Rule {
                mark_read: true,
                ..rule("subject:s")
            },
            Rule {
                move_to: "trash".into(),
                ..rule("subject:s")
            },
            Rule {
                star: true,
                move_to: "archive".into(),
                ..rule("subject:s")
            },
        ],
    )
    .unwrap();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);

    apply_rules(&conn, "a", "INBOX", 9, &[1]).unwrap();
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert_eq!(queued.len(), 1);
    let action = &queued[0];
    assert_eq!((action.uid, action.uidvalidity), (1, 9));
    assert!(action.mark_read && action.star && action.trash);
    assert_eq!(action.target, "");
}

#[test]
fn a_rule_without_a_search_takes_all_new_mail() {
    let conn = db();
    set_rules(
        &conn,
        vec![Rule {
            star: true,
            ..Default::default()
        }],
    )
    .unwrap();
    upsert(
        &conn,
        "INBOX",
        &[message(1, "m@x", Some(&[])), message(2, "n@x", Some(&[]))],
    );

    apply_rules(&conn, "a", "INBOX", 1, &[1, 2]).unwrap();
    assert_eq!(pending_rule_actions(&conn, "a", "INBOX").unwrap().len(), 2);
}

#[test]
fn running_a_rule_by_hand_takes_inbox_mail_and_is_safe_to_repeat() {
    let conn = db();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, email, display_name, avatar_url, config, created_at, updated_at)
         VALUES('a', 'imap', 'imap', 'a@x.test', '', '', '{}', 0, 0)",
        [],
    )
    .unwrap();
    crate::store::set_folder_state(&conn, "a", "INBOX", 7, 10).unwrap();
    let rules = set_rules(
        &conn,
        vec![Rule {
            id: "r".into(),
            query: "subject:s".into(),
            star: true,
            copy_account: "a".into(),
            copy_folder: "Saved".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    let id = &rules[0].id;
    upsert(
        &conn,
        "INBOX",
        &[message(1, "m@x", Some(&[])), message(2, "n@x", Some(&[]))],
    );
    upsert(&conn, "Saved", &[message(9, "n@x", Some(&[]))]);
    upsert(&conn, "Other", &[message(5, "o@x", Some(&[]))]);

    assert_eq!(count_existing_rule_matches(&conn, id).unwrap(), 2);
    assert_eq!(
        queue_existing_rule(&conn, id).unwrap(),
        [("a".to_string(), 2)]
    );
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert_eq!(queued.len(), 2);
    assert_eq!(queued[0].uidvalidity, 7);
    assert_eq!(queued[0].copies.len(), 1);
    assert!(
        pending_rule_actions(&conn, "a", "Other")
            .unwrap()
            .is_empty()
    );
    assert!(queue_existing_rule(&conn, id).unwrap().is_empty());
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert_eq!(queued[0].copies.len(), 1);
}

fn account(conn: &Connection, id: &str) {
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, email, display_name, avatar_url, config, created_at, updated_at)
         VALUES(?1, 'imap', 'imap', ?1, '', '', '{}', 0, 0)",
        [id],
    )
    .unwrap();
}

#[test]
fn a_rule_turned_off_does_nothing() {
    let conn = db();
    account(&conn, "a");
    crate::store::set_folder_state(&conn, "a", "INBOX", 7, 10).unwrap();
    let rules = set_rules(
        &conn,
        vec![Rule {
            star: true,
            disabled: true,
            ..Default::default()
        }],
    )
    .unwrap();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);

    apply_rules(&conn, "a", "INBOX", 7, &[1]).unwrap();
    assert!(
        pending_rule_actions(&conn, "a", "INBOX")
            .unwrap()
            .is_empty()
    );
    assert!(queue_existing_rule(&conn, &rules[0].id).is_err());
}

#[test]
fn mail_without_a_message_id_is_not_copied_or_moved_across_accounts() {
    let conn = db();
    set_rules(
        &conn,
        vec![Rule {
            star: true,
            move_to: "folder".into(),
            folder: "Saved".into(),
            folder_account: "b".into(),
            copy_account: "b".into(),
            copy_folder: "Other".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    upsert(&conn, "INBOX", &[message(1, "", Some(&[]))]);

    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert!(queued[0].star);
    assert!(queued[0].copies.is_empty() && !queued[0].trash);
    let log = crate::store::rule_log(&conn).unwrap();
    assert!(log.iter().any(|entry| entry.failed));
}

#[test]
fn removing_an_account_narrows_a_rule_or_turns_it_off() {
    let conn = db();
    let rule = |accounts: &[&str], copy: &str| Rule {
        star: true,
        accounts: accounts.iter().map(|id| id.to_string()).collect(),
        copy_account: copy.into(),
        copy_folder: if copy.is_empty() { "" } else { "Saved" }.into(),
        ..Default::default()
    };
    set_rules(
        &conn,
        vec![
            rule(&["gone", "kept"], ""),
            rule(&["gone"], ""),
            rule(&[], "gone"),
        ],
    )
    .unwrap();

    crate::store::forget_rule_account(&conn, "gone").unwrap();
    let rules = crate::store::rules(&conn).unwrap();
    assert_eq!(rules[0].accounts, ["kept"]);
    assert!(!rules[0].disabled);
    assert_eq!(rules[1].accounts, ["gone"]);
    assert!(rules[1].disabled && rules[2].disabled);
}

#[test]
fn what_rules_did_is_logged_and_a_given_up_action_counts_against_its_rule() {
    let conn = db();
    let rules = set_rules(
        &conn,
        vec![Rule {
            star: true,
            ..Default::default()
        }],
    )
    .unwrap();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();

    for _ in 0..5 {
        retry_rule_actions(&conn, "a", "INBOX", &[1], 0, "no such folder").unwrap();
    }
    let log = crate::store::rule_log(&conn).unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].rule_id, rules[0].id);
    assert!(log[0].failed);
    assert_eq!(log[0].detail, "no such folder");
    assert_eq!(log[0].subject, "s");
    assert_eq!(log[1].subject, "s");
    assert!(!log[1].failed);
}

#[test]
fn a_run_by_hand_reports_what_is_left_and_can_be_stopped() {
    let conn = db();
    account(&conn, "a");
    crate::store::set_folder_state(&conn, "a", "INBOX", 7, 10).unwrap();
    let rules = set_rules(
        &conn,
        vec![Rule {
            query: "subject:s".into(),
            star: true,
            ..Default::default()
        }],
    )
    .unwrap();
    let id = rules[0].id.clone();
    upsert(
        &conn,
        "INBOX",
        &[message(1, "m@x", Some(&[])), message(2, "n@x", Some(&[]))],
    );

    queue_existing_rule(&conn, &id).unwrap();
    assert_eq!(crate::store::running_rules(&conn).unwrap()[&id], 2);
    crate::store::stop_rule(&conn, &id).unwrap();
    assert!(crate::store::running_rules(&conn).unwrap().is_empty());
    assert!(
        pending_rule_actions(&conn, "a", "INBOX")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_run_by_hand_doesnt_skip_mail_another_rule_has_work_queued_for() {
    let conn = db();
    account(&conn, "a");
    crate::store::set_folder_state(&conn, "a", "INBOX", 7, 10).unwrap();
    let rule = |star: bool| Rule {
        query: "subject:s".into(),
        star,
        mark_read: !star,
        ..Default::default()
    };
    let rules = set_rules(&conn, vec![rule(true), rule(false)]).unwrap();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);

    queue_existing_rule(&conn, &rules[0].id).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert_eq!(
        queue_existing_rule(&conn, &rules[1].id).unwrap(),
        [("a".to_string(), 1)]
    );
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert_eq!(queued.len(), 2);
    assert!(queued.iter().any(|action| action.star));
    assert!(queued.iter().any(|action| action.mark_read));

    // The same rule again adds nothing.
    assert!(queue_existing_rule(&conn, &rules[1].id).unwrap().is_empty());
}

#[test]
fn what_a_stopped_run_had_in_flight_leaves_a_later_run_alone() {
    let conn = db();
    account(&conn, "a");
    crate::store::set_folder_state(&conn, "a", "INBOX", 7, 10).unwrap();
    let rules = set_rules(
        &conn,
        vec![Rule {
            query: "subject:s".into(),
            copy_account: "a".into(),
            copy_folder: "Saved".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    let id = rules[0].id.clone();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);

    queue_existing_rule(&conn, &id).unwrap();
    let old = pending_rule_actions(&conn, "a", "INBOX").unwrap().remove(0);
    crate::store::stop_rule(&conn, &id).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    queue_existing_rule(&conn, &id).unwrap();
    for _ in 0..5 {
        retry_rule_actions(&conn, "a", "INBOX", &[1], old.run, "x").unwrap();
    }
    finish_rule_actions(&conn, "a", "INBOX", &[1], old.run).unwrap();

    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert_eq!(queued.len(), 1);
    assert_ne!(queued[0].run, old.run);
    assert_eq!(queued[0].copies, old.copies);
}

#[test]
fn a_rule_runs_only_on_its_accounts() {
    let conn = db();
    let rule = |accounts: &[&str]| Rule {
        query: "subject:s".into(),
        star: true,
        accounts: accounts.iter().map(|id| id.to_string()).collect(),
        ..Default::default()
    };
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);

    set_rules(&conn, vec![rule(&["other"])]).unwrap();
    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();
    assert!(
        pending_rule_actions(&conn, "a", "INBOX")
            .unwrap()
            .is_empty()
    );

    set_rules(&conn, vec![rule(&["a", "other"])]).unwrap();
    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();
    assert_eq!(pending_rule_actions(&conn, "a", "INBOX").unwrap().len(), 1);
}

#[test]
fn a_copy_is_queued_unless_the_mail_is_already_there() {
    let conn = db();
    set_rules(
        &conn,
        vec![
            Rule {
                query: "subject:s".into(),
                copy_account: "b".into(),
                copy_folder: "Saved".into(),
                ..Default::default()
            },
            Rule {
                query: "subject:s".into(),
                copy_account: "a".into(),
                copy_folder: "INBOX".into(),
                ..Default::default()
            },
        ],
    )
    .unwrap();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);

    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    // Not to where the message already is.
    let copy = RuleCopy {
        account: "b".into(),
        folder: "Saved".into(),
        ..RuleCopy::default()
    };
    assert_eq!(queued[0].copies, [copy.clone()]);
    assert!(!queued[0].trash && queued[0].target.is_empty());
}

#[test]
fn a_copy_to_where_the_mail_is_moving_is_left_to_the_move() {
    let conn = db();
    crate::store::ensure_folder(&conn, "a", "Saved").unwrap();
    set_rules(
        &conn,
        vec![
            Rule {
                query: "subject:s".into(),
                copy_account: "a".into(),
                copy_folder: "Saved".into(),
                ..Default::default()
            },
            Rule {
                query: "subject:s".into(),
                move_to: "folder".into(),
                folder: "Saved".into(),
                ..Default::default()
            },
        ],
    )
    .unwrap();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);

    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert_eq!(queued[0].target, "Saved");
    assert!(queued[0].copies.is_empty());
}

#[test]
fn a_copy_to_trash_is_left_to_the_move_there() {
    let conn = db();
    crate::store::upsert_folders(
        &conn,
        "a",
        &[crate::imap::Folder {
            name: "Bin".into(),
            role: "trash".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    set_rules(
        &conn,
        vec![Rule {
            query: "subject:s".into(),
            move_to: "trash".into(),
            copy_account: "a".into(),
            copy_folder: "Bin".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);

    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert!(queued[0].trash && queued[0].copies.is_empty());
}

#[test]
fn a_move_that_lost_to_another_rule_counts_as_a_failure() {
    let conn = db();
    let lost = crate::store::RuleAction {
        rule_ids: vec!["r".into()],
        ..Default::default()
    };
    crate::store::log_rule_lost_moves(&conn, "a", &[lost]).unwrap();
    let log = crate::store::rule_log(&conn).unwrap();
    assert_eq!(log[0].rule_id, "r");
    assert!(log[0].failed);
}

#[test]
fn a_move_to_another_account_is_a_copy_and_then_trash() {
    let conn = db();
    set_rules(
        &conn,
        vec![Rule {
            query: "subject:s".into(),
            move_to: "folder".into(),
            folder: "Saved".into(),
            folder_account: "b".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);

    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert!(queued[0].trash);
    assert_eq!(queued[0].target, "");
    assert_eq!(queued[0].copies.len(), 1);
    assert_eq!(queued[0].copies[0].account, "b");
}

#[test]
fn a_copy_needs_both_its_account_and_folder() {
    let conn = db();
    let refused = set_rules(
        &conn,
        vec![Rule {
            query: "subject:s".into(),
            copy_folder: "Saved".into(),
            ..Default::default()
        }],
    );
    assert!(refused.is_err());
}

#[test]
fn a_star_is_queued_and_a_tag_is_not() {
    let conn = db();
    let starred = Rule {
        query: "from:x".into(),
        star: true,
        ..Default::default()
    };
    let tagged = Rule {
        query: "subject:s".into(),
        tags: vec!["todo".into()],
        ..Default::default()
    };
    set_rules(&conn, vec![starred, tagged]).unwrap();
    let mut from_x = message(1, "m@x", Some(&[]));
    from_x.from_addr = "x@x.test".into();
    upsert(&conn, "INBOX", &[from_x, message(2, "n@x", Some(&[]))]);

    apply_rules(&conn, "a", "INBOX", 1, &[1, 2]).unwrap();
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert_eq!(queued.iter().map(|a| a.uid).collect::<Vec<_>>(), [1]);
    assert_eq!(tags(&conn, "n@x"), ["todo"]);
}

#[test]
fn a_move_to_a_folder_the_account_lacks_is_skipped() {
    let conn = db();
    let rule = Rule {
        query: "subject:s".into(),
        mark_read: true,
        move_to: "folder".into(),
        folder: "Nowhere".into(),
        ..Default::default()
    };
    set_rules(&conn, vec![rule]).unwrap();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();
    let queued = pending_rule_actions(&conn, "a", "INBOX").unwrap();
    assert!(queued[0].mark_read);
    assert_eq!(queued[0].target, "");
    assert!(!queued[0].trash);
}

#[test]
fn a_rule_finds_a_folder_by_the_name_people_see() {
    let conn = db();
    let wire = crate::utf7::encode("日本語");
    conn.execute(
        "INSERT INTO folders(account, name) VALUES ('a', ?1)",
        [&wire],
    )
    .unwrap();
    let rule = Rule {
        query: "subject:s".into(),
        move_to: "folder".into(),
        folder: "日本語".into(),
        ..Default::default()
    };
    set_rules(&conn, vec![rule]).unwrap();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    apply_rules(&conn, "a", "INBOX", 1, &[1]).unwrap();
    assert_eq!(
        pending_rule_actions(&conn, "a", "INBOX").unwrap()[0].target,
        wire
    );
}

#[test]
fn queued_actions_retry_a_few_times_then_give_up() {
    let conn = db();
    let rule = Rule {
        query: "subject:s".into(),
        move_to: "trash".into(),
        ..Default::default()
    };
    set_rules(&conn, vec![rule]).unwrap();
    upsert(
        &conn,
        "INBOX",
        &[message(1, "m@x", Some(&[])), message(2, "n@x", Some(&[]))],
    );
    apply_rules(&conn, "a", "INBOX", 1, &[1, 2]).unwrap();

    finish_rule_actions(&conn, "a", "INBOX", &[2], 0).unwrap();
    for _ in 0..4 {
        assert_eq!(
            retry_rule_actions(&conn, "a", "INBOX", &[1], 0, "x").unwrap(),
            0
        );
    }
    assert_eq!(pending_rule_actions(&conn, "a", "INBOX").unwrap().len(), 1);
    assert_eq!(
        retry_rule_actions(&conn, "a", "INBOX", &[1], 0, "x").unwrap(),
        1
    );
    assert!(
        pending_rule_actions(&conn, "a", "INBOX")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_rename_with_its_rules_changes_both_and_leaves_no_old_tag_for_new_mail() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["old"]))]);
    let rule = Rule {
        query: "subject:s".into(),
        tags: vec!["old".into()],
        ..Default::default()
    };
    set_rules(&conn, vec![rule]).unwrap();

    let (accounts, rules) = replace_tag_and_rules(&conn, "old", Some("new")).unwrap();
    assert_eq!(accounts, ["a"]);
    assert_eq!(rules[0].tags, ["new"]);
    assert_eq!(tags(&conn, "m@x"), ["new"]);

    upsert(&conn, "INBOX", &[message(2, "n@x", Some(&[]))]);
    apply_rules(&conn, "a", "INBOX", 1, &[2]).unwrap();
    assert_eq!(tags(&conn, "n@x"), ["new"]);
    assert_eq!(tag_counts(&conn, None).unwrap().get("old"), None);
}

#[test]
fn a_tag_learned_from_the_server_can_leave_right_away() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["todo"]))]);
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    assert!(tags(&conn, "m@x").is_empty());
}

#[test]
fn removal_elsewhere_clears_the_remaining_copies() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["todo"]))]);
    upsert(&conn, "Archive", &[message(9, "m@x", Some(&["todo"]))]);
    age_tags(&conn);
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    assert!(tags(&conn, "m@x").is_empty());
    assert_eq!(
        pending_tag_pushes(&conn, "a").unwrap(),
        [TagPush {
            folder: "Archive".into(),
            tag: "todo".into(),
            add: false,
            uids: vec![9],
        }]
    );
}

#[test]
fn pushes_cover_every_copy_and_settle_only_when_all_agree() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    upsert(&conn, "Archive", &[message(9, "m@x", Some(&[]))]);
    change_tags(&conn, "a", &["m@x".into()], &["todo".into()], &[], true).unwrap();
    let pushes = pending_tag_pushes(&conn, "a").unwrap();
    assert_eq!(pushes.len(), 2);

    record_tag_push(&conn, "a", &pushes[0]).unwrap();
    settle_pending_tags(&conn, "a", &HashSet::new()).unwrap();
    assert_eq!(state(&conn, "todo"), PENDING_ADD, "one copy still lacks it");

    record_tag_push(&conn, "a", &pushes[1]).unwrap();
    settle_pending_tags(&conn, "a", &HashSet::new()).unwrap();
    assert_eq!(state(&conn, "todo"), SYNCED);
    assert!(pending_tag_pushes(&conn, "a").unwrap().is_empty());
}

#[test]
fn a_refused_keyword_keeps_the_tag_and_blocks_only_that_tag() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    change_tags(
        &conn,
        "a",
        &["m@x".into()],
        &["new".into(), "old".into()],
        &[],
        true,
    )
    .unwrap();
    let refused = HashSet::from([("INBOX".to_string(), "new".to_string())]);
    for push in pending_tag_pushes(&conn, "a").unwrap() {
        if push.tag == "old" {
            record_tag_push(&conn, "a", &push).unwrap();
        }
    }
    settle_pending_tags(&conn, "a", &refused).unwrap();
    assert_eq!(tags(&conn, "m@x"), ["new", "old"]);
    assert_eq!(state(&conn, "old"), SYNCED);
    assert_eq!(state(&conn, "new"), PENDING_ADD);

    change_tags(&conn, "a", &["m@x".into()], &[], &["new".into()], true).unwrap();
    settle_pending_tags(&conn, "a", &refused).unwrap();
    assert_eq!(tags(&conn, "m@x"), ["old"]);
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM message_tags", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 2, "removal done, its tombstone kept for a while");
}

#[test]
fn local_only_changes_never_wait_for_a_server() {
    let conn = db();
    upsert(&conn, "Notes", &[message(1, "m@x", None)]);
    change_tags(&conn, "a", &["m@x".into()], &["todo".into()], &[], false).unwrap();
    assert_eq!(state(&conn, "todo"), SYNCED);
    assert!(pending_tag_pushes(&conn, "a").unwrap().is_empty());
    change_tags(&conn, "a", &["m@x".into()], &[], &["todo".into()], false).unwrap();
    assert!(tags(&conn, "m@x").is_empty());
}

#[test]
fn a_message_without_a_message_id_is_tagged_by_location_until_uids_reset() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(4, "", Some(&["todo"]))]);
    assert_eq!(tags(&conn, "uid:INBOX:4"), ["todo"]);
    crate::store::clear_folder_messages(&conn, "a", "INBOX").unwrap();
    assert!(tags(&conn, "uid:INBOX:4").is_empty());
}

#[test]
fn a_keyword_seen_on_one_copy_is_written_to_the_others() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    upsert(&conn, "Archive", &[message(9, "m@x", Some(&[]))]);
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["todo"]))]);
    assert_eq!(
        pending_tag_pushes(&conn, "a").unwrap(),
        [TagPush {
            folder: "Archive".into(),
            tag: "todo".into(),
            add: true,
            uids: vec![9],
        }]
    );
}

#[test]
fn mail_cached_before_tags_gets_one_full_read() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", None)]);
    assert!(needs_tag_baseline(&conn, "a", "INBOX").unwrap());
    observe_server_tags(&conn, "a", "INBOX", 1, &["todo".to_string()]).unwrap();
    assert_eq!(tags(&conn, "m@x"), ["todo"]);
    upsert(&conn, "INBOX", &[message(2, "n@x", None)]);
    mark_tag_baseline(&conn, "a", "INBOX").unwrap();
    assert!(!needs_tag_baseline(&conn, "a", "INBOX").unwrap());
}

fn with_accounts(conn: &Connection, ids: &[&str]) {
    for id in ids {
        conn.execute("INSERT INTO accounts(id) VALUES (?1)", [id])
            .unwrap();
    }
}

#[test]
fn a_forwarded_mark_is_mirrored_but_is_not_one_of_the_users_tags() {
    let conn = db();
    with_accounts(&conn, &["a"]);
    upsert(&conn, "INBOX", &[message(1, "<M@x>", Some(&[]))]);
    assert!(
        mark_forwarded(&conn, "<gone@x>", "a", "a", true)
            .unwrap()
            .is_empty()
    );
    assert!(
        mark_forwarded(&conn, " <> ", "a", "a", true)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        mark_forwarded(&conn, "<M@x>", "a", "a", true).unwrap(),
        ["a"]
    );
    assert_eq!(
        message_tags(&conn, "a", "INBOX", 1).unwrap(),
        (vec![], true)
    );
    let pushes = pending_tag_pushes(&conn, "a").unwrap();
    assert_eq!(pushes.len(), 1);
    assert_eq!(crate::tags::tag_to_keyword(&pushes[0].tag), "$Forwarded");

    // Nowhere the user's tags are listed.
    assert!(!has_tags(&conn, "a").unwrap());
    assert!(tag_counts(&conn, None).unwrap().is_empty());
    let targets = BTreeMap::from([("INBOX".to_string(), vec![1])]);
    let tagged = retag(&conn, "a", &targets, &["todo".into()], &[], true).unwrap();
    assert_eq!(tagged, ["todo"]);
    assert!(has_tags(&conn, "a").unwrap());
    let cards = HashMap::from([("card".to_string(), vec!["m@x".to_string()])]);
    assert_eq!(tags_of_cards(&conn, "a", cards).unwrap()["card"], ["todo"]);
    assert_eq!(
        message_tags(&conn, "a", "INBOX", 1).unwrap(),
        (vec!["todo".to_string()], true)
    );
}

/// A mailbox that takes no keywords keeps the mark on this device.
#[test]
fn a_refused_forwarded_mark_stays_through_syncs() {
    let conn = db();
    with_accounts(&conn, &["a"]);
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    mark_forwarded(&conn, "m@x", "a", "a", true).unwrap();
    let refused = HashSet::from([("INBOX".to_string(), FORWARDED.to_string())]);
    settle_pending_tags(&conn, "a", &refused).unwrap();
    age_tags(&conn);
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&[]))]);
    assert!(message_tags(&conn, "a", "INBOX", 1).unwrap().1);
}

#[test]
fn a_forward_marks_the_account_it_came_from() {
    let conn = db();
    with_accounts(&conn, &["a", "b", "c"]);
    for account in ["a", "b"] {
        crate::store::upsert_messages(&conn, account, "INBOX", &[message(1, "m@x", Some(&[]))])
            .unwrap();
    }
    let mark = |account, from| mark_forwarded(&conn, "m@x", account, from, true).unwrap();
    assert_eq!(mark("b", "a"), ["b"]);
    assert!(!message_tags(&conn, "a", "INBOX", 1).unwrap().1);
    // Gone from the account it was in: not some other copy.
    assert!(mark("c", "a").is_empty());
    assert!(!message_tags(&conn, "a", "INBOX", 1).unwrap().1);
    // A draft that names no account here: the one it goes from, else any.
    assert_eq!(mark("elsewhere", "a"), ["a"]);
    assert_eq!(mark("", "a"), ["a"]);
    assert_eq!(mark("", "c"), ["a", "b"]);
}

#[test]
fn a_forward_of_archived_mail_marks_it_in_local_folders() {
    let conn = db();
    let local = crate::store::LOCAL_ACCOUNT_ID;
    crate::store::upsert_messages(&conn, local, "Garden", &[message(1, "m@x", None)]).unwrap();
    assert_eq!(
        mark_forwarded(&conn, "m@x", local, "a", false).unwrap(),
        [local]
    );
    // Moved there from an account, which this store doesn't list.
    assert_eq!(
        mark_forwarded(&conn, "m@x", "a", "a", false).unwrap(),
        [local]
    );
    assert!(message_tags(&conn, local, "Garden", 1).unwrap().1);
    assert!(!has_pending_tags(&conn, local).unwrap());
}

/// Mail synced before the mark was known gets its keywords read once more.
#[test]
fn mailboxes_from_before_the_mark_are_read_again_once() {
    let conn = db();
    upsert(&conn, "INBOX", &[message(1, "m@x", Some(&["todo"]))]);
    crate::store::set_folder_state(&conn, "a", "INBOX", 7, 2).unwrap();
    assert!(!needs_tag_baseline(&conn, "a", "INBOX").unwrap());
    conn.execute("UPDATE folder_state SET reread_keywords = 1", [])
        .unwrap();
    assert!(needs_tag_baseline(&conn, "a", "INBOX").unwrap());
    let shown = ["$forwarded".to_string(), "todo".to_string()];
    observe_server_tags(&conn, "a", "INBOX", 1, &shown).unwrap();
    mark_tag_baseline(&conn, "a", "INBOX").unwrap();
    assert!(!needs_tag_baseline(&conn, "a", "INBOX").unwrap());
    assert_eq!(
        message_tags(&conn, "a", "INBOX", 1).unwrap(),
        (vec!["todo".to_string()], true)
    );
}
