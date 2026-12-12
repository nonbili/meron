use serde_json::{Value, json};
use std::sync::Arc;

use meron_core::engine::Engine;
use meron_core::engine::*;
use meron_core::protocol::Request;
use meron_core::{mail_model, parse, rss, store, thread_list, thread_read, unified};

use crate::sidecar::params::*;
use crate::sidecar::spawn::*;
use crate::{Writer, emit};

/// Handle mailbox and thread reads: listing, sync, thread reads, contacts.
pub(crate) async fn dispatch(
    engine: &Arc<Engine>,
    req: &Request,
    out: &Writer,
) -> anyhow::Result<Value> {
    let p = &req.params;
    match req.method.as_str() {
        "messages.unifiedRecent" => {
            let cursors = p
                .get("before_cursor")
                .and_then(Value::as_str)
                .and_then(unified::decode_cursor)
                .unwrap_or_default();
            let role = req_str(p, "folder_role").unwrap_or_else(|_| "inbox".to_string());
            let folders =
                crate::sidecar::db::run(&engine.db, "messages.unifiedRecent.folders", move |db| {
                    let mut folders = Vec::new();
                    for account in store::list_accounts(db)? {
                        if !account
                            .get("included_in_unified")
                            .and_then(Value::as_bool)
                            .unwrap_or(true)
                        {
                            continue;
                        }
                        let Some(account) = account.get("id").and_then(Value::as_str) else {
                            continue;
                        };
                        if !cursors.is_empty() && !cursors.contains_key(account) {
                            continue;
                        }
                        if let Some(folder) = store::folder_for_role(db, account, &role)? {
                            folders.push((account.to_string(), folder));
                        }
                    }
                    Ok((folders, cursors))
                })
                .await?;
            let (folders, cursors) = folders;
            let limit = u32::from(req_u16(p, "limit").unwrap_or(50));
            let mut pages = Vec::with_capacity(folders.len());
            for (account, folder) in folders {
                let from = cursors.get(&account).cloned().unwrap_or_default();
                let mut params = json!({
                    "account": account.clone(),
                    "folder": folder,
                    "query": req_str(p, "query").unwrap_or_default(),
                    "scope": req_str(p, "scope").unwrap_or_default(),
                    "filter": req_str(p, "filter").unwrap_or_default(),
                    "attachments": p.get("attachments").and_then(Value::as_bool).unwrap_or(false),
                    "limit": from.fetch_limit(limit),
                    "refresh": p.get("refresh").and_then(Value::as_bool).unwrap_or(true),
                    "group": true,
                });
                if let Some(cursor) = &from.cursor {
                    params["before_cursor"] = Value::String(cursor.clone());
                }
                let request = Request {
                    id: req.id,
                    method: "messages.recent".to_string(),
                    params,
                };
                let result = Box::pin(dispatch(engine, &request, out))
                    .await
                    .map_err(|err| format!("{err:#}"));
                pages.push(unified::AccountPage {
                    account_id: account,
                    from,
                    result,
                });
            }
            Ok(unified::merge_pages(pages, "threads", limit))
        }

        // RSS returns final thread Message JSON under "threads"; mail returns raw
        // rows under "messages" the bridge groups into threads.
        "messages.recent" => {
            // The attachments toggle narrows a page after it is read (search,
            // starred and feed pages cannot ask for it up front), so a page can
            // come back empty while older matches remain. Read on through a few
            // such pages rather than hand back an empty list — which would show
            // the empty state and no way to page on.
            let mut params = p.clone();
            let mut hops = 0;
            loop {
                let page = messages_recent(engine, &params, out).await?;
                let request = thread_list::ThreadListQuery::from_params(&params, "folder");
                match request.next_attachment_cursor(&page, hops) {
                    Some(cursor) => {
                        params["before_cursor"] = Value::String(cursor);
                        hops += 1;
                    }
                    None => return Ok(page),
                }
            }
        }

        // Every starred item across all accounts, local cache only (the
        // IMAP-backed starred filter keeps mail flags fresh; no round-trip
        // here). Core returns one final, searchable, paginated item model for
        // both mail and RSS so transport adapters do not mint ids or reshape it.
        // Which notified messages are still unread, so the bridge can withdraw
        // notifications for mail read, moved or deleted since.
        "messages.stillUnread" => {
            meron_core::protocol::messages_still_unread(&engine.db.lock().unwrap(), p)
                .map_err(anyhow::Error::msg)
        }
        // Every tag in use, for pickers, or one account's. The archive is read
        // before taking the store lock, as opening it reads the store.
        "tags.list" => {
            let account = req_str(p, "account").ok();
            let mut counts = if account.is_none() {
                crate::sidecar::local::tag_counts(engine)
            } else {
                Default::default()
            };
            let db = engine.db.lock().unwrap();
            for (tag, count) in store::tag_counts(&db, account.as_deref())? {
                *counts.entry(tag).or_insert(0) += count;
            }
            Ok(store::tag_counts_json(counts))
        }

        "rules.list" => Ok(json!(store::RuleList::new(store::rules_for_editing(
            &engine.db.lock().unwrap()
        )?))),
        "rules.parse" => Ok(json!(store::RuleList::new(vec![store::parse_rule_source(
            &req_str(p, "source")?
        )?]))),
        "rules.source" => {
            let rule = serde_json::from_value(p.get("rule").cloned().unwrap_or_default())?;
            Ok(json!(store::RuleSource {
                source: store::rule_source(&rule)?
            }))
        }
        "rules.targets" => {
            let mut targets = store::rule_targets(&engine.db.lock().unwrap())?;
            if let Some(folders) = local_rule_folders(engine) {
                let folders: Vec<_> = folders
                    .into_iter()
                    .map(|folder| json!({ "id": folder.name, "name": folder.display_name }))
                    .collect();
                targets["local"] = json!({ "id": store::LOCAL_ACCOUNT_ID, "folders": folders });
            }
            Ok(targets)
        }
        "rules.set" => {
            let rules = serde_json::from_value(p.get("rules").cloned().unwrap_or_default())?;
            let db = engine.db.lock().unwrap();
            if let Some(expected) = p.get("expected_rules").filter(|value| !value.is_null()) {
                let expected: Vec<store::Rule> = serde_json::from_value(expected.clone())?;
                let (rules, saved) = store::set_rules_if_current(&db, &expected, rules)?;
                return Ok(json!(store::RuleList {
                    rules,
                    conflict: Some(!saved)
                }));
            }
            let rules = store::set_rules(&db, rules)?;
            Ok(json!(store::RuleList::new(rules)))
        }
        "rules.create" | "rules.update" | "rules.delete" => {
            let read_rule = || serde_json::from_value::<store::Rule>(p["rule"].clone());
            let edit = match req.method.as_str() {
                "rules.create" => store::RuleEdit::Create(read_rule()?),
                "rules.update" => store::RuleEdit::Update(
                    req_str(p, "rule_id")?,
                    serde_json::from_value(p["rule"].clone())?,
                ),
                _ => store::RuleEdit::Delete(req_str(p, "rule_id")?),
            };
            let local_folders = if matches!(edit, store::RuleEdit::Delete(_)) {
                Vec::new()
            } else {
                local_rule_folders(engine)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|folder| folder.name)
                    .collect()
            };
            let rule = store::edit_rule_with_local_folders(
                &engine.db.lock().unwrap(),
                edit,
                &local_folders,
            )?;
            Ok(json!({ "rule": rule }))
        }
        "rules.create_many" => {
            let rules: Vec<store::Rule> = serde_json::from_value(p["rules"].clone())?;
            anyhow::ensure!(!rules.is_empty(), "rules is empty");
            anyhow::ensure!(rules.len() <= 100, "at most 100 rules at once");
            let local_folders: Vec<String> = local_rule_folders(engine)
                .unwrap_or_default()
                .into_iter()
                .map(|folder| folder.name)
                .collect();
            let rules = store::create_rules(&engine.db.lock().unwrap(), rules, &local_folders)?;
            Ok(json!(store::RuleList::new(rules)))
        }
        "rules.test" => {
            let db = engine.db.lock().unwrap();
            let rule = match p.get("rule").filter(|rule| !rule.is_null()) {
                Some(rule) => serde_json::from_value(rule.clone())?,
                None => store::saved_rule(&db, &req_str(p, "id")?)?,
            };
            let visible: Option<Vec<String>> = p
                .get("visible_accounts")
                .filter(|accounts| !accounts.is_null())
                .map(|accounts| serde_json::from_value(accounts.clone()))
                .transpose()?;
            let limit = req_u32(p, "limit").unwrap_or(20).min(100) as usize;
            let with_uids = p["with_uids"].as_bool().unwrap_or(false);
            Ok(store::test_rule(
                &db,
                rule,
                limit,
                visible.as_deref(),
                with_uids,
            )?)
        }
        "rules.status" => {
            let db = engine.db.lock().unwrap();
            Ok(json!(store::rule_status(&db)?))
        }
        "rules.stop" => {
            store::stop_rule(&engine.db.lock().unwrap(), &req_str(p, "id")?)?;
            Ok(json!({ "ok": true }))
        }
        "rules.matches" => {
            let id = req_str(p, "id")?;
            let db = engine.db.lock().unwrap();
            let expected: Option<store::Rule> = serde_json::from_value(p["expected_rule"].clone())?;
            if let Some(rule) = expected.as_ref() {
                store::require_current_rule(&db, &id, rule)?;
            }
            let count = store::count_existing_rule_matches(&db, &id)?;
            let without_body = store::count_existing_rule_without_body(&db, &id)?;
            Ok(json!(store::RuleCount {
                count,
                without_body: Some(without_body)
            }))
        }
        "rules.run" => {
            let id = req_str(p, "id")?;
            let expected: Option<store::Rule> = serde_json::from_value(p["expected_rule"].clone())?;
            let only: Option<Vec<store::RuleRunScope>> = p
                .get("only")
                .filter(|only| !only.is_null())
                .map(|only| serde_json::from_value(only.clone()))
                .transpose()?;
            let count =
                run_rule_on_existing_if_current(engine, &id, expected.as_ref(), only.as_deref())
                    .await?;
            Ok(json!(store::RuleCount {
                count,
                without_body: None
            }))
        }

        "starred.items" => {
            let limit = req_u32(p, "limit").unwrap_or(200);
            // Before taking the store lock: opening the archive reads the store.
            let local = crate::sidecar::local::starred_cards(engine, 2_000);
            let db = engine.db.lock().unwrap();
            let mut cards = mail_model::starred_thread_cards(&db, 2_000)?;
            cards.extend(local);
            let feeds = rss::starred_items(&db, 2_000)?;
            Ok(json!(mail_model::starred_page(
                mail_model::starred_items(cards, feeds),
                &req_str(p, "query").unwrap_or_default(),
                &req_str(p, "filter").unwrap_or_else(|_| "all".to_string()),
                p.get("attachments")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                limit as usize,
                p.get("before_cursor").and_then(Value::as_str),
            )))
        }

        "identity.allocate" => Ok(json!({
            "message_id": mail_model::allocate_message_id(
                &req_str(p, "account_id").unwrap_or_default(),
                p.get("draft").and_then(Value::as_bool).unwrap_or(false),
            )
        })),

        "contacts.threads" => {
            let addr = req_str(p, "addr")?;
            anyhow::ensure!(!addr.trim().is_empty(), "addr is required");
            let db = engine.db.lock().unwrap();
            let limit = req_u32(p, "limit").unwrap_or(50).clamp(1, 200) as usize;
            store::contact_thread_page(
                &db,
                &addr,
                p.get("before_cursor").and_then(Value::as_str),
                limit,
            )
        }

        // Recipient autocomplete and the Contacts panel (`directory`):
        // distinct correspondents from cached messages, matched against
        // `query`, in the order `sort` names (frequency by default).
        "contacts.suggest" => {
            let account = req_str(p, "account").unwrap_or_default();
            let query = req_str(p, "query").unwrap_or_default();
            let limit = req_u32(p, "limit").unwrap_or(8);
            let sort =
                store::ContactSort::parse(p.get("sort").and_then(Value::as_str).unwrap_or(""));
            let directory = p.get("directory").and_then(Value::as_bool).unwrap_or(false);
            // Only addresses no address book holds, or for autocomplete,
            // which collected addresses it offers (`from`).
            let source = store::ContactSource::from_params(
                p.get("unsaved").and_then(Value::as_bool).unwrap_or(false),
                p.get("from").and_then(Value::as_str).unwrap_or(""),
            );
            let contacts = store::list_contacts_in(
                &engine.db.lock().unwrap(),
                &account,
                &query,
                limit,
                sort,
                directory,
                source,
            )?;
            Ok(json!(store::ContactList { contacts }))
        }

        // Fire-and-forget background sync; the result arrives via mail.synced.
        "messages.sync" => {
            let account = req_str(p, "account")?;
            let read_account = account.clone();
            let rss_account =
                crate::sidecar::db::run(&engine.db, "messages.sync.account", move |db| {
                    Ok(store::account_engine(db, &read_account)?.as_deref() == Some("rss"))
                })
                .await?;
            if rss_account {
                spawn_rss_sync(engine.clone(), out.clone(), account);
                return Ok(json!({ "ok": true, "queued": true }));
            }
            let folder =
                canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
            let limit = req_u16(p, "limit").unwrap_or(50) as u32;
            spawn_message_sync(engine.clone(), out.clone(), account, folder, limit);
            Ok(json!({ "ok": true, "queued": true }))
        }

        "messages.read" => {
            let account = req_str(p, "account")?;
            let folder =
                canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
            let uid = req_u32(p, "uid")?;

            let mut message = read_cached_or_fetch(engine, &account, &folder, uid).await?;
            let (mine, ours, others, in_sent) = {
                let db = engine.db.lock().unwrap();
                (
                    store::self_addrs(&db, &account),
                    store::all_self_addrs(&db),
                    store::other_self_addrs(&db, &account),
                    store::in_sent_mailbox(&db, &account, &folder),
                )
            };
            // Shaped like the thread read's, without the calendar text.
            let invite = message
                .invite
                .take()
                .or_else(|| {
                    meron_core::calendar::invite_from_attachments(
                        &parse::media_root(),
                        &message.attachments,
                    )
                })
                .map(|invite| {
                    meron_core::calendar::invite_json_for(
                        &engine.db.lock().unwrap(),
                        &account,
                        &invite,
                        &mine,
                    )
                });
            let outgoing = in_sent
                || store::account_message_is_outgoing(
                    &account,
                    &mine,
                    &folder,
                    &message.from_addr,
                    message.delivered,
                );
            // The same reply rule the thread read ships with every message, so a
            // single-message read seeds a reply identically.
            let reply = meron_core::reply::message_reply(
                &meron_core::reply::ReplyTarget {
                    from_name: &message.from_name,
                    from_addr: &message.from_addr,
                    reply_to: &message.reply_to,
                    to: &message.to,
                    cc: &message.cc,
                    in_sent,
                    delivered: Some(message.delivered),
                },
                &meron_core::reply::OwnAddrs {
                    account: &mine,
                    all: &ours,
                    others: &others,
                },
            );
            // The OpenPGP state as the thread read ships it (trust from the
            // current keys): without it a decrypted message would look plain,
            // and a reply to it wouldn't be guarded as one to encrypted mail.
            let crypto = message
                .crypto
                .as_ref()
                .filter(|c| !c.is_empty())
                .map(|status| {
                    meron_core::openpgp::mime::view_json(
                        status,
                        &meron_core::openpgp::keyring::current(),
                        &account,
                        &message.from_addr,
                        outgoing,
                    )
                });
            Ok(json!({
                "outgoing": outgoing,
                "reply": reply,
                "invite": invite,
                "crypto": crypto,
                "message": serde_json::to_value(message)?
            }))
        }

        "messages.thread" => {
            let account = req_str(p, "account")?;
            let folder =
                canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
            // Card ids carry a branch subject suffix; the store queries use the
            // root key and the branch filter narrows the rows afterwards.
            let (thread_key, subject_filter) = store::split_thread_key(&req_str(p, "thread_key")?);
            // Pagination is opt-in: callers that don't pass `limit` get the
            // full thread (preserves the markRead full-scan path in app.go).
            let limit = p.get("limit").and_then(Value::as_u64).map(|n| n as u32);
            let before_cursor = p.get("before_cursor").and_then(Value::as_str);
            // The bridge passes the frontend's exact thread id so message ids
            // match what the UI keys on; direct callers (tests) may omit it.
            let thread_id = req_str(p, "thread_id")
                .unwrap_or_else(|_| mail_model::format_thread_id(&account, &folder, &thread_key));

            // For UI reads (limit present), pull in any referenced ancestor
            // messages missing from the local cache so the reader shows the
            // full conversation instead of just the synced tail or a lone
            // draft. Runs in the background; if the fill finds anything it
            // emits `mail.synced` and the reader re-reads. The markRead
            // full-scan path (no limit) skips this entirely.
            if limit.is_some() {
                maybe_spawn_fill_thread_gaps(engine, out, &account, &thread_key);
            }

            // The background body fill announces itself with `mail.synced`,
            // which the desktop frontend already answers by re-reading the
            // open thread.
            let on_bodies_fetched: thread_read::BodiesFetchedHook = {
                let out = out.clone();
                let account = account.clone();
                Box::new(move || {
                    let out = out.clone();
                    let account = account.clone();
                    tokio::spawn(async move {
                        emit(
                            &out,
                            "mail.synced",
                            json!({ "account": account, "folder": "inbox", "synced": 0 }),
                        )
                        .await;
                    });
                })
            };
            thread_read::read_thread_page(
                engine,
                thread_read::ThreadReadArgs {
                    account: &account,
                    folder: &folder,
                    thread_id: &thread_id,
                    thread_key: &thread_key,
                    subject_filter: subject_filter.as_deref(),
                    limit,
                    for_print: p.get("for_print").and_then(Value::as_bool).unwrap_or(false),
                    before_cursor,
                    media_root: parse::media_root(),
                },
                Some(on_bodies_fetched),
            )
            .await
        }

        "messages.threadHeaders" => {
            let account = req_str(p, "account")?;
            let folder =
                canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
            let (thread_key, subject_filter) = store::split_thread_key(&req_str(p, "thread_key")?);
            let headers = {
                let db = engine.db.lock().unwrap();
                store::get_thread_headers(&db, &account, &folder, &thread_key)?
            };
            let headers =
                store::branch_members_or_thread(headers, subject_filter.as_deref(), |header| {
                    (&header.subject, header.encrypted)
                })
                .into_iter()
                .map(|header| {
                    json!({
                        "uid": header.uid,
                        "folder": folder,
                        "subject": header.subject,
                        "seen": header.seen,
                        "starred": header.starred,
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({ "headers": headers }))
        }

        other => Err(anyhow::anyhow!("unknown method: {other}")),
    }
}

/// Server rule targets remain available when local folders cannot be opened.
fn local_rule_folders(engine: &Engine) -> Option<Vec<meron_core::imap::Folder>> {
    let archive = engine.host.local_archive(engine).ok()?;
    store::get_folders(&archive.db.lock().unwrap(), store::LOCAL_ACCOUNT_ID).ok()
}

/// One `messages.recent` page: a mailbox view's cards, from the cache or a live
/// search, narrowed by the request's filters.
async fn messages_recent(engine: &Arc<Engine>, p: &Value, out: &Writer) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let request = thread_list::ThreadListQuery::from_params(p, "folder");
    let refresh = p.get("refresh").and_then(Value::as_bool).unwrap_or(true);
    let read_account = account.clone();
    let params = p.clone();
    // Read cached pages and their metadata together, then release the DB before
    // scheduling refreshes or writing the response.
    let (cached_page, rss_account, folder_synced_before) =
        crate::sidecar::db::run(&engine.db, "messages.recent.cache", move |db| {
            let request = thread_list::ThreadListQuery::from_params(&params, "folder");
            if store::account_engine(db, &read_account)?.as_deref() == Some("rss") {
                return Ok((
                    Some(thread_list::rss_page(db, &read_account, &request)?),
                    true,
                    false,
                ));
            }
            let synced = store::get_folder_state(db, &read_account, &request.folder)?.is_some();
            let page = if let thread_list::MailSource::Recent { filter } = request.source() {
                let (messages, next_cursor) = store::get_recent_page(
                    db,
                    &read_account,
                    &request.folder,
                    request.limit,
                    request.before_cursor,
                    filter,
                )?;
                let mut page = thread_list::mail_page(
                    db,
                    &read_account,
                    &request.folder,
                    messages,
                    next_cursor,
                    params
                        .get("group")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                )?;
                page["folder_synced"] = Value::Bool(synced);
                request.retain_attachment_threads(&mut page);
                Some(page)
            } else {
                None
            };
            Ok((page, false, synced))
        })
        .await?;
    if let Some(page) = cached_page {
        if refresh {
            if rss_account {
                spawn_rss_sync(engine.clone(), out.clone(), account);
            } else if request.wants_background_sync() {
                spawn_message_sync(
                    engine.clone(),
                    out.clone(),
                    account,
                    request.folder.clone(),
                    request.limit,
                );
            }
        }
        return Ok(page);
    }
    let folder = request.folder.clone();
    let limit = request.limit;
    // Desktop starred reads are online-first. Search first paints the
    // local index with refresh=false, then repeats with refresh=true;
    // snapshot-backed later pages are local even though they travel
    // through the shared search engine.
    let mut search_incomplete = false;
    let (messages, next_cursor) = match request.source() {
        thread_list::MailSource::Starred => {
            let folders = starred_search_folders(engine, &account, &folder).await;
            (
                search_starred_mail_messages(engine, &account, &folders, limit, refresh).await?,
                None,
            )
        }
        thread_list::MailSource::Recent { .. } => unreachable!("cached page returned above"),
        thread_list::MailSource::Search => {
            let folders = query_folders(
                &engine.db.lock().unwrap(),
                &account,
                &folder,
                &request.query,
                request.scope,
            );
            let (mut messages, next_cursor) =
                if refresh || request.search_before_cursor.as_ref().is_some() {
                    let page = search_mail_messages(
                        engine,
                        &account,
                        &folders,
                        &request.query,
                        request.scope,
                        limit,
                        request.search_before_cursor.as_ref(),
                    )
                    .await?;
                    search_incomplete = page.incomplete;
                    (page.messages, page.next_cursor)
                } else {
                    let messages = store::search_messages_in_folders(
                        &engine.db.lock().unwrap(),
                        &account,
                        &folders,
                        &request.query,
                        limit,
                        None,
                    )?;
                    let next_cursor = store::search_next_cursor(&messages, limit, 0);
                    (messages, next_cursor)
                };
            store::dedupe_search_hits(&mut messages, &folders);
            (messages, next_cursor)
        }
    };
    if refresh && request.wants_background_sync() {
        spawn_message_sync(
            engine.clone(),
            out.clone(),
            account.clone(),
            folder.clone(),
            limit,
        );
    }
    let mut page = thread_list::mail_page(
        &engine.db.lock().unwrap(),
        &account,
        &folder,
        messages,
        next_cursor,
        p.get("group").and_then(Value::as_bool).unwrap_or(false),
    )?;
    page.as_object_mut().unwrap().insert(
        "folder_synced".to_string(),
        Value::Bool(folder_synced_before),
    );
    if search_incomplete {
        page.as_object_mut()
            .unwrap()
            .insert("search_incomplete".to_string(), Value::Bool(true));
    }
    request.retain_attachment_threads(&mut page);
    Ok(page)
}
