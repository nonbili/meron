//! Where mail goes: `messages.delete`, `messages.move`, `messages.copy` and
//! `messages.archive` under the core's own parameter names, for a server
//! account or local folders (through the host's archive, as for marks). The
//! frontend's commands for them are in `organize`.

use serde_json::{Value, json};
use std::sync::Arc;

use super::BeforeWrite;
use crate::engine::{self, Engine, *};
use crate::store::{self, LOCAL_ACCOUNT_ID};
use crate::{imap, mail_model, parse};

/// Messages fetched, archived and removed from the server per round, so a large
/// move holds a bounded amount of mail in memory and an interruption leaves
/// every finished round complete.
const ARCHIVE_BATCH: usize = 25;

/// Delete messages: `account`, `folder` (INBOX unless named), and `uids`,
/// else `thread_key`, else `uid`.
pub async fn delete_messages(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    delete_messages_checked(engine, p, &|| Ok(())).await
}

/// [`delete_messages`], with `before_write` checked before a server
/// account's messages are touched.
pub async fn delete_messages_checked(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    if req_str(p, "account").ok().as_deref() == Some(LOCAL_ACCOUNT_ID) {
        return delete_local(engine, p).await;
    }
    delete_on_server(engine, p, before_write).await
}

/// Move messages to `target_folder`, of `target_account` when given: named
/// as for [`delete_messages`].
pub async fn move_messages(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    place(engine, p, true, &|| Ok(())).await
}

/// [`move_messages`], with `before_write` checked before a server account's
/// messages are touched.
pub async fn move_messages_checked(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    place(engine, p, true, before_write).await
}

/// Copy messages to `target_folder` of `target_account`: named as for
/// [`delete_messages`].
pub async fn copy_messages(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    place(engine, p, false, &|| Ok(())).await
}

/// [`copy_messages`], with `before_write` checked before a server account's
/// messages are touched.
pub async fn copy_messages_checked(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    place(engine, p, false, before_write).await
}

/// Archive the thread viewed in `folder` (`thread_key`, or one message by
/// `uid`) into the account's Archive folder.
pub async fn archive_messages(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    if req_str(p, "account").ok().as_deref() == Some(LOCAL_ACCOUNT_ID) {
        anyhow::bail!("Local folders have no Archive folder");
    }
    archive_on_server(engine, p).await
}

async fn place(
    engine: &Arc<Engine>,
    p: &Value,
    moving: bool,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    if req_str(p, "account").ok().as_deref() == Some(LOCAL_ACCOUNT_ID) {
        return move_local(engine, p, moving, before_write).await;
    }
    if req_str(p, "target_account").ok().as_deref() == Some(LOCAL_ACCOUNT_ID) {
        return archive_from_server(engine, p, moving, before_write).await;
    }
    if moving {
        move_on_server(engine, p, before_write).await
    } else {
        copy_on_server(engine, p, before_write).await
    }
}

fn req_str(params: &Value, key: &str) -> anyhow::Result<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("missing string param: {key}"))
}

/// `messages.delete` on a server account: to Trash, or for good from Trash.
async fn delete_on_server(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let folder = canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
    let (thread_key, subject_filter) =
        store::split_thread_key(&req_str(p, "thread_key").unwrap_or_default());
    let uid = p.get("uid").and_then(Value::as_u64).map(|n| n as u32);
    let explicit_uids = p
        .get("uids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_u64)
                .map(|n| n as u32)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let changed_thread_id = if thread_key.is_empty() {
        uid.map(|uid| format!("{account}#{folder}#{uid}"))
            .unwrap_or_default()
    } else {
        let key = subject_filter
            .as_deref()
            .map(|subject| store::branch_compound_key(&thread_key, subject))
            .unwrap_or_else(|| thread_key.clone());
        mail_model::format_thread_id(&account, &folder, &key)
    };

    let uids = {
        let db = engine.db.lock().unwrap();
        store::resolve_message_uids(
            &db,
            &account,
            &folder,
            &thread_key,
            subject_filter.as_deref(),
            uid,
            &explicit_uids,
        )?
    };

    if uids.is_empty() {
        return mail_model::mutation_result(
            json!({ "ok": true, "deleted": 0 }),
            &engine.db.lock().unwrap(),
            &account,
            &changed_thread_id,
            &folder,
            None,
            None,
            None,
            false,
        );
    }

    before_write()?;
    let cached_ids =
        store::cached_message_ids(&engine.db.lock().unwrap(), &account, &folder, &uids)?;
    let moved_ids = moved_message_ids(engine, &account, &folder, &uids, cached_ids).await;
    // Mutating, so it never auto-retries.
    let trashed = delete_to_trash(engine, &account, &folder, &uids).await?;
    // Undo moves exactly these copies back out of Trash.
    let copies = match &trashed {
        Some(trash) => {
            let copies = refresh_moved_copies(
                engine,
                &account,
                &trash.folder,
                uids.len(),
                trash.uid_next_before,
                moved_ids.as_deref(),
            )
            .await;
            copies.store(&engine.db.lock().unwrap(), &account, &trash.folder)?;
            Some(copies)
        }
        None => None,
    };
    let trash_folder = trashed.as_ref().map(|trash| trash.folder.as_str());

    {
        let db = engine.db.lock().unwrap();
        // Discarding a draft must also drop hidden local copies sharing
        // its Message-ID (stale autosaves the pane deduped away), or the
        // thread card keeps its has_draft badge until the next full sync.
        if store::folder_role(&db, &account, &folder)? == "drafts" {
            store::delete_draft_sibling_copies(&db, &account, &folder, &uids)?;
        }
        store::delete_messages_by_uid(&db, &account, &folder, &uids)?;
    }
    // The server delete/move-to-Trash completed for every resolved UID.
    // A concurrent source refresh may already have pruned the cache rows.
    let deleted = uids.len();
    let result = match (trash_folder, &copies) {
        (Some(trash), Some(copies)) => json!({
            "ok": true,
            "deleted": deleted,
            "trash": trash,
            "target_uids": copies.uids,
        }),
        _ => json!({ "ok": true, "deleted": deleted, "permanent": true }),
    };
    mail_model::mutation_result(
        result,
        &engine.db.lock().unwrap(),
        &account,
        &changed_thread_id,
        &folder,
        trash_folder,
        None,
        None,
        true,
    )
}

/// `messages.move`: move a thread (or the given `uids`) to `target_folder`,
/// possibly in another account.
async fn move_on_server(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let folder = canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
    let target_folder = canon_folder(&req_str(p, "target_folder")?);
    let (thread_key, subject_filter) =
        store::split_thread_key(&req_str(p, "thread_key").unwrap_or_default());
    let uid = p.get("uid").and_then(Value::as_u64).map(|n| n as u32);
    let explicit_uids = p
        .get("uids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_u64)
                .map(|n| n as u32)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let changed_thread_id = if thread_key.is_empty() {
        uid.map(|uid| format!("{account}#{folder}#{uid}"))
            .unwrap_or_default()
    } else {
        let key = subject_filter
            .as_deref()
            .map(|subject| store::branch_compound_key(&thread_key, subject))
            .unwrap_or_else(|| thread_key.clone());
        mail_model::format_thread_id(&account, &folder, &key)
    };

    let target_account = req_str(p, "target_account").unwrap_or_else(|_| account.clone());
    if account == target_account && folder == target_folder {
        return mail_model::mutation_result(
            json!({ "ok": true, "moved": 0, "source_folder": folder, "target_folder": target_folder }),
            &engine.db.lock().unwrap(),
            &account,
            &changed_thread_id,
            &folder,
            Some(&target_folder),
            None,
            None,
            false,
        );
    }

    let uids = {
        let db = engine.db.lock().unwrap();
        store::resolve_message_uids(
            &db,
            &account,
            &folder,
            &thread_key,
            subject_filter.as_deref(),
            uid,
            &explicit_uids,
        )?
    };

    if uids.is_empty() {
        return mail_model::mutation_result(
            json!({ "ok": true, "moved": 0, "source_folder": folder, "target_folder": target_folder }),
            &engine.db.lock().unwrap(),
            &account,
            &changed_thread_id,
            &folder,
            Some(&target_folder),
            None,
            None,
            false,
        );
    }

    before_write()?;
    if target_account != account {
        // Before anything is copied: out of Trash, the source goes for good.
        if store::folder_role(&engine.db.lock().unwrap(), &account, &folder)? == "trash" {
            engine.refuse_deleting_for_good(&account)?;
        }
        return move_between_accounts(
            engine,
            &account,
            &folder,
            &changed_thread_id,
            &target_account,
            &target_folder,
            &uids,
        )
        .await;
    }

    let copies = move_within_account(engine, &account, &folder, &target_folder, &uids).await?;
    // The IMAP MOVE above completed for every resolved UID. A concurrent
    // source-folder refresh may already have pruned those rows locally,
    // so the cache DELETE count is not the number moved on the server.
    let moved = uids.len();
    mail_model::mutation_result(
        json!({
            "ok": true,
            "moved": moved,
            "source_folder": folder,
            "target_folder": target_folder,
            "target_uids": copies.uids,
        }),
        &engine.db.lock().unwrap(),
        &account,
        &changed_thread_id,
        &folder,
        Some(&target_folder),
        None,
        None,
        true,
    )
}

/// `messages.copy` between server accounts or folders.
async fn copy_on_server(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let folder = canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
    let target_account = req_str(p, "target_account")?;
    let target_folder = canon_folder(&req_str(p, "target_folder")?);
    let (thread_key, subject_filter) =
        store::split_thread_key(&req_str(p, "thread_key").unwrap_or_default());
    let uid = p.get("uid").and_then(Value::as_u64).map(|n| n as u32);
    let explicit_uids = p
        .get("uids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_u64)
                .map(|n| n as u32)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let uids = {
        let db = engine.db.lock().unwrap();
        store::resolve_message_uids(
            &db,
            &account,
            &folder,
            &thread_key,
            subject_filter.as_deref(),
            uid,
            &explicit_uids,
        )?
    };

    if uids.is_empty() {
        return Ok(json!({
            "ok": true,
            "copied": 0,
            "source_folder": folder,
            "target_account": target_account,
            "target_folder": target_folder
        }));
    }

    before_write()?;
    let raw_messages = engine
        .with_read_session(&account, |session| {
            let folder = folder.clone();
            let uids = uids.clone();
            Box::pin(
                async move { imap::fetch_raw_messages_for_copy(session, &folder, &uids).await },
            )
        })
        .await?;

    if raw_messages.is_empty() {
        return Ok(json!({
            "ok": true,
            "copied": 0,
            "source_folder": folder,
            "target_account": target_account,
            "target_folder": target_folder
        }));
    }

    let copied = raw_messages.len();
    engine
        .with_write_session(&target_account, |session| {
            let target_folder = target_folder.clone();
            let raw_messages = raw_messages.clone();
            Box::pin(async move {
                imap::append_copied_messages(session, &target_folder, &raw_messages).await
            })
        })
        .await?;
    {
        let db = engine.db.lock().unwrap();
        let copies = std::collections::BTreeMap::from([(folder.clone(), uids.clone())]);
        let tags = store::carried_tags(&db, &account, &copies)?;
        store::apply_carried_tags(&db, &target_account, tags, true)?;
    }
    // Read-only refresh, on its own session; see the move handler above.
    let copied_result = json!({
        "ok": true,
        "copied": copied,
        "source_folder": folder,
        "target_account": target_account,
        "target_folder": target_folder
    });
    let Some(refresh) = crate::engine::refresh_written_folder(
        engine,
        &target_account,
        &target_folder,
        50.max(raw_messages.len() as u32),
    )
    .await
    else {
        return Ok(copied_result);
    };
    let target_batch = &refresh.batch;

    {
        let db = engine.db.lock().unwrap();
        store::ensure_folder(&db, &target_account, &target_folder)?;
        store::upsert_messages(&db, &target_account, &target_folder, &target_batch.messages)?;
        store::set_folder_state(
            &db,
            &target_account,
            &target_folder,
            target_batch.uidvalidity,
            target_batch.uid_next,
        )?;
    }

    Ok(copied_result)
}

/// `messages.archive` on a server account: archive the thread viewed in `folder` (`thread_key`, or
/// one message by `uid`) into the account's Archive folder, following
/// [`mail_model::archive_plan`]. The reply is a `messages.move` reply plus
/// where the thread is now (see [`mail_model::archive_result`]).
async fn archive_on_server(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let folder = canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
    let thread_key = match (
        req_str(p, "thread_key").unwrap_or_default(),
        p.get("uid").and_then(Value::as_u64),
    ) {
        (key, Some(uid)) if key.is_empty() => format!("uid:{uid}"),
        (key, _) => key,
    };
    let archive_folder = archive_folder(engine, &account)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Archive folder not found for this account"))?;
    let archived_thread_id = mail_model::format_thread_id(&account, &archive_folder, &thread_key);
    match mail_model::archive_plan(&folder, &thread_key, &archive_folder) {
        mail_model::ArchivePlan::AlreadyArchived => Ok(mail_model::already_archived_result(
            &archive_folder,
            &archived_thread_id,
        )),
        mail_model::ArchivePlan::Move {
            source_folder,
            in_place,
        } => {
            let mut params = p.clone();
            params["folder"] = json!(source_folder);
            params["target_folder"] = json!(archive_folder);
            if let Some(params) = params.as_object_mut() {
                // Archive stays in the account, and takes the whole thread.
                params.remove("target_account");
                params.remove("uids");
            }
            let moved = move_on_server(engine, &params, &|| Ok(())).await?;
            Ok(mail_model::archive_result(
                moved,
                &archive_folder,
                &archived_thread_id,
                in_place,
            ))
        }
    }
}

/// `messages.delete` in local folders: they have no Trash, so a delete is
/// permanent, and the UI says so.
async fn delete_local(main: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let archive = main.host.local_archive(main)?;
    let account = LOCAL_ACCOUNT_ID;
    let media_root = main.host.media_root();
    let folder = canon_local(p);
    let _transfer = main.archive_transfers.edit(&folder, false)?;
    let db = archive.db.lock().unwrap();
    let uids = request_uids(&db, p, &folder)?;
    let deleted = store::delete_local_messages(&db, &folder, &uids)?;
    for uid in &uids {
        parse::remove_message_media(&media_root, account, &folder, *uid);
    }
    mail_model::mutation_result(
        json!({ "ok": true, "deleted": deleted, "permanent": true }),
        &db,
        account,
        &changed_thread_id(p, account, &folder),
        &folder,
        None,
        None,
        None,
        true,
    )
}

/// `messages.move` or `messages.copy` (`moving`) from local folders: to
/// another local folder, or back to a server.
async fn move_local(
    main: &Arc<Engine>,
    p: &Value,
    moving: bool,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let archive = main.host.local_archive(main)?;
    let account = LOCAL_ACCOUNT_ID;
    let media_root = main.host.media_root();
    let folder = canon_local(p);
    let _transfer = moving
        .then(|| main.archive_transfers.edit(&folder, false))
        .transpose()?;
    let target_account = req_str(p, "target_account").unwrap_or_else(|_| account.to_string());
    let target_folder = req_str(p, "target_folder")?;
    let thread_id = changed_thread_id(p, account, &folder);
    if target_account == account {
        let target_folder = store::normalize_local_folder_name(&target_folder)?;
        let db = archive.db.lock().unwrap();
        let uids = request_uids(&db, p, &folder)?;
        if target_folder == folder {
            return Ok(json!({ "ok": true, "moved": 0 }));
        }
        let target_uids = if moving {
            store::move_local_messages(&db, &folder, &target_folder, &uids, &media_root)?
        } else {
            store::copy_local_messages(&db, &folder, &target_folder, &uids, &media_root)?
        };
        if moving {
            for uid in &uids {
                parse::remove_message_media(&media_root, account, &folder, *uid);
            }
        }
        let count = target_uids.len();
        return mail_model::mutation_result(
            json!({
                "ok": true,
                "moved": if moving { count } else { 0 },
                "copied": if moving { 0 } else { count },
                "source_folder": folder,
                "target_account": account,
                "target_folder": target_folder,
                "target_uids": target_uids,
            }),
            &db,
            account,
            &thread_id,
            &folder,
            Some(&target_folder),
            None,
            None,
            moving,
        );
    }

    // Back to a server: upload the originals, then forget the local
    // copies only once every APPEND was acknowledged.
    let target_folder = engine::canon_folder(&target_folder);
    let (uids, messages) = {
        let db = archive.db.lock().unwrap();
        let uids = request_uids(&db, p, &folder)?;
        let messages = store::raw_messages_for_copy(&db, &folder, &uids)?;
        (uids, messages)
    };
    engine::require_complete_fetch(&uids, &messages)?;
    if messages.is_empty() {
        return Ok(json!({ "ok": true, "moved": 0, "copied": 0 }));
    }
    before_write()?;
    main.with_write_session(&target_account, |session| {
        let target_folder = target_folder.clone();
        let messages = messages.clone();
        Box::pin(
            async move { imap::append_copied_messages(session, &target_folder, &messages).await },
        )
    })
    .await?;
    let copies = std::collections::BTreeMap::from([(folder.clone(), uids.clone())]);
    let tags = store::carried_tags(&archive.db.lock().unwrap(), account, &copies)?;
    store::apply_carried_tags(&main.db.lock().unwrap(), &target_account, tags, true)?;
    if moving {
        let db = archive.db.lock().unwrap();
        store::delete_local_messages(&db, &folder, &uids)?;
        for uid in &uids {
            parse::remove_message_media(&media_root, account, &folder, *uid);
        }
    }
    // Best effort: the uploads are done either way.
    if let Some(refresh) = engine::refresh_written_folder(
        main,
        &target_account,
        &target_folder,
        50.max(messages.len() as u32),
    )
    .await
    {
        let batch = &refresh.batch;
        let db = main.db.lock().unwrap();
        let _ = store::ensure_folder(&db, &target_account, &target_folder)
            .and_then(|_| {
                store::upsert_messages(&db, &target_account, &target_folder, &batch.messages)
            })
            .and_then(|_| {
                store::set_folder_state(
                    &db,
                    &target_account,
                    &target_folder,
                    batch.uidvalidity,
                    batch.uid_next,
                )
            });
    }
    let count = messages.len();
    mail_model::mutation_result(
        json!({
            "ok": true,
            "moved": if moving { count } else { 0 },
            "copied": if moving { 0 } else { count },
            "source_folder": folder,
            "target_account": target_account,
            "target_folder": target_folder,
        }),
        &archive.db.lock().unwrap(),
        account,
        &thread_id,
        &folder,
        None,
        None,
        None,
        moving,
    )
}

/// Move (or copy) server mail into a local folder: download each original, keep
/// it in the archive and read it back, and only then move the server copy to
/// Trash. Runs in rounds of [`ARCHIVE_BATCH`], each complete before the next.
async fn archive_from_server(
    main: &Arc<Engine>,
    p: &Value,
    moving: bool,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let folder =
        engine::canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
    let target_folder = store::normalize_local_folder_name(&req_str(p, "target_folder")?)?;
    let thread_id = changed_thread_id(p, &account, &folder);
    let _transfer = moving
        .then(|| main.archive_transfers.move_into(&target_folder))
        .transpose()?;
    let archive = main.host.local_archive(main)?;
    if !store::folder_exists(
        &archive.db.lock().unwrap(),
        LOCAL_ACCOUNT_ID,
        &target_folder,
    )? {
        return Err(anyhow::anyhow!("Folder not found: {target_folder}"));
    }
    let uids = request_uids(&main.db.lock().unwrap(), p, &folder)?;
    if !uids.is_empty() {
        before_write()?;
    }
    let mut target_uids = Vec::with_capacity(uids.len());
    let mut trash_folder = None;
    for chunk in uids.chunks(ARCHIVE_BATCH) {
        let messages = main
            .with_read_session(&account, |session| {
                let folder = folder.clone();
                let uids = chunk.to_vec();
                Box::pin(
                    async move { imap::fetch_raw_messages_for_copy(session, &folder, &uids).await },
                )
            })
            .await?;
        engine::require_complete_fetch(chunk, &messages)?;
        let stored = engine::archive_server_messages(
            main,
            &archive,
            &account,
            &folder,
            &target_folder,
            messages,
        )
        .await?;
        target_uids.extend(stored);
        if moving {
            let removed = engine::delete_to_trash(main, &account, &folder, chunk)
                .await
                .map_err(|err| {
                    err.context("Kept the messages in the local folder but could not remove them from the server")
                })?;
            store::delete_messages_by_uid(&main.db.lock().unwrap(), &account, &folder, chunk)?;
            if let Some(trash) = removed {
                trash_folder = Some(trash.folder);
            }
        }
    }

    // The Trash copies are on the server now; show them without a full sync.
    if let Some(trash) = &trash_folder
        && let Some(refresh) =
            engine::refresh_written_folder(main, &account, trash, 50.max(uids.len() as u32)).await
    {
        let batch = &refresh.batch;
        let db = main.db.lock().unwrap();
        let _ = store::ensure_folder(&db, &account, trash)
            .and_then(|_| store::upsert_messages(&db, &account, trash, &batch.messages))
            .and_then(|_| {
                store::set_folder_state(&db, &account, trash, batch.uidvalidity, batch.uid_next)
            });
    }

    let count = target_uids.len();
    let mut result = mail_model::mutation_result(
        json!({
            "ok": true,
            "moved": if moving { count } else { 0 },
            "copied": if moving { 0 } else { count },
            "source_folder": folder,
            "target_account": LOCAL_ACCOUNT_ID,
            "target_folder": target_folder,
        }),
        &main.db.lock().unwrap(),
        &account,
        &thread_id,
        &folder,
        trash_folder.as_deref(),
        None,
        None,
        moving,
    )?;
    let local_unread = store::get_folder_unread(
        &archive.db.lock().unwrap(),
        LOCAL_ACCOUNT_ID,
        &target_folder,
    )?;
    let mut counts = mail_model::UnreadCounts::of(&result);
    counts.add(LOCAL_ACCOUNT_ID, &target_folder, local_unread);
    counts.write(&mut result);
    Ok(result)
}

/// The UIDs a mail request names: explicit `uids`, one `uid`, or every message
/// of `thread_key` in `folder`.
fn request_uids(conn: &rusqlite::Connection, p: &Value, folder: &str) -> anyhow::Result<Vec<u32>> {
    let (thread_key, subject_filter) =
        store::split_thread_key(&req_str(p, "thread_key").unwrap_or_default());
    let uid = p.get("uid").and_then(Value::as_u64).map(|n| n as u32);
    let explicit_uids = p
        .get("uids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_u64)
                .map(|n| n as u32)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    store::resolve_message_uids(
        conn,
        p.get("account")
            .and_then(Value::as_str)
            .unwrap_or(LOCAL_ACCOUNT_ID),
        folder,
        &thread_key,
        subject_filter.as_deref(),
        uid,
        &explicit_uids,
    )
}

/// The thread id a mutation reports as changed, built as the server path does.
fn changed_thread_id(p: &Value, account: &str, folder: &str) -> String {
    let (thread_key, subject_filter) =
        store::split_thread_key(&req_str(p, "thread_key").unwrap_or_default());
    if thread_key.is_empty() {
        return p
            .get("uid")
            .and_then(Value::as_u64)
            .map(|uid| format!("{account}#{folder}#{uid}"))
            .unwrap_or_default();
    }
    let key = subject_filter
        .as_deref()
        .map(|subject| store::branch_compound_key(&thread_key, subject))
        .unwrap_or(thread_key);
    mail_model::format_thread_id(account, folder, &key)
}

/// The folder a local request names, in the form local folders are stored
/// under (see `store::normalize_local_folder_name`).
fn canon_local(p: &Value) -> String {
    store::canon_local_folder(&req_str(p, "folder").unwrap_or_default())
}
