//! Mobile's folder commands: its own checks, error texts and answer shapes
//! (the folder list it decodes, live-watch slots included) on top of the
//! shared command layer's folder functions, which write to the server and
//! settle the store. Mobile refuses a write to an account whose stored
//! credentials need reconnecting before the server is asked.

use super::super::*;
use super::{canon_folder, mobile_write_check};
use crate::mail_model::{FolderItem, FolderList};

pub(crate) fn list_mobile_folders(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_str(params, "account_id")?;
    with_mobile_db(data_dir, |conn| {
        if is_rss_account(&conn, &account_id)? {
            let folders = rss::folders(&conn, &account_id).map_err(|err| format!("{err:#}"))?;
            return Ok(json!(FolderList {
                folders: folders.iter().map(FolderItem::feed).collect(),
            }));
        }
        let folders = store::get_folders(&conn, &account_id).map_err(|err| err.to_string())?;
        let live = store::notify_folder_plan(&conn, &account_id)
            .map_err(|err| err.to_string())?
            .live;
        let folders = folders
            .into_iter()
            .map(|folder| {
                // Opted in and holding one of the account's IDLE slots; the
                // host's live push watches these, core polls the rest.
                let notify_live = live.contains(&folder.name);
                FolderItem {
                    notify_live: Some(notify_live),
                    ..FolderItem::mail(&account_id, folder)
                }
            })
            .collect();
        Ok(json!(FolderList { folders }))
    })
}

/// The shared folder commands' host hooks, as mobile keeps its watches:
/// the rest of what a command host does is for hosts with a frontend to
/// tell, which mobile's dispatch answers instead.
struct MobileFolderHost<'a> {
    data_dir: &'a str,
}

impl crate::commands::CommandHost for MobileFolderHost<'_> {
    /// Not asked for: mobile's next folder sync picks up what a rename made.
    fn refresh_folders(&self, _account: &str) {}
    fn refresh_messages(&self, _account: &str, _folder: &str, _limit: u32) {}
    fn refresh_feeds(&self, _account: &str) {}
    fn fill_thread_gaps(&self, _account: &str, _thread_key: &str) {}
    fn thread_bodies_fetched(&self, _account: &str) -> crate::thread_read::BodiesFetchedHook {
        Box::new(|| {})
    }
    fn sent(&self, _account: String, _raw: Vec<u8>) {}
    fn reads_local_files(&self) -> bool {
        false
    }
    fn outbox_changed(&self) {}
    fn tasks_changed(&self, _command: &str) {}
    fn sync_calendars(&self, _calendars: Option<Vec<String>>) {}
    fn calendar_changed(&self, _command: &str) {}
    fn sync_google_tasks(&self) {}
    fn serves_many_frontends(&self) -> bool {
        false
    }
    fn folder_notify_changed(&self, account: &str, folder: &str, enabled: bool) {
        crate::ffi::sync_foreground_notify_watch(self.data_dir, account, folder, enabled);
    }
    fn folders_gone(&self, account: &str, folders: &[String]) {
        for folder in folders {
            // Nothing is left to watch; a watcher would only fail to SELECT
            // the mailbox and reconnect forever.
            crate::ffi::forget_deleted_folder_watch(account, folder);
        }
        // A folder gone (or renamed, its opt-in kept under the new name) may
        // have freed a live slot.
        if !folders.is_empty() {
            crate::ffi::start_live_notify_watches(self.data_dir, account);
        }
    }
}

fn is_feed_account(data_dir: &str, account_id: &str) -> Result<bool, String> {
    with_mobile_db(data_dir, |conn| is_rss_account(&conn, account_id))
}

/// Mobile's folder list, with `keys` of a shared folder command's answer:
/// how mobile answers a folder change.
fn with_mobile_folders(
    data_dir: &str,
    params: &Value,
    result: &Value,
    keys: &[&str],
) -> Result<Value, String> {
    let mut response = list_mobile_folders(data_dir, params)?;
    for key in keys {
        response[*key] = result[*key].clone();
    }
    Ok(response)
}

/// Opt a folder in to (or out of) background sync and new-mail notifications.
/// Answers with the refreshed folder list, like the other folder mutations.
pub(crate) fn set_mobile_folder_notify(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_str(params, "account_id")?;
    let folder = canon_folder(&req_str(params, "folder_id")?);
    let enabled = params
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| "enabled is required".to_string())?;
    // Mobile's store keeps no local folders to find.
    if account_id == store::LOCAL_ACCOUNT_ID {
        return Err(format!("Folder not found: {folder}"));
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    let request = json!({ "account": account_id, "folder": folder, "enabled": enabled });
    crate::commands::set_folder_notify(&engine, &MobileFolderHost { data_dir }, &request)
        .map_err(|err| format!("{err:#}"))?;
    list_mobile_folders(data_dir, params)
}

/// Create a folder: on the server, which then lists the account's folders
/// (its own delimiter and special use for the new one), or a feed folder.
/// Answers with the refreshed folder list, or the feed folder made.
pub(crate) fn create_mobile_folder(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_str(params, "account_id")?;
    let display_name = req_str(params, "name")?.trim().to_string();
    if display_name.is_empty() {
        return Err("Folder name is required".to_string());
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    let request = json!({ "account": account_id, "name": display_name });
    if is_feed_account(data_dir, &account_id)? {
        let created =
            crate::ffi::engine_block_on(crate::commands::create_folder(&engine, &request))?;
        let folders = created["folders"].as_array().into_iter().flatten();
        return Ok(json!(FolderList {
            folders: folders.map(FolderItem::feed).collect(),
        }));
    }
    let write_check = || mobile_write_check(&engine, &[&account_id]);
    crate::ffi::engine_block_on(crate::commands::create_folder_listed(
        &engine,
        &request,
        &write_check,
    ))?;
    list_mobile_folders(data_dir, params)
}

// Delete a folder and everything nested under it on the server, then drop the
// whole subtree's cache. The special-use gate is re-checked here rather than
// trusted from the caller: the delete takes the folders' mail with it.
pub(crate) fn delete_mobile_folder(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_account_id(params)?;
    const ANSWER: &[&str] = &["ok", "folder", "removed", "deleted", "warning"];
    let host = MobileFolderHost { data_dir };
    if is_feed_account(data_dir, &account_id)? {
        // A feed folder's id is its name, taken as given.
        let request = json!({ "account": account_id, "folder": raw_folder_param(params)? });
        let engine = crate::ffi::engine_for(data_dir)?;
        let result =
            crate::ffi::engine_block_on(crate::commands::delete_folder(&engine, &host, &request))?;
        return with_mobile_folders(data_dir, params, &result, ANSWER);
    }
    let folder = params
        .get("folder_id")
        .or_else(|| params.get("folder"))
        .or_else(|| params.get("name"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(canon_folder)
        .ok_or_else(|| "folder_id is required".to_string())?;
    if account_id == "unified" {
        return Err("Pick a single account to delete a folder".to_string());
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    let write_check = || mobile_write_check(&engine, &[&account_id]);
    let request = json!({ "account": account_id, "folder": folder });
    // Worded as mobile always worded a failed delete: its outermost reason.
    let result = crate::ffi::engine_block_on_anyhow(crate::commands::delete_server_folder(
        &engine,
        &host,
        &request,
        &write_check,
    ))
    .map_err(|err| err.to_string())?;
    with_mobile_folders(data_dir, params, &result, ANSWER)
}

// Rename a folder, and everything nested under it, on the server. `name` is the
// folder's new full path as the user reads it. Special-use folders are refused
// here rather than trusted from the caller, like a delete.
pub(crate) fn rename_mobile_folder(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_account_id(params)?;
    const ANSWER: &[&str] = &["ok", "folder", "renamed"];
    let host = MobileFolderHost { data_dir };
    if is_feed_account(data_dir, &account_id)? {
        let request = json!({
            "account": account_id,
            "folder": raw_folder_param(params)?,
            "name": opt_str(params, "name"),
        });
        let engine = crate::ffi::engine_for(data_dir)?;
        let result =
            crate::ffi::engine_block_on(crate::commands::rename_folder(&engine, &host, &request))?;
        return with_mobile_folders(data_dir, params, &result, ANSWER);
    }
    let folder = params
        .get("folder_id")
        .or_else(|| params.get("folder"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(canon_folder)
        .ok_or_else(|| "folder_id is required".to_string())?;
    let display_name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if display_name.is_empty() {
        return Err("Folder name is required".to_string());
    }
    if account_id == "unified" {
        return Err("Pick a single account to rename a folder".to_string());
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    let write_check = || mobile_write_check(&engine, &[&account_id]);
    let request = json!({ "account": account_id, "folder": folder, "name": display_name });
    let result = crate::ffi::engine_block_on(crate::commands::rename_server_folder(
        &engine,
        &host,
        &request,
        &write_check,
    ))?;
    with_mobile_folders(data_dir, params, &result, ANSWER)
}

pub(crate) fn mark_mobile_folder_all_read(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_account_id(params)?;
    let folder = params
        .get("folder_id")
        .or_else(|| params.get("folder"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(canon_folder)
        .unwrap_or_else(|| "INBOX".to_string());

    if account_id == "unified" {
        let accounts = with_mobile_db(data_dir, |conn| {
            let accounts = store::list_accounts(&conn).map_err(|err| err.to_string())?;
            Ok(json!(
                accounts
                    .into_iter()
                    .filter(|account| account
                        .get("included_in_unified")
                        .and_then(Value::as_bool)
                        .unwrap_or(true))
                    .filter(
                        |account| account.get("auth_type").and_then(Value::as_str) != Some("rss")
                    )
                    .filter_map(|account| account
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string))
                    .collect::<Vec<_>>()
            ))
        })?
        .as_array()
        .cloned()
        .unwrap_or_default();
        let accounts = accounts
            .into_iter()
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect::<Vec<_>>();
        let account_folders = with_mobile_db(data_dir, |conn| {
            let mut resolved = Vec::new();
            for account in accounts {
                if let Some(account_folder) = store::folder_for_role(&conn, &account, &folder)
                    .map_err(|err| err.to_string())?
                {
                    resolved.push((account, account_folder));
                }
            }
            Ok(json!(resolved))
        })?;
        let account_folders = serde_json::from_value::<Vec<(String, String)>>(account_folders)
            .map_err(|err| format!("{err:#}"))?;
        let mut updated = 0_u64;
        let mut failures = Vec::new();
        let mut counts = crate::mail_model::UnreadCounts::default();
        for (account, account_folder) in account_folders {
            let account_params = json!({ "account_id": account, "folder_id": account_folder });
            match mark_mobile_folder_all_read(data_dir, &account_params) {
                Ok(result) => {
                    updated += result
                        .get("updated")
                        .and_then(Value::as_u64)
                        .unwrap_or_default();
                    counts.absorb(crate::mail_model::UnreadCounts::of(&result));
                }
                Err(message) => failures.push(json!({ "account_id": account, "message": message })),
            }
        }
        let mut result = json!({
            "ok": failures.is_empty(),
            "updated": updated,
            "failures": failures,
        });
        counts.write(&mut result);
        return Ok(result);
    }

    if is_feed_account(data_dir, &account_id)? {
        return Ok(json!({ "ok": true, "updated": 0, "rss": true }));
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    let write_check = || mobile_write_check(&engine, &[&account_id]);
    let request = json!({ "account": account_id, "folder": folder });
    crate::ffi::engine_block_on(crate::commands::mark_server_folder_read(
        &engine,
        &request,
        &write_check,
    ))
}

// Permanently delete every message in a folder, server side and in the store.
// Restricted to Trash and Junk, and re-checked here rather than trusting the
// caller: the delete is unrecoverable.
pub(crate) fn empty_mobile_folder(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_account_id(params)?;
    let folder = params
        .get("folder_id")
        .or_else(|| params.get("folder"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(canon_folder)
        .ok_or_else(|| "folder_id is required".to_string())?;
    if account_id == "unified" {
        return Err("Only Trash and Junk folders can be emptied".to_string());
    }

    if is_feed_account(data_dir, &account_id)? {
        return Err("Only Trash and Junk folders can be emptied".to_string());
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    let write_check = || mobile_write_check(&engine, &[&account_id]);
    let request = json!({ "account": account_id, "folder": folder });
    crate::ffi::engine_block_on(crate::commands::empty_server_folder(
        &engine,
        &request,
        &write_check,
    ))
}

/// The folder a folder call names, as given: a feed folder's id is its name.
fn raw_folder_param(params: &Value) -> Result<String, String> {
    params
        .get("folder_id")
        .or_else(|| params.get("folder"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| "folder_id is required".to_string())
}
