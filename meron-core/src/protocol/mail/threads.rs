use super::super::*;
use super::{MobileCommandHost, mobile_thread_key, parse_thread_id};

/// Cached threads involving an exact address, across all accounts and folders.
/// The store builds ordinary thread-list cards, including actionable identities.
/// Mobile checks the address is there, and reads the page through the
/// shared [`contact_threads`](crate::commands::contact_threads).
pub(crate) fn list_mobile_contact_threads(data_dir: &str, params: &Value) -> Result<Value, String> {
    let addr = req_str(params, "addr")?;
    let mut request = json!({ "addr": addr });
    if let Some(limit) = opt_u32(params, "limit") {
        request["limit"] = json!(limit);
    }
    if let Some(cursor) = params.get("before_cursor").and_then(Value::as_str) {
        request["before_cursor"] = json!(cursor);
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    crate::commands::contact_threads(&engine, &request).map_err(|err| format!("{err:#}"))
}

pub(crate) fn list_mobile_threads(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_str(params, "account_id")?;
    if account_id == "unified" || store::view_id(&account_id).is_some() {
        return list_mobile_unified_threads(data_dir, params);
    }
    // The attachments toggle narrows a page after it is read, so a page can come
    // back empty while older matches remain: read on through a few such pages
    // (see `ThreadListQuery::next_attachment_cursor`).
    let mut params = params.clone();
    let mut hops = 0;
    loop {
        let page = list_mobile_account_threads(data_dir, &params, &account_id)?;
        let request = thread_list::ThreadListQuery::from_params(&params, "folder_id");
        match request.next_attachment_cursor(&page, hops) {
            Some(cursor) => {
                params["before_cursor"] = Value::String(cursor);
                hops += 1;
            }
            None => return Ok(page),
        }
    }
}

/// One page of a single account's mailbox view.
fn list_mobile_account_threads(
    data_dir: &str,
    params: &Value,
    account_id: &str,
) -> Result<Value, String> {
    let account_id = account_id.to_string();
    let request = thread_list::ThreadListQuery::from_params(params, "folder_id");
    let folder_id = request.folder.clone();
    let limit = request.limit;
    let refresh = params
        .get("refresh")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let is_rss = with_mobile_db(data_dir, |conn| {
        Ok(json!(is_rss_account(&conn, &account_id)?))
    })?
    .as_bool()
    .unwrap_or(false);
    if is_rss {
        return with_mobile_db(data_dir, |conn| {
            thread_list::rss_page(&conn, &account_id, &request).map_err(|err| format!("{err:#}"))
        });
    }

    // Mobile is cache-first: unlike desktop, starred reads the flags the last
    // sync stored so the list still answers offline, and a failed live search
    // falls back to the cached one.
    let mut search_incomplete = false;
    let (messages, next_cursor) = match request.source() {
        thread_list::MailSource::Starred => (
            get_cached_mobile_starred(data_dir, &account_id, &folder_id, limit)?,
            None,
        ),
        thread_list::MailSource::Recent { filter } => get_cached_mobile_mail_page(
            data_dir,
            &account_id,
            &folder_id,
            limit,
            request.before_cursor,
            filter,
        )?,
        thread_list::MailSource::Search => {
            // One folder list for both halves: the live search and the offline
            // fallback must cover the same mailboxes, or losing the network
            // would silently drop the Sent hits from the results.
            let folders = if params.get("confined").and_then(Value::as_bool) == Some(true) {
                vec![folder_id.clone()]
            } else {
                mobile_search_folders(
                    data_dir,
                    &account_id,
                    &folder_id,
                    &request.query,
                    request.scope,
                )?
            };
            let folders = crate::engine::with_view_folders(folders, params);
            // Mobile renders indexed local hits first, then repeats the first
            // page with refresh=true off the UI thread. Later pages are local
            // reads (the live snapshot, else cached keyset order), served
            // straight from the store so they need neither the engine nor valid
            // credentials — a paused account keeps paging its snapshot.
            let (mut messages, next_cursor) = if let Some(cursor) =
                request.search_before_cursor.as_ref()
            {
                let page = match continue_mobile_search(
                    data_dir,
                    &account_id,
                    &folders,
                    &request.query,
                    limit,
                    cursor,
                )? {
                    crate::engine::SearchContinuation::Page(page) => page,
                    // The page reaches server hits the first page left for
                    // later; fetching them needs the engine. Offline, show
                    // what is here and say the list is incomplete.
                    crate::engine::SearchContinuation::NeedsServer(partial) => {
                        search_live_mobile_mail_messages(
                            data_dir,
                            &account_id,
                            &folders,
                            &request.query,
                            request.scope,
                            limit,
                            Some(cursor),
                        )
                        .unwrap_or(partial)
                    }
                };
                search_incomplete = page.incomplete;
                (page.messages, page.next_cursor)
            } else if refresh {
                match search_live_mobile_mail_messages(
                    data_dir,
                    &account_id,
                    &folders,
                    &request.query,
                    request.scope,
                    limit,
                    None,
                ) {
                    Ok(page) => {
                        search_incomplete = page.incomplete;
                        (page.messages, page.next_cursor)
                    }
                    Err(err) => {
                        crate::mlog!(
                            crate::log::Level::Warn,
                            "mail.search",
                            "live search failed for account={account_id} folder={folder_id}: {err}"
                        );
                        search_incomplete = true;
                        let messages = search_cached_mobile_mail_messages(
                            data_dir,
                            &account_id,
                            &folders,
                            &request.query,
                            limit,
                        )?;
                        let next_cursor = store::search_next_cursor(&messages, limit, 0);
                        (messages, next_cursor)
                    }
                }
            } else {
                let messages = search_cached_mobile_mail_messages(
                    data_dir,
                    &account_id,
                    &folders,
                    &request.query,
                    limit,
                )?;
                let next_cursor = store::search_next_cursor(&messages, limit, 0);
                (messages, next_cursor)
            };
            store::dedupe_search_hits(&mut messages, &folders);
            (messages, next_cursor)
        }
    };
    with_mobile_db(data_dir, |conn| {
        let mut page = thread_list::mail_page(
            &conn,
            &account_id,
            &folder_id,
            messages,
            next_cursor,
            // A mobile mailbox view is always a thread list.
            true,
        )
        .map_err(|err| format!("{err:#}"))?;
        if search_incomplete {
            page.as_object_mut()
                .unwrap()
                .insert("search_incomplete".to_string(), Value::Bool(true));
        }
        request.retain_attachment_threads(&mut page);
        Ok(page)
    })
}

fn list_mobile_unified_threads(data_dir: &str, params: &Value) -> Result<Value, String> {
    let request = thread_list::ThreadListQuery::from_params(params, "folder_id");
    let limit = request.limit;
    let account_cursors = params
        .get("before_cursor")
        .and_then(Value::as_str)
        .and_then(crate::unified::decode_cursor)
        .unwrap_or_default();
    // Resolve the requested role to each account's own mailbox; accounts whose
    // server has no such folder drop out silently rather than reporting a
    // failure the view would render as a permanent error. Mirrors the desktop
    // "messages.unifiedRecent" fan-out, custom views (`view:<id>`) included.
    let role = params
        .get("folder_role")
        .and_then(Value::as_str)
        .unwrap_or("inbox");
    let view = params
        .get("account_id")
        .and_then(Value::as_str)
        .and_then(store::view_id);
    // A saved search reads its own folders only, narrowed by a search.
    let saved = match view {
        Some(view) => with_mobile_db(data_dir, |conn| {
            Ok(json!(
                store::view_query(&conn, view).map_err(|err| err.to_string())?
            ))
        })?
        .as_str()
        .unwrap_or_default()
        .to_string(),
        None => String::new(),
    };
    let (query, scope) = if saved.is_empty() {
        (request.query.clone(), request.scope)
    } else {
        (
            store::narrow_view_query(&saved, &request.query),
            thread_list::SearchScope::Folder,
        )
    };
    let folders = with_mobile_db(data_dir, |conn| {
        let mut resolved = Vec::new();
        if let Some(view) = view {
            resolved = crate::engine::view_sources(&conn, view, &query, scope, !saved.is_empty())
                .map_err(|err| err.to_string())?;
        } else {
            for account in store::list_accounts(&conn).map_err(|err| err.to_string())? {
                let included = account
                    .get("included_in_unified")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let Some(id) = account
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|_| included)
                else {
                    continue;
                };
                if let Some(folder) =
                    store::folder_for_role(&conn, id, role).map_err(|err| err.to_string())?
                {
                    resolved.push((id.to_string(), id.to_string(), folder, Vec::new()));
                }
            }
        }
        resolved.retain(|(key, _, _, _)| {
            account_cursors.is_empty() || account_cursors.contains_key(key)
        });
        Ok(json!(resolved))
    })?;
    let folders = serde_json::from_value::<Vec<(String, String, String, Vec<String>)>>(folders)
        .map_err(|err| format!("{err:#}"))?;

    let mut pages = Vec::new();
    let mut unsynced_folders = Vec::new();
    for (key, account_id, folder, covered) in folders {
        let mut account_params = params.clone();
        let object = account_params
            .as_object_mut()
            .ok_or_else(|| "params must be an object".to_string())?;
        object.insert("account_id".to_string(), Value::String(account_id.clone()));
        object.insert("folder_id".to_string(), Value::String(folder.clone()));
        object.insert("view_folders".to_string(), json!(covered));
        if !saved.is_empty() {
            object.insert("query".to_string(), Value::String(query.clone()));
            object.insert("scope".to_string(), json!("folder"));
            // A saved search reads its own folders only, tags or not.
            object.insert("confined".to_string(), Value::Bool(true));
        }
        let from = account_cursors.get(&key).cloned().unwrap_or_default();
        match &from.cursor {
            Some(cursor) => {
                object.insert("before_cursor".to_string(), Value::String(cursor.clone()));
            }
            None => {
                object.remove("before_cursor");
            }
        }
        object.insert("limit".to_string(), json!(from.fetch_limit(limit)));
        let result = list_mobile_threads(data_dir, &account_params);
        if result
            .as_ref()
            .is_ok_and(|page| page["folder_synced"] == false)
        {
            unsynced_folders.push(json!({ "account_id": account_id, "folder_id": folder }));
        }
        // The page tells of its first folder only; the others it searched are
        // read from the store too, so one never fetched must be fetched.
        if !covered.is_empty() {
            let unsynced = with_mobile_db(data_dir, |conn| {
                let mut unsynced = Vec::new();
                for other in &covered {
                    if store::get_folder_state(&conn, &account_id, other)
                        .map_err(|err| err.to_string())?
                        .is_none()
                    {
                        unsynced.push(json!({ "account_id": account_id, "folder_id": other }));
                    }
                }
                Ok(json!(unsynced))
            })?;
            unsynced_folders.extend(unsynced.as_array().cloned().unwrap_or_default());
        }
        pages.push(crate::unified::AccountPage {
            key,
            account_id,
            from,
            result,
        });
    }
    let mut page = crate::unified::merge_pages(pages, "threads", limit);
    page["unsynced_folders"] = json!(unsynced_folders);
    // A saved search is always read as a search, which answers whatever the
    // filter: mobile shows its pages as they come, so the filter applies here.
    // The cursor stays, as with the attachments toggle.
    if !saved.is_empty() {
        let key = match request.filter.as_str() {
            "unread" => Some("unread"),
            "starred" => Some("starred"),
            _ => None,
        };
        if let (Some(key), Some(threads)) = (key, page["threads"].as_array_mut()) {
            threads.retain(|thread| thread[key].as_bool() == Some(true));
        }
    }
    Ok(page)
}

fn open_mobile_db(data_dir: &str) -> Result<rusqlite::Connection, String> {
    let data_dir = data_dir.trim();
    if data_dir.is_empty() {
        return Err("mobile core is not initialized".to_string());
    }
    let db_path = Path::new(data_dir).join("meron.db");
    match mobile_db_key() {
        Some(key) => store::open_at_keyed(&db_path, &key),
        None => store::open_at(&db_path),
    }
    .map_err(|err| err.to_string())
}

fn get_cached_mobile_mail_page(
    data_dir: &str,
    account_id: &str,
    folder_id: &str,
    limit: u32,
    before_cursor: Option<(i64, u32)>,
    filter: store::RecentFilter,
) -> Result<(Vec<MessageHeader>, Option<String>), String> {
    let conn = open_mobile_db(data_dir)?;
    store::get_recent_page(&conn, account_id, folder_id, limit, before_cursor, filter)
        .map_err(|err| err.to_string())
}

fn get_cached_mobile_starred(
    data_dir: &str,
    account_id: &str,
    folder_id: &str,
    limit: u32,
) -> Result<Vec<MessageHeader>, String> {
    let conn = open_mobile_db(data_dir)?;
    store::get_starred(&conn, account_id, folder_id, limit).map_err(|err| err.to_string())
}

/// Resolve the same search scope with or without a live connection.
fn mobile_search_folders(
    data_dir: &str,
    account_id: &str,
    folder_id: &str,
    query: &str,
    scope: thread_list::SearchScope,
) -> Result<Vec<String>, String> {
    let conn = open_mobile_db(data_dir)?;
    Ok(crate::engine::query_folders(
        &conn, account_id, folder_id, query, scope,
    ))
}

fn search_cached_mobile_mail_messages(
    data_dir: &str,
    account_id: &str,
    folders: &[String],
    query: &str,
    limit: u32,
) -> Result<Vec<MessageHeader>, String> {
    let conn = open_mobile_db(data_dir)?;
    store::search_messages_in_folders(&conn, account_id, folders, query, limit, None)
        .map_err(|err| err.to_string())
}

fn continue_mobile_search(
    data_dir: &str,
    account_id: &str,
    folders: &[String],
    query: &str,
    limit: u32,
    cursor: &crate::thread_list::SearchCursor,
) -> Result<crate::engine::SearchContinuation, String> {
    let conn = open_mobile_db(data_dir)?;
    crate::engine::continue_search_page(&conn, account_id, folders, query, limit, cursor)
        .map_err(|err| format!("{err:#}"))
}

fn search_live_mobile_mail_messages(
    data_dir: &str,
    account_id: &str,
    folders: &[String],
    query: &str,
    scope: thread_list::SearchScope,
    limit: u32,
    before_cursor: Option<&crate::thread_list::SearchCursor>,
) -> Result<crate::engine::SearchMailPage, String> {
    let engine = crate::ffi::engine_for(data_dir)?;
    if engine.is_paused(account_id) {
        return Err(format!("account is paused: {account_id}"));
    }
    let creds = crate::ffi::engine_block_on(engine.ensure_valid_creds(account_id))?;
    if account_needs_reconnect(&creds) {
        return Err(format!("account needs reconnect: {account_id}"));
    }

    crate::ffi::engine_block_on(crate::engine::search_mail_messages(
        &engine,
        account_id,
        folders,
        query,
        scope,
        limit,
        before_cursor,
    ))
}

/// A page of a thread, through the shared
/// [`read_thread`](crate::commands::read_thread): mobile reads a message
/// with no thread key as a thread of its own (`uid:<uid>`), and asks no
/// background fill of the messages a thread refers to.
pub(crate) fn read_mobile_thread(data_dir: &str, params: &Value) -> Result<Value, String> {
    let thread_id = req_str(params, "thread_id")?;
    if is_rss_thread_id(&thread_id) {
        return read_mobile_rss_thread(data_dir, params);
    }
    let parsed = parse_thread_id(&thread_id).ok_or_else(|| "invalid thread_id".to_string())?;
    // Mobile's store holds no local mail: the thread reads as empty.
    if parsed.account == store::LOCAL_ACCOUNT_ID {
        return Ok(json!({ "messages": [] }));
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    // Mobile sync stores headers only, so opening a thread routinely finds
    // uncached bodies; the shared reader pulls the newest one inline and fills
    // the rest in the background, then says so with `mail.tailSynced`.
    let key = match parsed.uid {
        Some(uid) => format!("uid:{uid}"),
        None => mobile_thread_key(&parsed),
    };
    let before_cursor = params.get("before_cursor").and_then(Value::as_str);
    crate::ffi::engine_block_on(crate::commands::read_thread(
        &engine,
        &MobileCommandHost::new(data_dir),
        crate::commands::ThreadRequest {
            account: &parsed.account,
            folder: &parsed.folder,
            thread_id: &thread_id,
            key: &key,
            limit: opt_u32(params, "limit"),
            before_cursor,
            for_print: params
                .get("for_print")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
    ))
}

/// The people a smart folder lists, or the mail with one of them, read, marked
/// or moved through the shared command: bodies not here yet are told of with
/// `mail.tailSynced`, as for a thread.
pub(crate) fn run_mobile_people(
    data_dir: &str,
    command: &str,
    params: &Value,
) -> Result<Value, String> {
    let engine = crate::ffi::engine_for(data_dir)?;
    let host = MobileCommandHost::new(data_dir);
    crate::ffi::engine_block_on(crate::commands::dispatch(&engine, &host, command, params))
}

/// The Starred view, through the shared
/// [`starred_items`](crate::commands::starred_items): mobile has no local
/// folders for it to read.
pub(crate) fn list_mobile_starred_items(data_dir: &str, params: &Value) -> Result<Value, String> {
    let mut request = params.clone();
    if let Some(fields) = request.as_object_mut() {
        fields.insert(
            "limit".into(),
            json!(opt_u32(params, "limit").unwrap_or(200)),
        );
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    crate::commands::starred_items(&engine, &request).map_err(|err| format!("{err:#}"))
}
