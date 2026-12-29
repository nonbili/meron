//! `mail.delete`, `mail.move`, `mail.copy` and `mail.archive` for mobile:
//! its own checks, planning, error texts and answer shapes on top of the
//! shared command layer's
//! [`delete_messages_checked`](crate::commands::delete_messages_checked),
//! [`move_messages_checked`](crate::commands::move_messages_checked) and
//! [`copy_messages_checked`](crate::commands::copy_messages_checked).
//!
//! Mobile picks the messages itself (from `message_ids` read its own way,
//! else the thread's cached messages; copy and archive always take the
//! whole thread), answers a request with nothing to place without asking
//! the core, and refuses a write to an account whose stored credentials need
//! reconnecting before it connects. The shared commands then write to the
//! server, settle the store and count unread mail; mobile renames what they
//! answer into its own shape.

use super::super::*;
use super::{
    ParsedThreadId, cached_thread_uids, canon_folder, find_cached_archive_folder, format_thread_id,
    mobile_write_check, parse_thread_id, parse_thread_id_with_request_folder, refuse_mobile_local,
    requested_mobile_uids, with_change_id,
};

pub(crate) fn delete_mobile_thread(data_dir: &str, params: &Value) -> Result<Value, String> {
    let thread_id = req_str(params, "thread_id")?;
    let parsed = parse_thread_id_with_request_folder(&thread_id, params)
        .ok_or_else(|| "invalid thread_id".to_string())?;
    let engine = crate::ffi::engine_for(data_dir)?;
    let uids = with_mobile_db(data_dir, |conn| {
        requested_mobile_uids(&conn, &parsed, params)
    })?;
    if uids.is_empty() {
        return Ok(json!({ "ok": true, "deleted": 0 }));
    }
    let write_check = || mobile_write_check(&engine, &[&parsed.account]);
    refuse_mobile_local(&[&parsed.account], &write_check)?;
    let request = json!({ "account": parsed.account, "folder": parsed.folder, "uids": uids });
    let mut result = crate::ffi::engine_block_on(crate::commands::delete_messages_checked(
        &engine,
        &request,
        &write_check,
    ))?;
    // Moved to Trash: where the thread is listed now.
    if let Some(trash) = result["trash"].as_str() {
        result["thread_id"] = json!(format_thread_id(&parsed.account, trash, &parsed.thread_key));
    }
    Ok(with_change_id(result, &thread_id))
}

pub(crate) fn move_mobile_thread(data_dir: &str, params: &Value) -> Result<Value, String> {
    let thread_id = req_str(params, "thread_id")?;
    let target_folder = canon_folder(&req_str(params, "target_folder_id")?);
    let parsed = parse_thread_id(&thread_id).ok_or_else(|| "invalid thread_id".to_string())?;
    let target_account = params
        .get("target_account_id")
        .and_then(Value::as_str)
        .filter(|account| !account.is_empty())
        .unwrap_or(&parsed.account)
        .to_string();
    let elsewhere = target_account != parsed.account;
    if !elsewhere && parsed.folder == target_folder {
        return Ok(unmoved(&target_folder, &thread_id));
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    let uids = with_mobile_db(data_dir, |conn| {
        requested_mobile_uids(&conn, &parsed, params)
    })?;
    if uids.is_empty() {
        return Ok(if elsewhere {
            json!({ "ok": true, "moved": 0 })
        } else {
            unmoved(&target_folder, &thread_id)
        });
    }
    let accounts = [parsed.account.as_str(), target_account.as_str()];
    let accounts = if elsewhere {
        &accounts[..]
    } else {
        &accounts[..1]
    };
    let write_check = || mobile_write_check(&engine, accounts);
    refuse_mobile_local(accounts, &write_check)?;
    let request = json!({
        "account": parsed.account,
        "folder": parsed.folder,
        "target_account": target_account,
        "target_folder": target_folder,
        "uids": uids,
    });
    let result = crate::ffi::engine_block_on(crate::commands::move_messages_checked(
        &engine,
        &request,
        &write_check,
    ))?;
    if elsewhere {
        return Ok(with_change_id(result, &thread_id));
    }
    // Within the account: where the thread is listed now, by its folder.
    let mut result = with_change_id(result, &thread_id);
    if let Some(fields) = result.as_object_mut() {
        fields.remove("source_folder");
        fields.remove("target_folder");
        fields.insert("folder".into(), json!(target_folder));
        fields.insert(
            "thread_id".into(),
            json!(format_thread_id(
                &parsed.account,
                &target_folder,
                &parsed.thread_key
            )),
        );
    }
    Ok(result)
}

/// A move that left the thread where it was.
fn unmoved(folder: &str, thread_id: &str) -> Value {
    json!({ "ok": true, "moved": 0, "folder": folder, "thread_id": thread_id })
}

pub(crate) fn copy_mobile_thread(data_dir: &str, params: &Value) -> Result<Value, String> {
    let thread_id = req_str(params, "thread_id")?;
    let target_account = req_str(params, "target_account_id")?;
    let target_folder = canon_folder(&req_str(params, "target_folder_id")?);
    let parsed = parse_thread_id(&thread_id).ok_or_else(|| "invalid thread_id".to_string())?;
    let engine = crate::ffi::engine_for(data_dir)?;
    let uids = with_mobile_db(data_dir, |conn| cached_thread_uids(&conn, &parsed))?;
    if uids.is_empty() {
        return Ok(json!({
            "ok": true,
            "copied": 0,
            "source_folder": parsed.folder,
            "target_account": target_account,
            "target_folder": target_folder,
        }));
    }
    let accounts = [parsed.account.as_str(), target_account.as_str()];
    let write_check = || mobile_write_check(&engine, &accounts);
    refuse_mobile_local(&accounts, &write_check)?;
    let request = json!({
        "account": parsed.account,
        "folder": parsed.folder,
        "target_account": target_account,
        "target_folder": target_folder,
        "uids": uids,
    });
    crate::ffi::engine_block_on(crate::commands::copy_messages_checked(
        &engine,
        &request,
        &write_check,
    ))
}

pub(crate) fn archive_mobile_thread(data_dir: &str, params: &Value) -> Result<Value, String> {
    let thread_id = req_str(params, "thread_id")?;
    let parsed = parse_thread_id(&thread_id).ok_or_else(|| "invalid thread_id".to_string())?;
    let engine = crate::ffi::engine_for(data_dir)?;
    // Mobile's plan, from what it has cached: the account's Archive, whether
    // the thread is there already, and which messages leave which folder.
    let target_folder = with_mobile_db(data_dir, |conn| {
        find_cached_archive_folder(&conn, &parsed.account)
    })?;
    let (source_folder, in_place) =
        match crate::mail_model::archive_plan(&parsed.folder, &parsed.thread_key, &target_folder) {
            crate::mail_model::ArchivePlan::AlreadyArchived => {
                return Ok(crate::mail_model::already_archived_result(
                    &target_folder,
                    &thread_id,
                ));
            }
            crate::mail_model::ArchivePlan::Move {
                source_folder,
                in_place,
            } => (source_folder, in_place),
        };
    // Archived in place, the thread is still listed under the id it came
    // with; the messages leave the same thread in the Inbox.
    let in_folder = |folder: &str| {
        crate::mail_model::thread_id_in_folder(&thread_id, folder)
            .ok_or_else(|| "invalid thread_id".to_string())
    };
    let (source_thread_id, moved_thread_id) = if in_place {
        (in_folder(&source_folder)?, thread_id.clone())
    } else {
        (thread_id.clone(), in_folder(&target_folder)?)
    };
    let parsed = ParsedThreadId {
        folder: source_folder,
        ..parsed
    };
    let uids = with_mobile_db(data_dir, |conn| cached_thread_uids(&conn, &parsed))?;
    if uids.is_empty() {
        let thread_id = if in_place {
            &moved_thread_id
        } else {
            &thread_id
        };
        return Ok(crate::mail_model::archive_result(
            json!({ "ok": true, "moved": 0 }),
            &target_folder,
            thread_id,
            in_place,
        ));
    }
    let write_check = || mobile_write_check(&engine, &[&parsed.account]);
    let request = json!({
        "account": parsed.account,
        "folder": parsed.folder,
        "target_folder": target_folder,
        "uids": uids,
    });
    let mut result = crate::ffi::engine_block_on(crate::commands::move_messages_checked(
        &engine,
        &request,
        &write_check,
    ))?;
    if let Some(fields) = result.as_object_mut() {
        fields.remove("target_folder");
    }
    Ok(crate::mail_model::archive_result(
        with_change_id(result, &source_thread_id),
        &target_folder,
        &moved_thread_id,
        in_place,
    ))
}
