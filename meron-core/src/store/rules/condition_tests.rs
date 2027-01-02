use super::*;
use crate::imap::{MessageHeader, Recipient};

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    crate::store::run_migrations(&conn).unwrap();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, email, display_name, avatar_url, config, created_at, updated_at)
         VALUES('a', 'imap', 'imap', 'a@example.com', '', '', '{}', 0, 0)",
        [],
    )
    .unwrap();
    conn
}

fn header(uid: u32, from_name: &str, from_addr: &str, subject: &str) -> MessageHeader {
    MessageHeader {
        uid,
        subject: subject.into(),
        from_name: from_name.into(),
        from_addr: from_addr.into(),
        date: 1_700_000_000 + uid as i64,
        message_id: format!("<{uid}@example.com>"),
        ..Default::default()
    }
}

fn condition(field: &str, value: &str) -> RuleCondition {
    RuleCondition::new(field, value)
}

/// Which of `uids` in `folder` a starring rule with `conditions` takes.
fn matching(
    conn: &Connection,
    folder: &str,
    conditions: Vec<RuleCondition>,
    uids: &[u32],
) -> Vec<u32> {
    let rule = clean_rule(Rule {
        conditions,
        star: true,
        ..Default::default()
    })
    .unwrap();
    rule_matching_uids(conn, "a", folder, &rule, uids).unwrap()
}

fn set_body(conn: &Connection, uid: u32, body: Option<&str>, html: Option<&str>) {
    conn.execute(
        "UPDATE messages SET body = ?2, json = json_set(json, '$.body_html', ?3) WHERE uid = ?1",
        params![uid, body, html],
    )
    .unwrap();
}

#[test]
fn patterns_match_header_fields_ignoring_case() {
    let conn = db();
    crate::store::upsert_messages(
        &conn,
        "a",
        "INBOX",
        &[
            header(1, "Shop", "orders@shop.example", "Order #12345 shipped"),
            header(2, "Shop", "news@shop.example", "Weekly deals"),
            header(3, "Ann", "ann@example.com", "order #12 question"),
        ],
    )
    .unwrap();
    let pattern = |field: &str, value: &str| RuleCondition {
        regex: true,
        ..condition(field, value)
    };
    assert_eq!(
        matching(
            &conn,
            "INBOX",
            vec![pattern("subject", r"^order #\d{5}\b")],
            &[1, 2, 3]
        ),
        [1]
    );
    assert_eq!(
        matching(
            &conn,
            "INBOX",
            vec![pattern("from", r"^(orders|news)@shop\.example$")],
            &[1, 2, 3]
        ),
        [1, 2]
    );
    // The name and the address as a header writes them.
    assert_eq!(
        matching(&conn, "INBOX", vec![pattern("from", r"^ann <")], &[1, 2, 3]),
        [3]
    );
    let not_orders = RuleCondition {
        negate: true,
        ..pattern("subject", "order")
    };
    assert_eq!(matching(&conn, "INBOX", vec![not_orders], &[1, 2, 3]), [2]);
    // A pattern is one value: its commas are its own.
    assert_eq!(
        matching(
            &conn,
            "INBOX",
            vec![pattern("subject", r"\d{2,5}")],
            &[1, 2, 3]
        ),
        [1, 3]
    );
}

#[test]
fn accents_can_be_ignored_in_text_and_patterns() {
    let conn = db();
    crate::store::upsert_messages(
        &conn,
        "a",
        "INBOX",
        &[
            header(1, "Łukasz Żółw", "lukasz@example.pl", "Zażółć gęślą jaźń"),
            header(2, "Lukasz", "l@example.pl", "Plain subject"),
        ],
    )
    .unwrap();
    let plain = |field: &str, value: &str| RuleCondition {
        ignore_accents: true,
        ..condition(field, value)
    };
    assert_eq!(
        matching(&conn, "INBOX", vec![plain("subject", "GESLA")], &[1, 2]),
        [1]
    );
    assert_eq!(
        matching(&conn, "INBOX", vec![plain("from", "zolw, nobody")], &[1, 2]),
        [1]
    );
    // The value's accents go too.
    assert_eq!(
        matching(&conn, "INBOX", vec![plain("from", "Łukasz")], &[1, 2]),
        [1, 2]
    );
    // Without, accents count.
    assert!(matching(&conn, "INBOX", vec![condition("subject", "gesla")], &[1, 2]).is_empty());
    let pattern = RuleCondition {
        regex: true,
        ..plain("subject", r"^zazolc\b")
    };
    assert_eq!(matching(&conn, "INBOX", vec![pattern], &[1, 2]), [1]);
}

#[test]
fn recipients_and_attachment_names_read_one_by_one() {
    let conn = db();
    let mut with_files = header(1, "Ann", "ann@example.com", "Invoice");
    with_files.to = vec![Recipient {
        name: "Billing".into(),
        addr: "billing@client.example".into(),
    }];
    with_files.files = Some(vec![
        crate::store::CardFile {
            filename: "Faktura_2026-11.PDF".into(),
            mime: "application/pdf".into(),
        },
        crate::store::CardFile {
            filename: "logo.png".into(),
            mime: "image/png".into(),
        },
    ]);
    let mut other = header(2, "Bob", "bob@example.com", "Photos");
    other.to = vec![Recipient {
        name: "".into(),
        addr: "me@example.com".into(),
    }];
    other.files = Some(vec![crate::store::CardFile {
        filename: "beach.jpg".into(),
        mime: "image/jpeg".into(),
    }]);
    crate::store::upsert_messages(
        &conn,
        "a",
        "INBOX",
        &[with_files, other, header(3, "C", "c@x", "None")],
    )
    .unwrap();
    let pattern = |field: &str, value: &str| RuleCondition {
        regex: true,
        ..condition(field, value)
    };
    assert_eq!(
        matching(
            &conn,
            "INBOX",
            vec![pattern("to", r"@client\.example$")],
            &[1, 2, 3]
        ),
        [1]
    );
    assert_eq!(
        matching(
            &conn,
            "INBOX",
            vec![pattern("attachment_name", r"^faktura.*\.pdf$")],
            &[1, 2, 3]
        ),
        [1]
    );
    assert_eq!(
        matching(
            &conn,
            "INBOX",
            vec![condition("attachment_name", ".jpg, .pdf")],
            &[1, 2, 3]
        ),
        [1, 2]
    );
    let no_pdf = RuleCondition {
        negate: true,
        ..condition("attachment_name", ".pdf")
    };
    assert_eq!(matching(&conn, "INBOX", vec![no_pdf], &[1, 2, 3]), [2, 3]);
}

#[test]
fn a_body_condition_can_skip_what_a_reply_quotes() {
    let conn = db();
    crate::store::upsert_messages(
        &conn,
        "a",
        "INBOX",
        &[
            header(1, "Ann", "ann@example.com", "Re: plans"),
            header(2, "Bob", "bob@example.com", "Re: invoice"),
            header(3, "Cy", "cy@example.com", "Fwd: invoice"),
            header(4, "Di", "di@example.com", "Re: html"),
        ],
    )
    .unwrap();
    set_body(
        &conn,
        1,
        Some("Sounds good.\n\nOn Mon, Bob <bob@example.com> wrote:\n> the invoice is attached\n"),
        None,
    );
    set_body(
        &conn,
        2,
        Some("Here is the invoice.\n\nOn Mon, Ann wrote:\n> send it\n"),
        None,
    );
    set_body(
        &conn,
        3,
        Some("FYI\n\nOn Mon, Ann wrote:\n> the invoice\n"),
        None,
    );
    set_body(
        &conn,
        4,
        Some("Thanks\n\n> invoice"),
        Some(r#"<p>Thanks</p><div class="gmail_quote"><blockquote>the invoice</blockquote></div>"#),
    );
    let all = matching(
        &conn,
        "INBOX",
        vec![condition("body", "invoice")],
        &[1, 2, 3, 4],
    );
    assert_eq!(all, [1, 2, 3, 4]);
    let own = RuleCondition {
        skip_quoted: true,
        ..condition("body", "invoice")
    };
    // A forward passes on what it quotes: that is its content.
    assert_eq!(
        matching(&conn, "INBOX", vec![own.clone()], &[1, 2, 3, 4]),
        [2, 3]
    );
    let not = RuleCondition {
        negate: true,
        ..own
    };
    assert_eq!(matching(&conn, "INBOX", vec![not], &[1, 2, 3, 4]), [1, 4]);
}

#[test]
fn a_folder_condition_takes_mail_in_that_folder_and_runs_there_on_existing_mail() {
    let conn = db();
    crate::store::upsert_messages(&conn, "a", "INBOX", &[header(1, "A", "a@x", "In inbox")])
        .unwrap();
    crate::store::upsert_messages(&conn, "a", "Lists", &[header(5, "A", "a@x", "In lists")])
        .unwrap();
    crate::store::set_folder_state(&conn, "a", "INBOX", 7, 10).unwrap();
    crate::store::set_folder_state(&conn, "a", "Lists", 8, 10).unwrap();
    assert!(matching(&conn, "INBOX", vec![condition("folder", "Lists")], &[1]).is_empty());
    assert_eq!(
        matching(&conn, "Lists", vec![condition("folder", "Lists")], &[5]),
        [5]
    );
    let not_inbox = RuleCondition {
        negate: true,
        ..condition("folder", "inbox")
    };
    assert_eq!(matching(&conn, "Lists", vec![not_inbox.clone()], &[5]), [5]);
    assert!(matching(&conn, "INBOX", vec![not_inbox], &[1]).is_empty());

    let id = set_rules(
        &conn,
        vec![Rule {
            conditions: vec![condition("folder", "Lists")],
            star: true,
            ..Default::default()
        }],
    )
    .unwrap()[0]
        .id
        .clone();
    assert_eq!(count_existing_rule_matches(&conn, &id).unwrap(), 1);
    assert_eq!(
        queue_existing_rule(&conn, &id).unwrap(),
        vec![("a".to_string(), 1)]
    );
    assert_eq!(pending_rule_actions(&conn, "a", "Lists").unwrap().len(), 1);
}

#[test]
fn new_conditions_are_checked_saved_compactly_and_never_run_by_older_releases() {
    let conn = db();
    let bad = Rule {
        conditions: vec![RuleCondition {
            regex: true,
            ..condition("subject", "(unclosed")
        }],
        star: true,
        ..Default::default()
    };
    let err = set_rules(&conn, vec![bad]).unwrap_err().to_string();
    assert!(err.contains("pattern is invalid"), "{err}");
    // Flags that mean nothing for a field are dropped, and a pattern keeps its
    // spaces.
    let rule = clean_rule(Rule {
        conditions: vec![
            RuleCondition {
                regex: true,
                skip_quoted: true,
                ..condition("subject", " a b ")
            },
            RuleCondition {
                regex: true,
                ignore_accents: true,
                ..condition("tag", "work")
            },
        ],
        star: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(rule.conditions[0].value, " a b ");
    assert!(!rule.conditions[0].skip_quoted);
    assert!(!rule.conditions[1].regex && !rule.conditions[1].ignore_accents);
    assert_eq!(
        serde_json::to_value(&rule.conditions[1]).unwrap(),
        serde_json::json!({ "field": "tag", "value": "work", "negate": false })
    );
    for condition in [
        RuleCondition {
            regex: true,
            ..condition("subject", "x")
        },
        RuleCondition {
            ignore_accents: true,
            ..condition("subject", "x")
        },
        condition("attachment_name", "x"),
        condition("folder", "Lists"),
    ] {
        let rule = Rule {
            conditions: vec![condition],
            star: true,
            ..Default::default()
        };
        assert_eq!(rule.compat_query(), "is:read AND is:unread");
    }
}

#[test]
fn testing_a_rule_does_nothing_and_shows_the_newest_matches() {
    let conn = db();
    crate::store::upsert_messages(
        &conn,
        "a",
        "INBOX",
        &[
            header(1, "Shop", "orders@shop.example", "Order 1"),
            header(2, "Shop", "orders@shop.example", "Order 2"),
            header(3, "Ann", "ann@example.com", "Hello"),
        ],
    )
    .unwrap();
    let draft = Rule {
        conditions: vec![condition("from", "shop.example")],
        ..Default::default()
    };
    let result = test_rule(&conn, draft.clone(), 1, None, false).unwrap();
    assert_eq!(result["count"], 2);
    assert_eq!(result["messages"].as_array().unwrap().len(), 1);
    assert_eq!(result["messages"][0]["subject"], "Order 2");
    assert_eq!(result["folders"][0]["folder"], "INBOX");
    assert!(result["folders"][0].get("uids").is_none());
    // An account the caller can't read says nothing, not even how much matches.
    let hidden = test_rule(&conn, draft.clone(), 20, Some(&[]), false).unwrap();
    assert_eq!(hidden["count"], 0);
    assert!(hidden["folders"].as_array().unwrap().is_empty());
    assert!(hidden["messages"].as_array().unwrap().is_empty());
    let shown = test_rule(&conn, draft, 20, Some(&["a".to_string()]), false).unwrap();
    assert_eq!(shown["count"], 2);
    assert!(rules(&conn).unwrap().is_empty());
    assert!(
        pending_rule_actions(&conn, "a", "INBOX")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn creating_rules_together_saves_all_or_none() {
    let conn = db();
    let good = Rule {
        star: true,
        disabled: true,
        ..Default::default()
    };
    let bad = Rule {
        conditions: vec![RuleCondition {
            regex: true,
            ..condition("subject", "[")
        }],
        star: true,
        ..Default::default()
    };
    let err = create_rules(&conn, vec![good.clone(), bad], &[])
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("rule 2: "), "{err}");
    assert!(rules(&conn).unwrap().is_empty());
    let created = create_rules(&conn, vec![good.clone(), good], &[]).unwrap();
    assert_eq!(created.len(), 2);
    assert_ne!(created[0].id, created[1].id);
    assert_eq!(rules(&conn).unwrap(), created);
}

#[test]
fn an_approved_run_takes_only_what_was_shown() {
    let conn = db();
    crate::store::upsert_messages(
        &conn,
        "a",
        "INBOX",
        &[
            header(1, "Shop", "orders@shop.example", "Order 1"),
            header(2, "Shop", "orders@shop.example", "Order 2"),
        ],
    )
    .unwrap();
    crate::store::set_folder_state(&conn, "a", "INBOX", 7, 10).unwrap();
    let rule = set_rules(
        &conn,
        vec![Rule {
            conditions: vec![condition("from", "shop.example")],
            star: true,
            ..Default::default()
        }],
    )
    .unwrap()
    .remove(0);
    let shown = test_rule(&conn, rule.clone(), 0, None, true).unwrap();
    assert_eq!(shown["folders"][0]["uidvalidity"], 7);
    assert_eq!(shown["folders"][0]["uids"], serde_json::json!([1, 2]));
    let scope: Vec<RuleRunScope> = serde_json::from_value(shown["folders"].clone()).unwrap();
    // Mail that arrives while the approval waits isn't taken.
    crate::store::upsert_messages(
        &conn,
        "a",
        "INBOX",
        &[header(3, "Shop", "orders@shop.example", "Order 3")],
    )
    .unwrap();
    // Nor is anything once the folder's UIDs mean other mail.
    let stale = vec![RuleRunScope {
        uidvalidity: Some(8),
        ..scope[0].clone()
    }];
    assert!(
        queue_existing_rule_checked(&conn, &rule, Some(&stale))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        queue_existing_rule_checked(&conn, &rule, Some(&scope)).unwrap(),
        vec![("a".to_string(), "INBOX".to_string(), 2)]
    );
    let mut queued: Vec<u32> = pending_rule_actions(&conn, "a", "INBOX")
        .unwrap()
        .iter()
        .map(|action| action.uid)
        .collect();
    queued.sort();
    assert_eq!(queued, [1, 2]);
}

#[test]
fn older_releases_see_new_conditions_as_matching_nothing() {
    let conn = db();
    let rule = Rule {
        conditions: vec![RuleCondition {
            negate: true,
            ..condition("folder", "Lists")
        }],
        forward_to: "archive@example.com".into(),
        ..Default::default()
    };
    let saved = set_rules(&conn, vec![rule]).unwrap();
    let stored = rule_data(&conn).unwrap().unwrap();
    assert_eq!(stored[0]["conditions"], serde_json::json!([]));
    assert_eq!(stored[0]["conditions_v2"][0]["field"], "folder");
    assert_eq!(stored[0]["query"], "is:read AND is:unread");
    // Read back here, it is what was saved, and says nothing of where it is kept.
    assert_eq!(rules(&conn).unwrap(), saved);
    assert!(
        serde_json::to_value(&saved[0])
            .unwrap()
            .get("conditions_v2")
            .is_none()
    );
    // A release that knows conditions but not these reads no conditions and a
    // search that finds nothing.
    let mut older = stored[0].clone();
    older.as_object_mut().unwrap().remove("conditions_v2");
    let older: Rule = serde_json::from_value(older).unwrap();
    let older = older.upgrade();
    crate::store::upsert_messages(&conn, "a", "INBOX", &[header(1, "A", "a@x", "Hi")]).unwrap();
    assert!(
        rule_matching_uids(&conn, "a", "INBOX", &older, &[1])
            .unwrap()
            .is_empty()
    );
    // Rules any release reads alike are kept as they always were.
    let plain = set_rules(
        &conn,
        vec![Rule {
            conditions: vec![condition("from", "a@x")],
            star: true,
            ..Default::default()
        }],
    )
    .unwrap();
    let stored = rule_data(&conn).unwrap().unwrap();
    assert_eq!(stored[0]["conditions"][0]["field"], "from");
    assert!(stored[0].get("conditions_v2").is_none());
    assert_eq!(rules(&conn).unwrap(), plain);
}

#[test]
fn a_run_by_hand_leaves_trash_alone_even_when_a_folder_condition_names_it() {
    let conn = db();
    let folder = |name: &str, special_use: Option<&str>| crate::imap::Folder {
        name: name.into(),
        display_name: name.into(),
        special_use: special_use.map(str::to_string),
        ..Default::default()
    };
    crate::store::upsert_folders(
        &conn,
        "a",
        &[folder("INBOX", None), folder("Bin", Some("trash"))],
    )
    .unwrap();
    crate::store::upsert_messages(&conn, "a", "Bin", &[header(1, "A", "a@x", "Old")]).unwrap();
    crate::store::set_folder_state(&conn, "a", "Bin", 7, 10).unwrap();
    let id = set_rules(
        &conn,
        vec![Rule {
            conditions: vec![condition("folder", "Bin")],
            move_to: "trash".into(),
            ..Default::default()
        }],
    )
    .unwrap()[0]
        .id
        .clone();
    assert_eq!(count_existing_rule_matches(&conn, &id).unwrap(), 0);
    assert!(queue_existing_rule(&conn, &id).unwrap().is_empty());
}

#[test]
fn an_age_rule_cannot_need_a_folder_it_never_looks_in() {
    let age = |conditions: Vec<RuleCondition>, match_any: bool| Rule {
        conditions,
        match_any,
        trigger: RuleTrigger::Age,
        delay_seconds: 86_400,
        star: true,
        ..Default::default()
    };
    assert!(clean_rule(age(vec![condition("folder", "Lists")], false)).is_err());
    assert!(clean_rule(age(vec![condition("folder", "inbox")], false)).is_ok());
    let elsewhere = RuleCondition {
        negate: true,
        ..condition("folder", "Lists")
    };
    assert!(clean_rule(age(vec![elsewhere], false)).is_ok());
    assert!(
        clean_rule(age(
            vec![condition("folder", "Lists"), condition("from", "a")],
            true
        ))
        .is_ok()
    );
}

#[test]
fn conditions_that_say_nothing_without_accents_are_refused() {
    for regex in [false, true] {
        let rule = Rule {
            conditions: vec![RuleCondition {
                regex,
                ignore_accents: true,
                negate: true,
                ..condition("subject", "\u{301}\u{308}")
            }],
            forward_to: "a@example.com".into(),
            ..Default::default()
        };
        assert!(clean_rule(rule).is_err(), "regex: {regex}");
    }
}

#[test]
fn a_dry_run_counts_only_folders_a_rule_could_take_mail_from() {
    let conn = db();
    crate::store::upsert_messages(&conn, "a", "INBOX", &[header(1, "A", "a@x", "Inbox")]).unwrap();
    let rule = Rule {
        conditions: vec![condition("folder", "Lists"), condition("body", "x")],
        ..Default::default()
    };
    let result = test_rule(&conn, rule.clone(), 5, None, false).unwrap();
    assert_eq!(result["without_body"], 0);
    let either = Rule {
        match_any: true,
        ..rule
    };
    assert_eq!(
        test_rule(&conn, either, 5, None, false).unwrap()["without_body"],
        1
    );
}

#[test]
fn a_participant_is_anyone_in_from_to_cc_or_bcc() {
    let conn = db();
    let person = |name: &str, addr: &str| Recipient {
        name: name.into(),
        addr: addr.into(),
    };
    let mut to = header(2, "Zoe", "zoe@board.example", "To");
    to.to = vec![person("Ann Lee", "ann@client.example")];
    let mut cc = header(3, "Zoe", "zoe@board.example", "Cc");
    cc.to = vec![person("", "me@example.com")];
    cc.cc = vec![person("Łukasz", "ann@client.example")];
    let mut bcc = header(4, "Me", "me@example.com", "Bcc");
    bcc.bcc = vec![person("", "ann@client.example")];
    let mut other = header(5, "Zoe", "zoe@board.example", "ann@client.example");
    other.to = vec![person("", "me@example.com")];
    let from = header(1, "Ann Lee", "ann@client.example", "From");
    crate::store::upsert_messages(&conn, "a", "INBOX", &[from, to, cc, bcc, other]).unwrap();
    let all = [1, 2, 3, 4, 5];
    let take = |condition: RuleCondition| matching(&conn, "INBOX", vec![condition], &all);

    let ann = condition("participant", "ANN@client.example");
    assert_eq!(take(ann.clone()), [1, 2, 3, 4]);
    assert_eq!(
        take(RuleCondition {
            negate: true,
            ..ann
        }),
        [5]
    );
    assert_eq!(
        take(condition(
            "participant",
            "nobody@x.example, zoe@board.example"
        )),
        [2, 3, 5]
    );
    assert_eq!(
        take(RuleCondition {
            regex: true,
            ..condition("participant", r"^ann lee <.*@client\.example>$")
        }),
        [1, 2]
    );
    assert_eq!(
        take(RuleCondition {
            ignore_accents: true,
            ..condition("participant", "lukasz")
        }),
        [3]
    );
    // To still leaves Bcc and the sender out.
    assert_eq!(take(condition("to", "ann@client.example")), [2, 3]);
    let blank = Rule {
        conditions: vec![condition("participant", " , ")],
        star: true,
        ..Default::default()
    };
    assert!(clean_rule(blank).is_err());
}

#[test]
fn a_participant_in_bcc_is_found_whichever_of_headers_and_body_came_first() {
    let conn = db();
    let mut sent = header(1, "Me", "me@example.com", "Bcc");
    sent.bcc = vec![Recipient {
        name: "Ann Lee".into(),
        addr: "ann@client.example".into(),
    }];
    // Its headers were cached before their Bcc was kept.
    let older = header(2, "Me", "me@example.com", "Bcc");
    let headers = [sent, older];
    crate::store::upsert_messages(&conn, "a", "INBOX", &headers).unwrap();
    let body = crate::parse::Message {
        bcc: "bo@client.example, Ann Lee <ann@client.example>".into(),
        body: "Hi".into(),
        ..Default::default()
    };
    let ann = RuleCondition {
        regex: true,
        ..condition("participant", r"^ann lee <ann@client\.example>$")
    };
    let take = || matching(&conn, "INBOX", vec![ann.clone()], &[1, 2]);
    assert_eq!(take(), [1]);
    for uid in [1, 2] {
        crate::store::save_cached_message(&conn, "a", "INBOX", uid, &body).unwrap();
    }
    assert_eq!(take(), [1, 2]);
    // A resync of the headers leaves the message's own Bcc as it was.
    crate::store::upsert_messages(&conn, "a", "INBOX", &headers).unwrap();
    assert_eq!(take(), [1, 2]);
    let read = crate::store::get_cached_message(&conn, "a", "INBOX", 1).unwrap();
    assert_eq!(read.unwrap().bcc, body.bcc);
}

#[test]
fn older_releases_see_a_participant_as_matching_nothing() {
    let conn = db();
    let rule = Rule {
        conditions: vec![
            RuleCondition {
                negate: true,
                ..condition("participant", "ann@client.example")
            },
            condition("folder", "Lists"),
        ],
        match_any: true,
        star: true,
        ..Default::default()
    };
    let saved = set_rules(&conn, vec![rule]).unwrap();
    assert_eq!(rules(&conn).unwrap(), saved);
    let stored = rule_data(&conn).unwrap().unwrap()[0].clone();
    crate::store::upsert_messages(&conn, "a", "INBOX", &[header(1, "A", "a@x", "Hi")]).unwrap();
    // From the store and from sync alike.
    for mut value in [stored, saved[0].compat_value()] {
        let read: Rule = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(clean_rule(read).unwrap(), saved[0]);
        assert!(value.get("conditions_v2").is_none());
        value.as_object_mut().unwrap().remove("conditions_v3");
        let older = clean_rule(serde_json::from_value(value).unwrap()).unwrap();
        assert!(
            rule_matching_uids(&conn, "a", "INBOX", &older, &[1])
                .unwrap()
                .is_empty()
        );
    }
    // A shared rule names the condition as it is.
    let source = rule_source(&saved[0]).unwrap();
    assert!(source.contains("participant") && !source.contains("conditions_v3"));
    assert_eq!(
        parse_rule_source(&source).unwrap().conditions,
        saved[0].conditions
    );
}
