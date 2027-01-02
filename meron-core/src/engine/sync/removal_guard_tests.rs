use super::*;

struct TestHost;

impl EngineHost for TestHost {
    fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
        store::open_at(":memory:")
    }
    fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut imap::Creds) {}
    fn store_secret(
        &self,
        _: &rusqlite::Connection,
        _: &str,
        _: &crate::secrets::Secrets,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

async fn metadata_test_server(
    total: u32,
    poison_uids: Vec<u32>,
) -> (
    Arc<Engine>,
    tokio::task::JoinHandle<()>,
    Arc<std::sync::atomic::AtomicUsize>,
) {
    metadata_test_server_with_stall(total, poison_uids, None).await
}

async fn metadata_test_server_with_stall(
    total: u32,
    poison_uids: Vec<u32>,
    stalled_uid: Option<u32>,
) -> (
    Arc<Engine>,
    tokio::task::JoinHandle<()>,
    Arc<std::sync::atomic::AtomicUsize>,
) {
    metadata_test_server_with(total, poison_uids, stalled_uid, false, &[]).await
}

/// The test server; with `structure_only`, the poison UIDs' FETCH is
/// unparseable only when it asks for BODYSTRUCTURE, as a server that
/// sends NIL for a part's encoding. Commands starting with one of
/// `stale_searches` find only UID 1.
async fn metadata_test_server_with(
    total: u32,
    poison_uids: Vec<u32>,
    stalled_uid: Option<u32>,
    structure_only: bool,
    stale_searches: &'static [&'static str],
) -> (
    Arc<Engine>,
    tokio::task::JoinHandle<()>,
    Arc<std::sync::atomic::AtomicUsize>,
) {
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let commands_after_poison = Arc::new(AtomicUsize::new(0));
    let server_counter = commands_after_poison.clone();
    let server = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let counter = server_counter.clone();
            let poison_uids = poison_uids.clone();
            tokio::spawn(async move {
                let (reader, mut writer) = socket.into_split();
                writer.write_all(b"* OK IMAP4rev1 ready\r\n").await.unwrap();
                let mut lines = tokio::io::BufReader::new(reader).lines();
                let mut poisoned = false;
                while let Ok(Some(line)) = lines.next_line().await {
                    if poisoned {
                        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                    let (tag, command) = line.split_once(' ').unwrap();
                    let mut reply = if command.starts_with("SELECT") {
                        format!(
                            "* {total} EXISTS\r\n* OK [UIDVALIDITY 42] valid\r\n* OK [UIDNEXT {}] next\r\n",
                            total + 1
                        )
                    } else if command.starts_with("CAPABILITY") {
                        "* CAPABILITY IMAP4rev1\r\n".to_string()
                    } else if command.starts_with("UID SEARCH") {
                        if command.contains("UNSEEN") {
                            "* SEARCH\r\n".to_string()
                        } else if stale_searches
                            .iter()
                            .any(|stale| command.starts_with(stale))
                        {
                            "* SEARCH 1\r\n".to_string()
                        } else {
                            format!(
                                "* SEARCH {}\r\n",
                                (1..=total)
                                    .map(|uid| uid.to_string())
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            )
                        }
                    } else if command.starts_with("UID FETCH") {
                        let set = command.split_whitespace().nth(2).unwrap();
                        let mut uids = Vec::new();
                        for segment in set.split(',') {
                            if let Some((lo, hi)) = segment.split_once(':') {
                                uids.extend(
                                    lo.parse::<u32>().unwrap()..=hi.parse::<u32>().unwrap(),
                                );
                            } else {
                                uids.push(segment.parse::<u32>().unwrap());
                            }
                        }
                        let poisoning = !structure_only || command.contains("BODYSTRUCTURE");
                        if let Some(uid) = uids
                            .iter()
                            .find(|uid| poisoning && poison_uids.contains(uid))
                        {
                            poisoned = true;
                            format!(
                                "* {uid} FETCH (UID {uid} BODYSTRUCTURE (\"APPLICATION\" \"café\" NIL NIL NIL \"7BIT\" 1))\r\n"
                            )
                        } else if stalled_uid.is_some_and(|uid| uids.contains(&uid)) {
                            // Hold a partial FETCH open until cancellation drops
                            // the connection. No later command may reuse it.
                            writer.write_all(b"* 1 FETCH (UID 1 ").await.unwrap();
                            if let Ok(Some(_)) = lines.next_line().await {
                                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            }
                            break;
                        } else {
                            uids.iter().map(|uid| {
                                    if *uid == 2 && command.contains("BODYSTRUCTURE") { format!("* 2 FETCH (UID 2 FLAGS (\\Seen) BODYSTRUCTURE (\"APPLICATION\" \"PDF\" (\"NAME\" \"older.pdf\") NIL NIL \"BASE64\" 4))\r\n") }
                                    else { format!("* {uid} FETCH (UID {uid} FLAGS (\\Seen) INTERNALDATE \"01-Jan-2026 00:00:00 +0000\")\r\n") }
                                }).collect()
                        }
                    } else if command.starts_with("FETCH")
                        && structure_only
                        && poison_uids.contains(&total)
                        && command.contains("BODYSTRUCTURE")
                    {
                        poisoned = true;
                        format!(
                            "* {total} FETCH (UID {total} BODYSTRUCTURE (\"APPLICATION\" \"café\" NIL NIL NIL \"7BIT\" 1))\r\n"
                        )
                    } else if command.starts_with("FETCH") {
                        format!(
                            "* {total} FETCH (UID {total} FLAGS (\\Seen) BODYSTRUCTURE (\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 4 1))\r\n"
                        )
                    } else {
                        String::new()
                    };
                    reply.push_str(&format!("{tag} OK done\r\n"));
                    if writer.write_all(reply.as_bytes()).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let engine = Arc::new(Engine::new(Box::new(TestHost)).unwrap());
    let mut creds = {
        let db = engine.db.lock().unwrap();
        let config = serde_json::json!({"host":"127.0.0.1", "port":port, "tls":false, "user":"u", "proxy":{"mode":"direct"}}).to_string();
        db.execute(
            "INSERT INTO accounts(id, config) VALUES('acct', ?1)",
            [&config],
        )
        .unwrap();
        store::set_folder_state(&db, "acct", "INBOX", 42, total + 1).unwrap();
        let headers: Vec<_> = (1..=total)
            .map(|uid| imap::MessageHeader {
                uid,
                date: uid as i64,
                seen: true,
                files: (uid == total).then(Vec::new),
                ..Default::default()
            })
            .collect();
        store::upsert_messages(&db, "acct", "INBOX", &headers).unwrap();
        store::load_account(&db, "acct").unwrap().unwrap()
    };
    creds.password = "p".into();
    engine.accounts.lock().await.insert("acct".into(), creds);
    (engine, server, commands_after_poison)
}

#[test]
fn a_flag_changed_here_during_the_fetch_keeps_its_stored_value() {
    let engine = Engine::new(Box::new(TestHost)).unwrap();
    let db = engine.db.lock().unwrap();
    let header = |uid, seen, starred| imap::MessageHeader {
        uid,
        date: uid as i64,
        seen,
        starred,
        ..Default::default()
    };
    // Marked read and starred here; the fetch read the server before that.
    store::upsert_messages(
        &db,
        "acct",
        "INBOX",
        &[header(1, true, true), header(2, false, false)],
    )
    .unwrap();
    let fetched = [
        header(1, false, false),
        header(2, true, true),
        header(3, false, false),
    ];

    let unchanged = with_stored_flags(&db, "acct", "INBOX", &fetched, &Default::default()).unwrap();
    assert!(matches!(unchanged, std::borrow::Cow::Borrowed(_)));

    let kept = with_stored_flags(
        &db,
        "acct",
        "INBOX",
        &fetched,
        &std::collections::HashSet::from([1, 3]),
    )
    .unwrap();
    let flags: Vec<_> = kept.iter().map(|m| (m.uid, m.seen, m.starred)).collect();
    // 1 keeps what is stored, 2 was not changed here, 3 is not cached yet.
    assert_eq!(
        flags,
        vec![(1, true, true), (2, true, true), (3, false, false)]
    );
}

/// UID 4 poisons every FETCH containing it, UID 3 omits BODYSTRUCTURE,
/// and UID 2 carries a file. Catch-up must reach UID 2 on the next sync.
#[tokio::test]
async fn catchup_discards_poison_sessions_advances_and_preserves_sync_count() {
    use std::sync::atomic::Ordering;
    let (engine, server, commands_after_poison) = metadata_test_server(5, vec![4]).await;
    for expected_missing in [vec![2, 1], vec![]] {
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            sync_messages(&engine, "acct", "INBOX", 2),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result.count, 1);
        assert_eq!(result.messages.len(), 1);
        let db = engine.db.lock().unwrap();
        assert_eq!(
            store::missing_attachment_metadata_uids(&db, "acct", "INBOX", 10).unwrap(),
            expected_missing
        );
        let count: i64 = db
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 5, "pruning must retain all live cached rows");
    }
    assert_eq!(commands_after_poison.load(Ordering::SeqCst), 0);
    assert_eq!(
        store::get_recent_page(
            &engine.db.lock().unwrap(),
            "acct",
            "INBOX",
            50,
            None,
            store::RecentFilter {
                unread_only: false,
                attachments_only: true
            }
        )
        .unwrap()
        .0[0]
            .uid,
        2
    );
    server.abort();
}

/// A window holding a message whose body structure alone can't be parsed
/// lists whole, read without structures, at the cost of one fetch.
#[tokio::test]
async fn a_window_with_an_unparseable_body_structure_still_lists() {
    let (engine, server, _) = metadata_test_server_with(5, vec![5], None, true, &[]).await;
    let batch = tokio::time::timeout(
        Duration::from_secs(10),
        recover_recent_batch(&engine, "acct", "INBOX", 5),
    )
    .await
    .unwrap()
    .unwrap();
    let mut uids: Vec<_> = batch.messages.iter().map(|m| m.uid).collect();
    uids.sort_unstable();
    assert_eq!(uids, vec![1, 2, 3, 4, 5]);
    assert!(batch.messages.iter().all(|m| m.files.is_none()));
    server.abort();
}

/// A window read without structures leaves its messages' files to the
/// catch-up rather than marking them attempted: UID 2's file is found in
/// the same sync.
#[tokio::test]
async fn a_window_read_without_structures_leaves_files_to_the_catchup() {
    let (engine, server, _) = metadata_test_server_with(5, vec![5], None, true, &[]).await;
    tokio::time::timeout(
        Duration::from_secs(10),
        sync_messages(&engine, "acct", "INBOX", 5),
    )
    .await
    .unwrap()
    .unwrap();
    let db = engine.db.lock().unwrap();
    let (with_files, _) = store::get_recent_page(
        &db,
        "acct",
        "INBOX",
        50,
        None,
        store::RecentFilter {
            unread_only: false,
            attachments_only: true,
        },
    )
    .unwrap();
    assert_eq!(
        with_files.iter().map(|m| m.uid).collect::<Vec<_>>(),
        vec![2]
    );
    drop(db);
    server.abort();
}

/// Isolating it (the attachment catch-up), the message is read without
/// its structure and its neighbours with theirs.
#[tokio::test]
async fn an_isolated_unparseable_body_structure_is_read_without_it() {
    let (engine, server, _) = metadata_test_server_with(5, vec![5], None, true, &[]).await;
    let (headers, skipped) = tokio::time::timeout(
        Duration::from_secs(10),
        fetch_headers_isolating_unparseable(&engine, "acct", "INBOX", vec![1, 2, 3, 4, 5]),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(skipped.is_empty());
    let read = |uid| headers.iter().find(|m| m.uid == uid).unwrap();
    assert!(read(5).files.is_none(), "read without its structure");
    assert!(
        read(2)
            .files
            .as_ref()
            .is_some_and(|files| !files.is_empty())
    );
    server.abort();
}

#[tokio::test]
async fn catchup_leaves_unread_chunks_eligible_at_isolation_limit() {
    let (engine, server, commands_after_poison) =
        metadata_test_server(51, (26..=50).collect()).await;
    let sync = || {
        tokio::time::timeout(
            Duration::from_secs(15),
            sync_messages(&engine, "acct", "INBOX", 50),
        )
    };
    assert_eq!(sync().await.unwrap().unwrap().count, 1);
    let missing =
        store::missing_attachment_metadata_uids(&engine.db.lock().unwrap(), "acct", "INBOX", 100)
            .unwrap();
    assert!(
        missing.contains(&1),
        "healthy UID in an unread chunk must stay eligible"
    );
    assert!(
        missing.len() < 50,
        "isolated poison UIDs should advance progress"
    );
    // Further bounded syncs finish the poison range and reach the healthy file.
    for _ in 0..5 {
        if store::missing_attachment_metadata_uids(&engine.db.lock().unwrap(), "acct", "INBOX", 100)
            .unwrap()
            .is_empty()
        {
            break;
        }
        sync().await.unwrap().unwrap();
    }
    let db = engine.db.lock().unwrap();
    assert!(
        store::missing_attachment_metadata_uids(&db, "acct", "INBOX", 100)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store::get_recent_page(
            &db,
            "acct",
            "INBOX",
            50,
            None,
            store::RecentFilter {
                unread_only: false,
                attachments_only: true
            }
        )
        .unwrap()
        .0[0]
            .uid,
        2
    );
    assert_eq!(
        commands_after_poison.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    server.abort();
}

/// The server gained UIDs 51 to 250 since the last sync, and a rule stars
/// all mail.
fn burst_of_200(engine: &Engine) {
    let db = engine.db.lock().unwrap();
    db.execute("DELETE FROM messages WHERE uid > 50", [])
        .unwrap();
    db.execute("DELETE FROM observed_mail_identities", [])
        .unwrap();
    store::set_folder_state(&db, "acct", "INBOX", 42, 51).unwrap();
    store::set_rules(
        &db,
        vec![store::Rule {
            id: "all".into(),
            star: true,
            ..Default::default()
        }],
    )
    .unwrap();
}

/// UIDs the rule took on, and the stored UIDNEXT.
fn ruled(engine: &Engine) -> (Vec<u32>, u32) {
    let db = engine.db.lock().unwrap();
    let mut stmt = db
        .prepare(
            "SELECT m.uid FROM messages m JOIN rule_events e ON e.message = m.id
                 WHERE e.arrived_at IS NOT NULL ORDER BY m.uid",
        )
        .unwrap();
    let uids = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let state = store::get_folder_state(&db, "acct", "INBOX").unwrap();
    (uids, state.unwrap().1)
}

/// More mail than the window holds arrived since the last sync: rules run
/// on all of it, once.
#[tokio::test]
async fn rules_run_on_arrivals_the_window_stopped_short_of() {
    let (engine, server, _) = metadata_test_server(250, vec![]).await;
    burst_of_200(&engine);
    sync_messages(&engine, "acct", "INBOX", 1).await.unwrap();
    assert_eq!(ruled(&engine), ((51..=250).collect(), 251));
    let logged: i64 = engine
        .db
        .lock()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM rule_log", [], |row| row.get(0))
        .unwrap();
    assert_eq!(logged, 200);
    server.abort();
}

/// The listing of the whole folder has none of the new mail in the window:
/// the arrivals are asked for on their own, and not pruned against it.
#[tokio::test]
async fn a_stale_listing_does_not_hide_missed_arrivals() {
    let (engine, server, _) =
        metadata_test_server_with(250, vec![], None, false, &["UID SEARCH ALL"]).await;
    burst_of_200(&engine);
    sync_messages(&engine, "acct", "INBOX", 1).await.unwrap();
    assert_eq!(ruled(&engine), ((51..=250).collect(), 251));
    server.abort();
}

/// With no listing at all, UIDNEXT stays for the next sync to look again.
#[tokio::test]
async fn arrivals_that_cannot_be_listed_are_left_to_the_next_sync() {
    let stale = &["UID SEARCH ALL", "UID SEARCH UID"];
    let (engine, server, _) = metadata_test_server_with(250, vec![], None, false, stale).await;
    burst_of_200(&engine);
    sync_messages(&engine, "acct", "INBOX", 1).await.unwrap();
    assert_eq!(ruled(&engine), (vec![250], 51));
    server.abort();
}

/// Another sync stores newer mail while this one is still catching up: it
/// is neither pruned nor taken for unread.
#[tokio::test]
async fn mail_an_overlapping_sync_stored_survives_a_slow_catchup() {
    let (engine, server, _) = metadata_test_server_with_stall(250, vec![], Some(200)).await;
    burst_of_200(&engine);
    let slow = sync_messages_with_policy(
        &engine,
        "acct",
        "INBOX",
        1,
        false,
        Duration::from_millis(150),
        Duration::from_secs(2),
    );
    let other = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let db = engine.db.lock().unwrap();
        store::upsert_messages(
            &db,
            "acct",
            "INBOX",
            &[imap::MessageHeader {
                uid: 251,
                ..Default::default()
            }],
        )
        .unwrap();
        store::set_folder_state(&db, "acct", "INBOX", 42, 252).unwrap();
    };
    let (synced, ()) = tokio::join!(slow, other);
    synced.unwrap();
    let db = engine.db.lock().unwrap();
    let kept: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE uid = 251)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(kept);
    assert_eq!(
        store::get_folder_state(&db, "acct", "INBOX").unwrap(),
        Some((42, 252))
    );
    drop(db);
    server.abort();
}

/// With no listing either, but a window that has all there is to have,
/// nothing was missed and the sync moves on.
#[tokio::test]
async fn a_window_covering_all_arrivals_needs_no_listing() {
    let stale = &["UID SEARCH ALL", "UID SEARCH UID"];
    let (engine, server, _) = metadata_test_server_with(51, vec![], None, false, stale).await;
    burst_of_200(&engine);
    sync_messages(&engine, "acct", "INBOX", 1).await.unwrap();
    assert_eq!(ruled(&engine), (vec![51], 52));
    server.abort();
}

/// A sync that can't read all of it stores what it did read, and the next
/// one continues from there.
#[tokio::test]
async fn arrivals_a_sync_ran_out_of_time_for_are_left_to_the_next() {
    // UID 200 stalls the page it is in. Pages start small again each sync,
    // so the second gets further than the first.
    let (engine, server, _) = metadata_test_server_with_stall(250, vec![], Some(200)).await;
    burst_of_200(&engine);
    for next in [121, 191] {
        sync_messages_with_policy(
            &engine,
            "acct",
            "INBOX",
            1,
            false,
            Duration::from_millis(150),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
        assert_eq!(
            ruled(&engine),
            ((51..next).chain([250]).collect(), next),
            "the window is stored, UIDNEXT waits below the rest"
        );
    }
    server.abort();
}

#[tokio::test]
async fn catchup_timeout_preserves_main_sync_and_completed_progress() {
    let (engine, server, commands_after_failure) =
        metadata_test_server_with_stall(5, vec![4], Some(1)).await;
    // The poison UID is isolated and UID 3 completes before the healthy
    // [1,2] chunk stalls. Both completed rows must survive the deadline.
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        sync_messages_with_policy(
            &engine,
            "acct",
            "INBOX",
            4,
            true,
            Duration::from_secs(2),
            MISSED_ARRIVALS_BUDGET,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(result.count, 1);
    assert_eq!(
        store::missing_attachment_metadata_uids(&engine.db.lock().unwrap(), "acct", "INBOX", 10)
            .unwrap(),
        vec![2, 1]
    );
    for _ in 0..2 {
        {
            let db = engine.db.lock().unwrap();
            db.execute("DELETE FROM messages WHERE uid = 5", [])
                .unwrap();
            store::set_folder_state(&db, "acct", "INBOX", 42, 5).unwrap();
        }
        // Repeated catch-up timeouts must not hold new mail or sync state
        // hostage, nor mark cancelled UIDs as attempted.
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            sync_messages_with_policy(
                &engine,
                "acct",
                "INBOX",
                4,
                true,
                Duration::from_millis(150),
                MISSED_ARRIVALS_BUDGET,
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result.count, 1);
        let db = engine.db.lock().unwrap();
        assert_eq!(
            store::get_folder_state(&db, "acct", "INBOX").unwrap(),
            Some((42, 6))
        );
        let seen: bool = db
            .query_row("SELECT seen FROM messages WHERE uid = 5", [], |r| r.get(0))
            .unwrap();
        assert!(
            seen,
            "new recent headers must be persisted despite catch-up timeout"
        );
        assert_eq!(
            store::missing_attachment_metadata_uids(&db, "acct", "INBOX", 10).unwrap(),
            vec![2, 1]
        );
    }
    assert_eq!(
        commands_after_failure.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    server.abort();
}

#[tokio::test]
async fn post_write_refresh_skips_a_failed_guard_registration() {
    let engine = Arc::new(Engine::new(Box::new(TestHost)).unwrap());
    // Force the registration INSERT to fail before any network request.
    engine
        .db
        .lock()
        .unwrap()
        .execute_batch("CREATE TEMP TABLE active_message_syncs (invalid_column INTEGER);")
        .unwrap();
    assert!(
        refresh_written_folder(&engine, "acct", "Drafts", 20)
            .await
            .is_none()
    );
}

#[tokio::test]
async fn cancelling_a_snapshot_releases_its_removal_markers() {
    let engine = Arc::new(Engine::new(Box::new(TestHost)).unwrap());
    let worker_engine = engine.clone();
    let (ready, started) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let _guard = MessageSyncGuard::begin(&worker_engine).unwrap();
        ready.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    started.await.unwrap();
    {
        let db = engine.db.lock().unwrap();
        store::delete_messages_by_uid(&db, "acct", "INBOX", &[7]).unwrap();
        let count: i64 = db
            .query_row("SELECT count(*) FROM removed_message_uids", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 1);
    }
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let db = engine.db.lock().unwrap();
    let count: i64 = db
        .query_row("SELECT count(*) FROM removed_message_uids", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(count, 0);
}
