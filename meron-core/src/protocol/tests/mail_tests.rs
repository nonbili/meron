use super::*;

#[test]
fn mobile_protocol_scheduled_mail_runs_only_when_due_and_sends_once() {
    let data_dir = unique_data_dir("scheduled-send");
    let account = "sender@example.com";
    seed_mobile_account(&data_dir, account);
    let (port, seen) = crate::ffi::engine_block_on(async {
        Ok(crate::smtp::encrypted_send_tests::fake_smtp("").await)
    })
    .unwrap();
    {
        let conn = store::open_at(data_dir.join("meron.db")).unwrap();
        let mut creds = store::load_account(&conn, account).unwrap().unwrap();
        creds.smtp_host = "127.0.0.1".into();
        creds.smtp_port = port;
        creds.smtp_tls = false;
        creds.host = "127.0.0.1".into();
        creds.port = 0;
        creds.proxy = crate::proxy::ProxyChoice::Direct;
        store::save_account_config(&conn, account, &creds).unwrap();
    }
    let invoke = |method: &str, params: Value| {
        let result = invoke_mobile_protocol_json(
            &json!({ "id": 1, "method": method, "params": params }).to_string(),
            data_dir.to_str(),
        );
        assert!(result.get("error").is_none(), "{method}: {result}");
        result["result"].clone()
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    invoke(
        "scheduled.create",
        json!({
            "id": "example-queue-item",
            "account_id": account,
            "to": "recipient@example.com",
            "subject": "Scheduled message",
            "body": "A message for the test mailbox",
            "send_at": now + 3600,
        }),
    );
    let run = || invoke("scheduled.run", json!({ "accounts": [account] }));
    assert_eq!(run()["next_at"], now + 3600);
    assert!(seen.lock().unwrap().delivered.is_empty());
    let id = json!({ "id": "example-queue-item" });
    assert_eq!(
        invoke("scheduled.read", id.clone())["body"],
        "A message for the test mailbox"
    );
    invoke("scheduled.sendNow", id);
    assert_eq!(
        invoke("scheduled.next", json!({}))["due_accounts"],
        json!([account])
    );
    assert!(invoke("scheduled.run", json!({ "accounts": [] }))["next_at"].is_number());
    let first = run();
    assert!(first["next_at"].is_null());
    assert_eq!(first["sent"][0]["to"], "recipient@example.com");
    assert_eq!(first["sent"][0]["subject"], "Scheduled message");
    let second = run();
    assert!(second["next_at"].is_null());
    assert_eq!(second["sent"], json!([]));
    // No IMAP server here, so the copy can't reach Sent: the message stays,
    // flagged, rather than leaving no trace of having gone out.
    let items = invoke("scheduled.list", json!({}))["items"].clone();
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["status"], "unsaved");
    assert_eq!(invoke("scheduled.next", json!({}))["needs_attention"], true);
    invoke("scheduled.dismiss", json!({ "id": "example-queue-item" }));
    assert_eq!(invoke("scheduled.list", json!({}))["items"], json!([]));
    assert_eq!(
        seen.lock().unwrap().delivered.as_slice(),
        &[[String::from("recipient@example.com")]]
    );
    std::fs::remove_dir_all(data_dir).unwrap();
}

#[test]
fn mobile_protocol_send_requires_usable_account_secret() {
    let data_dir = unique_data_dir("send-needs-secret");
    seed_mobile_account(&data_dir, "me@example.com");

    let value = invoke_mobile_protocol_json(
        r#"{"id":83,"method":"mail.send","params":{"account_id":"me@example.com","to":"you@example.com","subject":"Hi","body":"Hello"}}"#,
        Some(data_dir.to_str().unwrap()),
    );

    assert_eq!(value["id"], 83);
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("account needs reconnect")
    );
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mobile_protocol_sync_requires_usable_account_secret() {
    let data_dir = unique_data_dir("sync-needs-secret");
    seed_mobile_account(&data_dir, "me@example.com");

    let value = invoke_mobile_protocol_json(
        r#"{"id":84,"method":"mail.sync","params":{"account_id":"me@example.com","folder_id":"inbox","limit":10}}"#,
        Some(data_dir.to_str().unwrap()),
    );

    assert_eq!(value["id"], 84);
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("account needs reconnect")
    );

    let desktop_name = invoke_mobile_protocol_json(
        r#"{"id":85,"method":"messages.sync","params":{"account":"me@example.com","folder":"INBOX","limit":10}}"#,
        Some(data_dir.to_str().unwrap()),
    );
    assert_eq!(desktop_name["id"], 85);
    assert!(
        desktop_name["error"]["message"]
            .as_str()
            .unwrap()
            .contains("account needs reconnect")
    );

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn new_messages_detail_offers_a_code_only_when_detection_is_on() {
    let data_dir = unique_data_dir("new-messages-code");
    seed_mobile_account(&data_dir, "me@example.com");
    let conn = store::open_at(data_dir.join("meron.db")).unwrap();
    store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
    let header = MessageHeader {
        uid: 7,
        subject: "482913 is your Acme verification code".to_string(),
        from_addr: "no-reply@acme.example".to_string(),
        date: 300,
        thread_key: "code".to_string(),
        ..Default::default()
    };
    store::upsert_messages(&conn, "me@example.com", "INBOX", &[header.clone()]).unwrap();
    let detail = |conn: &rusqlite::Connection| {
        crate::mail_model::new_messages_detail(
            conn,
            "me@example.com",
            "me@example.com",
            "INBOX",
            false,
            std::slice::from_ref(&header),
        )
        .unwrap()
    };

    // Off until the user switches it on.
    let off = detail(&conn);
    assert!(off["code"].is_null());
    assert!(off["messages"][0]["code"].is_null());

    store::setting_set(&conn, crate::verification_code::SETTING_KEY, &json!(true)).unwrap();
    let on = detail(&conn);
    assert_eq!(on["code"], "482913");
    assert_eq!(on["messages"][0]["code"], "482913");

    drop(conn);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn new_mail_in_a_muted_conversation_is_left_out_of_what_notifies() {
    let data_dir = unique_data_dir("new-messages-muted");
    seed_mobile_account(&data_dir, "me@example.com");
    let conn = store::open_at(data_dir.join("meron.db")).unwrap();
    store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
    let mail = |uid, subject: &str, thread_key: &str| MessageHeader {
        uid,
        subject: subject.to_string(),
        from_addr: "ada@example.com".to_string(),
        date: 100 + i64::from(uid),
        thread_key: thread_key.to_string(),
        ..Default::default()
    };
    let noisy = mail(8, "Re: Trip", "trip@example.com");
    let other = mail(7, "Lunch", "lunch@example.com");
    let both = [noisy.clone(), other];
    store::upsert_messages(&conn, "me@example.com", "INBOX", &both).unwrap();
    let dir = data_dir.to_str().unwrap();
    let detail = |headers: &[MessageHeader]| {
        crate::ffi::mobile_new_messages_detail(dir, "me@example.com", "INBOX", headers).unwrap()
    };
    let thread_id = crate::mail_model::format_thread_id(
        "me@example.com",
        "INBOX",
        &store::card_thread_key(&noisy),
    );
    let mute = |muted: bool| {
        crate::protocol::mail::set_mobile_thread_muted(
            dir,
            &json!({ "thread_id": thread_id, "muted": muted }),
        )
        .unwrap()
    };

    mute(true);
    let mixed = detail(&both);
    assert_eq!(mixed["muted"], false);
    assert_eq!(mixed["count"], 1);
    assert_eq!(mixed["subject"], "Lunch");
    assert_eq!(mixed["messages"].as_array().unwrap().len(), 1);
    // Nothing to notify of, but still an event: clients refresh on it.
    let alone = detail(std::slice::from_ref(&noisy));
    assert_eq!(alone["muted"], true);
    assert_eq!(alone["count"], 1);

    let card = |conn: &rusqlite::Connection| {
        crate::mail_model::thread_cards_json(
            conn,
            "me@example.com",
            "INBOX",
            both.to_vec(),
            &Default::default(),
        )
        .unwrap()
    };
    let muted: Vec<bool> = card(&conn)
        .iter()
        .map(|card| card["muted"].as_bool().unwrap_or(false))
        .collect();
    assert_eq!(muted, [true, false]);

    mute(false);
    assert_eq!(detail(&both)["count"], 2);
    drop(conn);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn new_messages_detail_is_quiet_inside_quiet_hours() {
    let data_dir = unique_data_dir("new-messages-quiet");
    seed_mobile_account(&data_dir, "me@example.com");
    let conn = store::open_at(data_dir.join("meron.db")).unwrap();
    let header = MessageHeader {
        uid: 3,
        subject: "Hello".to_string(),
        from_addr: "ann@example.com".to_string(),
        date: 300,
        thread_key: "hello".to_string(),
        ..Default::default()
    };
    let detail = |conn: &rusqlite::Connection| {
        crate::mail_model::new_messages_detail(
            conn,
            "me@example.com",
            "me@example.com",
            "INBOX",
            false,
            std::slice::from_ref(&header),
        )
        .unwrap()
    };

    assert_eq!(detail(&conn)["quiet"], false);

    // A range covering every minute of the day but the one after next, so
    // the test misses only if the clock passes two minutes while it runs.
    let minute = crate::quiet_hours::local_minute_now();
    let hhmm = |m: u32| format!("{:02}:{:02}", m % (24 * 60) / 60, m % 60);
    let ranges = |enabled: bool| json!([{"enabled": enabled, "start": hhmm(minute + 3), "end": hhmm(minute + 2)}]);
    store::setting_set(&conn, crate::quiet_hours::SETTING_KEY, &ranges(true)).unwrap();
    assert_eq!(detail(&conn)["quiet"], true);

    store::setting_set(&conn, crate::quiet_hours::SETTING_KEY, &ranges(false)).unwrap();
    assert_eq!(detail(&conn)["quiet"], false);

    drop(conn);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mobile_new_messages_detail_summarizes_new_unread_inbox_mail() {
    let data_dir = unique_data_dir("new-messages-detail");
    seed_mobile_account(&data_dir, "me@example.com");
    let conn = store::open_at(data_dir.join("meron.db")).unwrap();
    store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
    let messages = vec![
        MessageHeader {
            uid: 1,
            subject: "Old".to_string(),
            from_addr: "old@example.com".to_string(),
            date: 100,
            thread_key: "old".to_string(),
            ..Default::default()
        },
        MessageHeader {
            uid: 2,
            subject: "Already read".to_string(),
            from_addr: "read@example.com".to_string(),
            date: 200,
            seen: true,
            thread_key: "read".to_string(),
            ..Default::default()
        },
        MessageHeader {
            uid: 3,
            subject: "Fresh".to_string(),
            from_name: "Aki".to_string(),
            from_addr: "aki@example.com".to_string(),
            date: 300,
            thread_key: "fresh".to_string(),
            ..Default::default()
        },
    ];
    let arrivals =
        store::classify_inbox_arrivals(&conn, "me@example.com", 2, 4, &messages).unwrap();
    store::upsert_messages(&conn, "me@example.com", "INBOX", &messages).unwrap();
    drop(conn);
    let dir = data_dir.to_str().unwrap();

    let detail =
        crate::ffi::mobile_new_messages_detail(dir, "me@example.com", "INBOX", &arrivals).unwrap();
    assert_eq!(detail["account"], "me@example.com");
    assert_eq!(detail["accountName"], "me@example.com");
    assert_eq!(detail["folder"], "inbox");
    assert_eq!(detail["count"], 1);
    assert_eq!(detail["muted"], false);
    assert_eq!(detail["from"], "Aki");
    assert_eq!(detail["subject"], "Fresh");
    // The branch-aware card key (root#grouping-subject), so a notification tap
    // opens the exact card the thread-list grouping mints.
    assert_eq!(detail["threadKey"], "fresh#Fresh");

    // One entry per arrival, so the client can post a notification per mail.
    let listed = detail["messages"].as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["uid"], 3);
    assert_eq!(listed[0]["from"], "Aki");
    assert_eq!(listed[0]["subject"], "Fresh");
    assert_eq!(listed[0]["threadKey"], "fresh#Fresh");
    // No body cached yet, so the snippet is empty rather than the event waiting.
    assert_eq!(listed[0]["preview"], "");
    assert_eq!(detail["preview"], "");

    // First sync of a mailbox (no prior uid_next) must not summarize the backlog.
    assert!(
        crate::ffi::mobile_new_unread_inbox_messages(dir, "me@example.com", 0, 4, &[]).is_none()
    );
    // No uid growth means nothing new arrived.
    assert!(
        crate::ffi::mobile_new_unread_inbox_messages(dir, "me@example.com", 4, 4, &[]).is_none()
    );

    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mobile_protocol_rejects_invalid_password_account() {
    let data_dir = unique_data_dir("invalid-account");
    let value = invoke_mobile_protocol_json(
        r#"{"id":62,"method":"account.addPassword","params":{"validate":false,"email":"missing-at","imap_host":"imap.example.com","smtp_host":"smtp.example.com","username":"me"}}"#,
        Some(data_dir.to_str().unwrap()),
    );
    assert_eq!(value["id"], 62);
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("invalid email")
    );
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mobile_protocol_message_source_reaches_the_server_only_for_mail() {
    let data_dir = unique_data_dir("message-source");
    seed_mobile_account(&data_dir, "me@example.com");
    let conn = store::open_at(data_dir.join("meron.db")).unwrap();
    store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
    drop(conn);
    let data_dir_str = data_dir.to_str().unwrap();

    // Feed items have no original message to fetch.
    let rss = invoke_mobile_protocol_json(
        r#"{"id":1,"method":"mail.messageSource","params":{"thread_id":"feed@example.com#rss#item","message_ids":["feed@example.com#rss#item#1"]}}"#,
        Some(data_dir_str),
    );
    assert!(
        rss["error"]["message"]
            .as_str()
            .unwrap()
            .contains("no original message")
    );

    // A mail message is fetched from the server, which needs the account's secret.
    let mail = invoke_mobile_protocol_json(
        r#"{"id":2,"method":"mail.messageSource","params":{"thread_id":"me@example.com#INBOX#t.dG9waWM","message_ids":["me@example.com#INBOX#t.dG9waWM#7"],"folder":"INBOX"}}"#,
        Some(data_dir_str),
    );
    assert_eq!(mail["id"], 2);
    assert!(
        mail["error"]["message"]
            .as_str()
            .unwrap()
            .contains("account needs reconnect")
    );

    let _ = std::fs::remove_dir_all(data_dir);
}
