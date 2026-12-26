//! `mail.threadList` and `mail.search`: a page of thread cards from one
//! account's folder, a search, or the unified view across accounts.
//!
//! [`recent`] and [`unified_recent`] are also the sidecar's
//! `messages.recent` and `messages.unifiedRecent`, which take the core's own
//! parameter names (`account`, `folder`) and refresh unless told not to.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{CommandHost, MailThreadListParams, bool_param, str_param};
use crate::engine::{
    Engine, query_folders, run_db, search_mail_messages, search_starred_mail_messages,
    starred_search_folders, view_sources, with_view_folders,
};
use crate::store::{self, LOCAL_ACCOUNT_ID};
use crate::{thread_list, unified};

/// The account id the frontend gives the unified view.
const UNIFIED: &str = "unified";

/// The page size when the frontend names none.
const DEFAULT_LIMIT: i64 = 50;

/// A page of threads, as the frontend asks for it: `account_id` (`unified`
/// for the unified view, `view:<id>` for a custom one), `folder_id` (default `inbox`), `folder_role` (the
/// unified view's role; default the folder), `query`, `scope`, `filter`,
/// `attachments`, `before_cursor`, `limit` and `refresh` (default false).
pub(super) async fn list(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    params: MailThreadListParams,
) -> anyhow::Result<Value> {
    let account = params.account_id.as_str();
    let folder = match params.folder_id.as_str() {
        "" => "inbox",
        folder => folder,
    };
    let mut folder_role = params.folder_role.as_str();
    // The unified fan-out resolves a role per account, not a folder id.
    if account == UNIFIED && folder_role.trim().is_empty() {
        folder_role = folder;
    }
    let limit = params
        .limit
        .filter(|limit| *limit > 0)
        .unwrap_or(DEFAULT_LIMIT);
    let request = json!({
        "account": account,
        "folder": folder,
        "folder_role": folder_role,
        "query": params.query,
        "scope": params.scope,
        "filter": params.filter,
        "attachments": params.attachments,
        "before_cursor": params.before_cursor,
        "limit": limit,
        "refresh": params.refresh,
        // Thread grouping (subject branching, root titles, unread counts).
        "group": true,
    });
    let mut page = if account == UNIFIED || store::view_id(account).is_some() {
        unified_recent(engine, host, &request).await?
    } else {
        recent(engine, host, &request).await?
    };
    // The unified view's lists, as the frontend has always had them: left
    // out when empty.
    if let Some(page) = page.as_object_mut() {
        for key in ["failures", "folder_unreads", "unsynced_folders"] {
            let empty = match page.get(key) {
                Some(Value::Array(list)) => list.is_empty(),
                Some(Value::Object(map)) => map.is_empty(),
                _ => false,
            };
            if empty {
                page.remove(key);
            }
        }
    }
    Ok(page)
}

/// Every unified account's page for the folder of `folder_role`, merged; or,
/// when `account` addresses a custom view, the page of each of its folders.
pub async fn unified_recent(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: &Value,
) -> anyhow::Result<Value> {
    let cursors = p
        .get("before_cursor")
        .and_then(Value::as_str)
        .and_then(unified::decode_cursor)
        .unwrap_or_default();
    let role = p
        .get("folder_role")
        .and_then(Value::as_str)
        .unwrap_or("inbox")
        .to_string();
    let view = store::view_id(str_param(p, "account")).map(str::to_string);
    let is_view = view.is_some();
    let search = thread_list::ThreadListQuery::from_params(p, "folder");
    let asked = (
        str_param(p, "query").to_string(),
        str_param(p, "scope").to_string(),
        false,
    );
    // `confined`: a saved search reads its own folders only, tags or not.
    let (folders, cursors, (query, scope, confined)) =
        run_db(&engine.db, "messages.unifiedRecent.folders", move |db| {
            let mut folders = Vec::new();
            if let Some(view) = view {
                // A saved search reads its own folders only, narrowed by a search.
                let saved = store::view_query(db, &view)?;
                let (query, scope) = if saved.is_empty() {
                    (search.query, search.scope)
                } else {
                    (
                        store::narrow_view_query(&saved, &search.query),
                        thread_list::SearchScope::Folder,
                    )
                };
                folders = view_sources(db, &view, &query, scope, !saved.is_empty())?;
                folders.retain(|(key, _, _, _)| cursors.is_empty() || cursors.contains_key(key));
                let asked = if saved.is_empty() {
                    asked
                } else {
                    (query, "folder".to_string(), true)
                };
                return Ok((folders, cursors, asked));
            }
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
                    folders.push((account.to_string(), account.to_string(), folder, Vec::new()));
                }
            }
            Ok((folders, cursors, asked))
        })
        .await?;
    let limit = p
        .get("limit")
        .and_then(Value::as_u64)
        // Clamp rather than wrap: a 70 000-row limit must not read as 4 464.
        .map_or(50, |limit| {
            u32::from(u16::try_from(limit).unwrap_or(u16::MAX))
        });
    let mut pages = Vec::with_capacity(folders.len());
    for (key, account, folder, covered) in folders {
        let from = cursors.get(&key).cloned().unwrap_or_default();
        let mut params = json!({
            "account": account.clone(),
            "folder": folder,
            "query": query,
            "scope": scope,
            "filter": str_param(p, "filter"),
            "attachments": bool_param(p, "attachments"),
            "limit": from.fetch_limit(limit),
            "only_folder": is_view,
            "confined": confined,
            "view_folders": covered,
            "refresh": p.get("refresh").and_then(Value::as_bool).unwrap_or(true),
            "group": true,
        });
        if let Some(cursor) = &from.cursor {
            params["before_cursor"] = Value::String(cursor.clone());
        }
        // Typed once, merged.
        let result = untyped_recent(engine, host, &params)
            .await
            .map_err(|err| format!("{err:#}"));
        pages.push(unified::AccountPage {
            key,
            account_id: account,
            from,
            result,
        });
    }
    Ok(thread_list::typed_page(unified::merge_pages(
        pages, "threads", limit,
    )))
}

/// One account's page: cached at once, or a search or starred read.
pub async fn recent(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: &Value,
) -> anyhow::Result<Value> {
    untyped_recent(engine, host, p)
        .await
        .map(thread_list::typed_page)
}

/// [`recent`] before it is shaped as the protocol types describe it.
async fn untyped_recent(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: &Value,
) -> anyhow::Result<Value> {
    let account = p
        .get("account")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing string param: account"))?;
    if account == LOCAL_ACCOUNT_ID {
        return local_page(engine, p).await;
    }
    // The attachments toggle narrows a page after it is read (search,
    // starred and feed pages cannot ask for it up front), so a page can
    // come back empty while older matches remain. Read on through a few
    // such pages rather than hand back an empty list — which would show
    // the empty state and no way to page on.
    let mut params = p.clone();
    let mut hops = 0;
    loop {
        let page = account_page(engine, host, account, &params).await?;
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

/// The folders a search of `folder` reads ([`query_folders`]), or only
/// `folder` itself for a `confined` one: a saved search's, tags or not.
fn search_folders(
    db: &rusqlite::Connection,
    account: &str,
    folder: &str,
    request: &thread_list::ThreadListQuery,
    p: &Value,
) -> Vec<String> {
    if bool_param(p, "confined") {
        vec![folder.to_string()]
    } else {
        query_folders(db, account, folder, &request.query, request.scope)
    }
}

/// A page of local folders, which never sync and have no server to search.
async fn local_page(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let archive = engine.host.local_archive(engine)?;
    let params = p.clone();
    run_db(&archive.db, "messages.recent.local", move |db| {
        let account = LOCAL_ACCOUNT_ID;
        let request = thread_list::ThreadListQuery::from_params(&params, "folder");
        let folder = request.folder.clone();
        let (messages, next_cursor) = match request.source() {
            thread_list::MailSource::Starred => (
                store::get_starred(db, account, &folder, request.limit)?,
                None,
            ),
            thread_list::MailSource::Recent { filter } => store::get_recent_page(
                db,
                account,
                &folder,
                request.limit,
                request.before_cursor,
                filter,
            )?,
            thread_list::MailSource::Search => {
                let folders = search_folders(db, account, &folder, &request, &params);
                let mut messages = store::search_messages_in_folders(
                    db,
                    account,
                    &folders,
                    &request.query,
                    request.limit,
                    request.search_before_cursor.as_ref(),
                )?;
                let next_cursor = store::search_next_cursor(&messages, request.limit, 0);
                store::dedupe_search_hits(&mut messages, &folders);
                (messages, next_cursor)
            }
        };
        let mut page = thread_list::mail_page(
            db,
            account,
            &folder,
            messages,
            next_cursor,
            params
                .get("group")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        )?;
        page["folder_synced"] = Value::Bool(true);
        request.retain_attachment_threads(&mut page);
        Ok(page)
    })
    .await
}

/// How many pages one request reads from the server when what they hold belongs
/// above the end of the list (imported mail is old by date and new by number).
const OLDER_PAGE_HOPS: usize = 3;

/// Store the mail after `request`'s cursor, from the server, unless some is
/// stored already. Answers with what this stored that belongs above the
/// cursor, which no later page would show, or None if the folder has to be
/// synced first: the server has replaced it.
async fn read_older(
    engine: &Arc<Engine>,
    account: &str,
    request: &thread_list::ThreadListQuery,
) -> anyhow::Result<Option<Vec<(i64, u32)>>> {
    let Some(cursor) = request.before_cursor else {
        return Ok(Some(Vec::new()));
    };
    let (folder, shown) = (request.folder.as_str(), request.above_shown);
    let above = || engine.read_above(account, folder, cursor, shown);
    // This page again: a merged list couldn't show all of it, or a later read
    // failed.
    if !above().is_empty() {
        return Ok(Some(above()));
    }
    for _ in 0..OLDER_PAGE_HOPS {
        let (read_account, read_folder) = (account.to_string(), folder.to_string());
        let stored = run_db(&engine.db, "messages.recent.older", move |db| {
            let filter = store::RecentFilter::default();
            Ok(
                !store::get_recent_page(db, &read_account, &read_folder, 1, Some(cursor), filter)?
                    .0
                    .is_empty(),
            )
        })
        .await?;
        if stored {
            break;
        }
        let Some(read) = crate::engine::fetch_older(engine, account, folder, request.limit).await?
        else {
            return Ok(None);
        };
        // None of those could be stored: there may be some past them.
        if read.is_empty() && !engine.has_more_older(account, folder) {
            break;
        }
        let read = read.into_iter().filter(|at| *at > cursor).collect();
        engine.note_above(account, folder, cursor, shown, read);
        if above().len() >= request.limit as usize {
            break;
        }
    }
    Ok(Some(above()))
}

/// One read of a mail or feed account's page; `refresh` (default true) also
/// syncs it in the background.
async fn account_page(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    account: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    let request = thread_list::ThreadListQuery::from_params(p, "folder");
    let refresh = p.get("refresh").and_then(Value::as_bool).unwrap_or(true);
    let read_account = account.to_string();
    let params = p.clone();
    // The end of what is stored was shown before: unless a sync or another
    // list has stored more since, the next page is on the server.
    let mut replaced = false;
    let mut above = Vec::new();
    if request.at_stored_end && request.reads_older() && account != LOCAL_ACCOUNT_ID {
        match read_older(engine, account, &request).await? {
            Some(read) => above = read,
            None => {
                replaced = true;
                host.refresh_messages(account, &request.folder, request.limit);
            }
        }
    }
    // Read cached pages and their metadata together, then release the DB before
    // scheduling refreshes or writing the response.
    let page_engine = engine.clone();
    let (cached_page, rss_account, folder_synced_before) =
        run_db(&engine.db, "messages.recent.cache", move |db| {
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
                let (mut messages, mut next_cursor) = store::get_recent_page(
                    db,
                    &read_account,
                    &request.folder,
                    request.limit,
                    request.before_cursor,
                    filter,
                )?;
                let end = messages
                    .last()
                    .map(|header| (header.date, header.uid))
                    .or(request.before_cursor);
                if let (None, Some(end)) = (&next_cursor, end)
                    && synced
                    && !replaced
                    && request.reads_older()
                    && page_engine.may_have_older(db, &read_account, &request.folder)?
                {
                    // Nothing below the cursor yet: the next page goes on after
                    // what this one shows of above it.
                    let shown = if request.before_cursor == Some(end) {
                        request.above_shown.saturating_add(above.len())
                    } else {
                        page_engine.above_total(&read_account, &request.folder, end)
                    };
                    next_cursor = Some(thread_list::older_cursor(end, shown));
                }
                for (date, uid) in above {
                    // The first row from there on is that message.
                    let at = Some((date, uid.saturating_add(1)));
                    let (row, _) =
                        store::get_recent_page(db, &read_account, &request.folder, 1, at, filter)?;
                    messages.extend(row.into_iter().filter(|header| header.uid == uid));
                }
                messages.sort_by_key(|header| std::cmp::Reverse((header.date, header.uid)));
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
                host.refresh_feeds(account);
            } else if request.wants_background_sync() {
                host.refresh_messages(account, &request.folder, request.limit);
            }
        }
        return Ok(page);
    }
    let folder = request.folder.clone();
    let limit = request.limit;
    // Starred reads are online-first. Search first paints the local index
    // with refresh=false, then repeats with refresh=true; snapshot-backed
    // later pages are local even though they travel through the shared
    // search engine.
    let mut search_incomplete = false;
    let (messages, next_cursor) = match request.source() {
        thread_list::MailSource::Starred => {
            // A view lists its folders' stars, not all of the account's.
            let folders = if bool_param(p, "only_folder") {
                vec![folder.clone()]
            } else {
                starred_search_folders(engine, account, &folder).await
            };
            (
                search_starred_mail_messages(engine, account, &folders, limit, refresh).await?,
                None,
            )
        }
        thread_list::MailSource::Recent { .. } => unreachable!("cached page returned above"),
        thread_list::MailSource::Search => {
            let folders = search_folders(&engine.db.lock().unwrap(), account, &folder, &request, p);
            let folders = with_view_folders(folders, p);
            let (mut messages, next_cursor) =
                if refresh || request.search_before_cursor.as_ref().is_some() {
                    let page = search_mail_messages(
                        engine,
                        account,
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
                        account,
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
        host.refresh_messages(account, &folder, limit);
    }
    let mut page = thread_list::mail_page(
        &engine.db.lock().unwrap(),
        account,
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
