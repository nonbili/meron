//! Folder management and whole-folder commands: `mail.folderCreate`,
//! `mail.folderDelete`, `mail.folderRename`, `mail.folderSetNotify`,
//! `mail.emptyFolder`, `mail.markAllRead`, and `mail.starredItems`, with
//! the core functions the sidecar's `folders.*`, `messages.emptyFolder`,
//! `messages.markAllRead*`, `rss.markAllRead` and `starred.items` are.
//!
//! Each core function serves mail accounts, feed accounts (whose folders
//! are names their feeds are filed under) and local folders alike.

use serde_json::{Value, json};
use std::sync::Arc;

use super::folders::Folder;
use super::{
    BeforeWrite, CommandHost, MailFolderCreateParams, MailFolderParams, MailFolderRenameParams,
    MailFolderSetNotifyParams, MailStarredItemsParams,
};
use crate::engine::{Engine, canon_folder};
use crate::mail_model::{self, FolderItem};
use crate::store::{self, LOCAL_ACCOUNT_ID};
use crate::{imap, parse, rss};

pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    command: &str,
    params: &Value,
) -> anyhow::Result<Value> {
    let feeds = |account: &str| account.starts_with("rss-");
    match command {
        "mail.folderCreate" => {
            let p: MailFolderCreateParams = super::parse(command, params)?;
            let (account, name) = (p.account_id.as_str(), p.name.as_str());
            require_account(account)?;
            if name.trim().is_empty() {
                anyhow::bail!("Folder name is required");
            }
            let created =
                create_folder(engine, &json!({ "account": account, "name": name })).await?;
            // A feed folder comes back in the frontend's shape already.
            Ok(if feeds(account) {
                created
            } else {
                shaped(account, &created)
            })
        }
        "mail.folderSetNotify" => {
            let p: MailFolderSetNotifyParams = super::parse(command, params)?;
            let (account, folder) = (p.account_id.as_str(), p.folder_id.as_str());
            require_account(account)?;
            require_folder(folder)?;
            if feeds(account) {
                anyhow::bail!("RSS accounts do not support folders");
            }
            if account == "unified" {
                anyhow::bail!("Pick a single account to change folder notifications");
            }
            let set = set_folder_notify(
                engine,
                host,
                &json!({ "account": account, "folder": folder, "enabled": p.enabled }),
            )?;
            Ok(shaped(account, &set))
        }
        "mail.folderDelete" => {
            let p: MailFolderParams = super::parse(command, params)?;
            let (account, folder) = (p.account_id.as_str(), p.folder_id.as_str());
            require_account(account)?;
            require_folder(folder)?;
            if account == "unified" {
                anyhow::bail!("Pick a single account to delete a folder");
            }
            let deleted = delete_folder(
                engine,
                host,
                &json!({ "account": account, "folder": folder }),
            )
            .await?;
            if feeds(account) {
                return Ok(deleted);
            }
            let mut out = json!({ "ok": true, "folder": folder });
            for key in ["ok", "deleted", "warning", "removed"] {
                if let Some(value) = deleted.get(key) {
                    out[key] = value.clone();
                }
            }
            out["folders"] = shaped(account, &deleted)["folders"].take();
            Ok(out)
        }
        "mail.folderRename" => {
            let p: MailFolderRenameParams = super::parse(command, params)?;
            let (account, folder, name) =
                (p.account_id.as_str(), p.folder_id.as_str(), p.name.as_str());
            require_account(account)?;
            require_folder(folder)?;
            if name.trim().is_empty() {
                anyhow::bail!("Folder name is required");
            }
            if account == "unified" {
                anyhow::bail!("Pick a single account to rename a folder");
            }
            let renamed = rename_folder(
                engine,
                host,
                &json!({ "account": account, "folder": folder, "name": name }),
            )
            .await?;
            if feeds(account) {
                return Ok(renamed);
            }
            let mut out = json!({ "ok": true, "folder": folder });
            if let Some(pairs) = renamed.get("renamed") {
                out["renamed"] = pairs.clone();
            }
            out["folders"] = shaped(account, &renamed)["folders"].take();
            Ok(out)
        }
        "mail.emptyFolder" => {
            let p: MailFolderParams = super::parse(command, params)?;
            let (account, folder) = (p.account_id.as_str(), p.folder_id.as_str());
            // Feed accounts and the unified view have no folder to empty.
            if account.is_empty() || folder.is_empty() || feeds(account) || account == "unified" {
                return Ok(json!({ "ok": true }));
            }
            empty_folder(engine, &json!({ "account": account, "folder": folder })).await
        }
        "mail.markAllRead" => {
            let p: MailFolderParams = super::parse(command, params)?;
            let account = p.account_id.as_str();
            let folder = if p.folder_id.is_empty() {
                "inbox"
            } else {
                &p.folder_id
            };
            if account.is_empty() {
                Ok(json!({ "ok": true }))
            } else if feeds(account) {
                // A feed account has one Inbox: every item is in it.
                mark_feeds_read(engine, &json!({ "account": account }))
            } else if account == "unified" || store::view_id(account).is_some() {
                let request = json!({ "account": account, "folder": folder });
                mark_all_read_unified(engine, &request).await
            } else {
                mark_all_read(engine, &json!({ "account": account, "folder": folder })).await
            }
        }
        "mail.starredItems" => starred_items(engine, params),
        other => anyhow::bail!("unknown command: {other}"),
    }
}

fn require_account(account: &str) -> anyhow::Result<()> {
    if account.is_empty() {
        anyhow::bail!("account_id is required");
    }
    Ok(())
}

fn require_folder(folder: &str) -> anyhow::Result<()> {
    if folder.trim().is_empty() {
        anyhow::bail!("folder_id is required");
    }
    Ok(())
}

/// `answer`'s folder rows as the frontend reads folders, filed under
/// `account`: `{ folders }`.
fn shaped(account: &str, answer: &Value) -> Value {
    let rows = answer["folders"].as_array().map(Vec::as_slice);
    let folders: Vec<Folder> = rows
        .unwrap_or_default()
        .iter()
        .filter_map(|row| Folder::from_item(account, folder_item(row)))
        .collect();
    json!({ "folders": folders })
}

/// A folder row, as the store or a server lists it, read as a folder item.
fn folder_item(row: &Value) -> FolderItem {
    let text = |key: &str| row[key].as_str().unwrap_or_default().to_string();
    FolderItem {
        name: text("name"),
        display_name: text("display_name"),
        role: text("role"),
        special_use: row["special_use"].as_str().map(str::to_string),
        delimiter: text("delimiter"),
        unread: row["unread"].as_u64().unwrap_or_default() as u32,
        notify: row["notify"].as_bool().unwrap_or(false),
        ..Default::default()
    }
}

fn req_str(params: &Value, key: &str) -> anyhow::Result<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("missing string param: {key}"))
}

fn is_feed_account(engine: &Engine, account: &str) -> anyhow::Result<bool> {
    Ok(store::account_engine(&engine.db.lock().unwrap(), account)?.as_deref() == Some("rss"))
}

/// The local folder `p` names (`folder`, or `name`), as local folders are
/// stored.
fn local_folder(p: &Value) -> anyhow::Result<String> {
    let folder = req_str(p, "folder").or_else(|_| req_str(p, "name"))?;
    store::normalize_local_folder_name(&folder)
}

/// Create folder `name` in `account`: `{ folders: [the new folder] }`.
pub async fn create_folder(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    if account == LOCAL_ACCOUNT_ID {
        let archive = engine.host.local_archive(engine)?;
        let folder = store::create_local_folder(&archive.db.lock().unwrap(), &req_str(p, "name")?)?;
        return Ok(json!({ "folders": [folder] }));
    }
    // A feed folder is kept by name, empty until feeds are filed in it.
    if is_feed_account(engine, &account)? {
        let name = req_str(p, "name")?;
        let db = engine.db.lock().unwrap();
        let folder = rss::create_feed_folder(&db, &account, &name)?;
        return Ok(json!({ "folders": [folder] }));
    }
    let (display_name, name) = server_folder_name(p)?;
    engine
        .with_write_session(&account, |session| {
            let name = name.clone();
            Box::pin(async move { imap::create_folder(session, &name).await })
        })
        .await?;
    // The folder as the server has it: its delimiter, without which a later
    // delete or rename would miss what is nested in it, and its name. It is
    // made by now, so failing to list it fails nothing: the next folder sync
    // fills that in.
    let mut listed = engine
        .with_read_session(&account, |session| Box::pin(imap::list_folders(session)))
        .await
        .unwrap_or_default();
    let created = created_folder(&listed, &name).unwrap_or_else(|| {
        listed.push(imap::Folder {
            name,
            display_name,
            delimiter: None,
            ..Default::default()
        });
        listed.len() - 1
    });
    {
        let db = engine.db.lock().unwrap();
        store::upsert_folders(&db, &account, &listed)?;
        // The role the next folder list will give it (the account's only
        // "Trash" is its Trash), so the client need not guess.
        let folder = &mut listed[created];
        folder.role = store::folder_role(&db, &account, &folder.name)?;
    }
    Ok(json!({ "folders": [listed[created]] }))
}

/// Where in `listed`, the server's folders, is the one a CREATE of `name` made. A
/// delimiter `name` ends in is no part of it (RFC 3501, 6.3.3).
fn created_folder(listed: &[imap::Folder], name: &str) -> Option<usize> {
    let exact = listed.iter().position(|folder| folder.name == name);
    exact.or_else(|| {
        listed.iter().position(|folder| {
            let delimiter = folder.delimiter.as_deref().unwrap_or_default();
            !delimiter.is_empty() && name.strip_suffix(delimiter) == Some(folder.name.as_str())
        })
    })
}

/// The folder name `p` asks for, as the user typed it (trimmed) and in the
/// wire form a server is addressed by.
fn server_folder_name(p: &Value) -> anyhow::Result<(String, String)> {
    let display_name = req_str(p, "name")?.trim().to_string();
    if display_name.is_empty() {
        anyhow::bail!("Folder name is required");
    }
    // The user types UTF-8; servers without UTF8=ACCEPT want modified
    // UTF-7, and the wire form is what we store and address it by.
    let name = crate::utf7::encode(&display_name);
    Ok((display_name, name))
}

/// Create folder `name` on `account`'s server, then list the account's
/// folders in the same session and store them all: `{ folders }`, every
/// folder the server lists. For a host that takes the new folder's
/// delimiter and special use from the server rather than guessing them.
/// `before_write` is asked before the server is.
pub async fn create_folder_listed(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let (_, name) = server_folder_name(p)?;
    before_write()?;
    let folders = engine
        .with_write_session(&account, |session| {
            let name = name.clone();
            Box::pin(async move {
                imap::create_folder(session, &name).await?;
                imap::list_folders(session).await
            })
        })
        .await?;
    store::upsert_folders(&engine.db.lock().unwrap(), &account, &folders)?;
    Ok(json!({ "folders": folders }))
}

/// Opt folder `folder` of `account` in to (or, `enabled` false, out of) live
/// sync and new-mail notifications: `{ ok, folders }`. The host starts and
/// stops its watches to match.
pub fn set_folder_notify(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: &Value,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    if account == LOCAL_ACCOUNT_ID {
        anyhow::bail!("Local folders get no new mail to notify about");
    }
    if is_feed_account(engine, &account)? {
        anyhow::bail!("RSS accounts do not support folders");
    }
    let folder = canon_folder(&req_str(p, "folder")?);
    let enabled = p
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| anyhow::anyhow!("missing bool param: enabled"))?;
    let folders = {
        let db = engine.db.lock().unwrap();
        if !store::set_folder_notify(&db, &account, &folder, enabled)? {
            anyhow::bail!("Folder not found: {folder}");
        }
        store::get_folders_for_display(&db, &account)?
    };
    host.folder_notify_changed(&account, &folder, enabled);
    Ok(json!({ "ok": true, "folders": folders }))
}

/// Delete folder `folder` of `account` and everything nested under it:
/// `{ ok, folder, removed, deleted, folders, warning }`. Unrecoverable, so
/// special folders are refused here, whatever the caller checked.
pub async fn delete_folder(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: &Value,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    if account == LOCAL_ACCOUNT_ID {
        let folder = local_folder(p)?;
        let archive = engine.host.local_archive(engine)?;
        let _transfer = engine.archive_transfers.edit(&folder, true)?;
        let media_root = engine.host.media_root();
        let db = archive.db.lock().unwrap();
        let (removed, deleted) = store::delete_local_folder(&db, &folder)?;
        for target in &removed {
            parse::remove_folder_media(&media_root, LOCAL_ACCOUNT_ID, target);
        }
        let folders = store::get_folders_for_display(&db, LOCAL_ACCOUNT_ID)?;
        // Views live in the main store, not the archive.
        drop(db);
        store::forget_view_folders(&engine.db.lock().unwrap(), LOCAL_ACCOUNT_ID, &removed)?;
        return Ok(json!({
            "ok": true,
            "folder": folder,
            "removed": removed,
            "deleted": deleted,
            "folders": folders,
        }));
    }
    // A feed folder goes by leaving its feeds in no folder.
    if is_feed_account(engine, &account)? {
        let folder = req_str(p, "folder").or_else(|_| req_str(p, "name"))?;
        let db = engine.db.lock().unwrap();
        rss::delete_feed_folder(&db, &account, &folder)?;
        return Ok(json!({
            "ok": true,
            "folder": folder,
            "removed": [folder],
            "deleted": 1,
            "folders": rss::folders(&db, &account)?,
            "warning": null,
        }));
    }
    delete_server_folder(engine, host, p, &|| Ok(())).await
}

/// [`delete_folder`] for a folder of a mail account's server, asking
/// `before_write` once the folder is found deletable, before the server.
pub async fn delete_server_folder(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let folder = canon_folder(&req_str(p, "folder").or_else(|_| req_str(p, "name"))?);
    let targets = {
        let db = engine.db.lock().unwrap();
        mail_model::check_folder_deletable(&db, &account, &folder).map_err(anyhow::Error::msg)?;
        mail_model::folder_delete_targets(&db, &account, &folder).map_err(anyhow::Error::msg)?
    };
    before_write()?;
    // EXAMINE is a read-only preflight and may retry on a stale pooled
    // socket. DELETE itself starts only after that succeeds and is never
    // retried.
    let server_result = engine
        .with_preflighted_write_session(
            &account,
            |session| Box::pin(imap::prepare_folder_delete(session)),
            |session| {
                let targets = targets.clone();
                Box::pin(async move { imap::delete_folders(session, &targets).await })
            },
        )
        .await;
    let (removed, warning) = match server_result {
        Ok(removed) => (removed, None),
        Err(err) => match err.downcast::<imap::PartialFolderDelete>() {
            Ok(partial) => {
                let (removed, warning) = partial.into_parts();
                (removed, Some(warning))
            }
            Err(err) => return Err(err),
        },
    };
    let (deleted, folders) = {
        let db = engine.db.lock().unwrap();
        let mut deleted = 0;
        for target in &removed {
            deleted += store::delete_folder(&db, &account, target)?;
        }
        store::forget_view_folders(&db, &account, &removed)?;
        (deleted, store::get_folders_for_display(&db, &account)?)
    };
    // Nothing is left to watch in them.
    host.folders_gone(&account, &removed);
    Ok(json!({
        "ok": warning.is_none(),
        "folder": folder,
        // Every folder that went with it, so the caller can clear the views
        // and caches keyed on a nested folder as well.
        "removed": removed,
        "deleted": deleted,
        "folders": folders,
        "warning": warning,
    }))
}

/// Rename folder `folder` of `account`, and everything nested under it, to
/// `name`, its new full path as the user reads it: `{ ok, folder, renamed,
/// folders }`, `renamed` as `[old, new]` pairs. Special folders are refused
/// here, as for a delete.
pub async fn rename_folder(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: &Value,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    if account == LOCAL_ACCOUNT_ID {
        let folder = local_folder(p)?;
        let archive = engine.host.local_archive(engine)?;
        let _transfer = engine.archive_transfers.edit(&folder, true)?;
        let db = archive.db.lock().unwrap();
        let renamed = store::rename_local_folder(
            &db,
            &folder,
            &req_str(p, "name")?,
            &engine.host.media_root(),
        )?;
        let folders = store::get_folders_for_display(&db, LOCAL_ACCOUNT_ID)?;
        drop(db);
        store::rename_view_folders(&engine.db.lock().unwrap(), LOCAL_ACCOUNT_ID, &renamed)?;
        return Ok(json!({
            "ok": true,
            "folder": folder,
            "renamed": renamed,
            "folders": folders,
        }));
    }
    // A feed folder is renamed by moving its feeds to the new name.
    if is_feed_account(engine, &account)? {
        let folder = req_str(p, "folder")?;
        let name = p.get("name").and_then(Value::as_str).unwrap_or_default();
        let db = engine.db.lock().unwrap();
        let renamed = rss::rename_feed_folder(&db, &account, &folder, name)?;
        return Ok(json!({
            "ok": true,
            "folder": folder,
            "renamed": renamed["renamed"],
            "folders": rss::folders(&db, &account)?,
        }));
    }
    rename_server_folder(engine, host, p, &|| Ok(())).await
}

/// [`rename_folder`] for a folder of a mail account's server, asking
/// `before_write` once the new name is found free, before the server.
pub async fn rename_server_folder(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let folder = canon_folder(&req_str(p, "folder")?);
    // Addressed by its wire form, as `create_folder` stores it.
    let (display_name, name) = server_folder_name(p)?;
    let pairs = {
        let db = engine.db.lock().unwrap();
        mail_model::check_folder_renamable(&db, &account, &folder).map_err(anyhow::Error::msg)?;
        if name == folder {
            return Ok(json!({
                "ok": true,
                "folder": folder,
                "renamed": [],
                "folders": store::get_folders_for_display(&db, &account)?,
            }));
        }
        let delimiter = store::get_folders(&db, &account)?
            .into_iter()
            .find(|item| item.name == folder)
            .and_then(|item| item.delimiter)
            .filter(|delimiter| !delimiter.is_empty());
        if delimiter.is_some_and(|delimiter| name.starts_with(&format!("{folder}{delimiter}"))) {
            anyhow::bail!("A folder cannot be moved inside itself");
        }
        if store::folder_exists(&db, &account, &name)? {
            anyhow::bail!("A folder named {display_name} already exists");
        }
        store::folder_rename_pairs(&db, &account, &folder, &name)?
    };
    before_write()?;
    // EXAMINE is a read-only preflight and may retry on a stale pooled
    // socket. RENAME itself is never retried.
    engine
        .with_preflighted_write_session(
            &account,
            |session| Box::pin(imap::prepare_folder_delete(session)),
            |session| {
                let (folder, name) = (folder.clone(), name.clone());
                Box::pin(async move { imap::rename_folder(session, &folder, &name).await })
            },
        )
        .await?;
    let folders = {
        let db = engine.db.lock().unwrap();
        store::rename_folder(&db, &account, &pairs)?;
        store::get_folders_for_display(&db, &account)?
    };
    // The old names are gone: nothing is left to watch under them.
    let gone: Vec<String> = pairs.iter().map(|(from, _)| from.clone()).collect();
    host.folders_gone(&account, &gone);
    // Pick up what the server made of the new names.
    host.refresh_folders(&account);
    Ok(json!({
        "ok": true,
        "folder": folder,
        // Every folder that moved, so the caller can repoint the views and
        // caches keyed on a nested folder as well.
        "renamed": pairs,
        "folders": folders,
    }))
}

/// Delete every message in folder `folder` of `account` for good, on the
/// server and in the store. Trash and Junk only: the operation is
/// unrecoverable, so no other folder reaches it whatever a caller asks.
pub async fn empty_folder(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    if account == LOCAL_ACCOUNT_ID {
        // Local folders have neither.
        anyhow::bail!("Only Trash and Junk folders can be emptied");
    }
    empty_server_folder(engine, p, &|| Ok(())).await
}

/// [`empty_folder`] for a folder of a mail account's server, asking
/// `before_write` once the folder is found to be Trash or Junk.
pub async fn empty_server_folder(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let folder = canon_folder(&req_str(p, "folder")?);
    let role = store::folder_role(&engine.db.lock().unwrap(), &account, &folder)?;
    if role != "trash" && role != "junk" {
        anyhow::bail!("Only Trash and Junk folders can be emptied");
    }
    before_write()?;
    // Mutating, so it never auto-retries.
    let expunged = engine
        .with_write_session(&account, |session| {
            let folder = folder.clone();
            Box::pin(async move { imap::empty_folder(session, &folder).await })
        })
        .await?;
    let db = engine.db.lock().unwrap();
    let deleted = store::delete_folder_messages(&db, &account, &folder)?;
    mail_model::mutation_result(
        json!({
            "ok": true,
            "deleted": deleted,
            "expunged": expunged,
            "folder": folder,
            "role": role,
        }),
        &db,
        &account,
        "",
        &folder,
        None,
        None,
        None,
        true,
    )
}

/// Mark every message in folder `folder` (INBOX when none) of `account`
/// read: `\Seen` on the server for those unseen, then the whole folder in
/// the store.
pub async fn mark_all_read(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    if account == LOCAL_ACCOUNT_ID {
        let folder = store::canon_local_folder(&req_str(p, "folder").unwrap_or_default());
        let archive = engine.host.local_archive(engine)?;
        let db = archive.db.lock().unwrap();
        let updated = store::set_local_folder_seen(&db, &folder, true)?;
        return mail_model::mutation_result(
            json!({ "ok": true, "updated": updated, "folder": folder }),
            &db,
            &account,
            "",
            &folder,
            None,
            Some(false),
            None,
            false,
        );
    }
    mark_server_folder_read(engine, p, &|| Ok(())).await
}

/// [`mark_all_read`] for a folder of a mail account's server, asking
/// `before_write` when some of its mail is unread, before the server.
pub async fn mark_server_folder_read(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let folder = canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
    let uids = store::get_unseen_uids(&engine.db.lock().unwrap(), &account, &folder)?;
    let _noted = engine.local_flag_writes.writing(&account, &folder, &uids);
    if !uids.is_empty() {
        before_write()?;
        engine
            .with_flag_write_session(
                &account,
                |session| {
                    let folder = folder.clone();
                    Box::pin(async move { imap::prepare_flag_update(session, &folder).await })
                },
                |session| {
                    let uids = uids.clone();
                    Box::pin(async move { imap::store_seen(session, &uids, true).await })
                },
            )
            .await?;
    }
    let db = engine.db.lock().unwrap();
    store::mark_folder_seen(&db, &account, &folder, true)?;
    mail_model::mutation_result(
        json!({ "ok": true, "updated": uids.len(), "folder": folder }),
        &db,
        &account,
        "",
        &folder,
        None,
        Some(false),
        None,
        false,
    )
}

/// [`mark_all_read`] in the folder of role `folder` (`inbox` when none) of
/// every mail account in the unified view: `{ ok, updated, failures }`, an
/// account that failed listed in `failures` while the rest go on. When
/// `account` addresses a custom view, its folders are marked instead.
pub async fn mark_all_read_unified(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let role = req_str(p, "folder").unwrap_or_else(|_| "inbox".to_string());
    let view = p.get("account").and_then(Value::as_str);
    let account_folders = if let Some(view) = view.and_then(store::view_id) {
        let db = engine.db.lock().unwrap();
        // Its folders hold mail the search does not list.
        if !store::view_query(&db, view)?.is_empty() {
            anyhow::bail!("A saved search can't be marked read as a whole");
        }
        store::view_folders(&db, view)?
    } else {
        let db = engine.db.lock().unwrap();
        store::list_accounts(&db)?
            .into_iter()
            .filter(|account| {
                account
                    .get("included_in_unified")
                    .and_then(Value::as_bool)
                    .unwrap_or(true)
            })
            .filter(|account| account.get("auth_type").and_then(Value::as_str) != Some("rss"))
            .filter_map(|account| {
                account
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .map(|account| {
                let folder = store::folder_for_role(&db, &account, &role)?;
                Ok(folder.map(|folder| (account, folder)))
            })
            .collect::<anyhow::Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
    };
    let mut updated = 0_u64;
    let mut failures = Vec::new();
    let mut counts = mail_model::UnreadCounts::default();
    for (account, folder) in account_folders {
        let params = json!({ "account": account, "folder": folder });
        match Box::pin(mark_all_read(engine, &params)).await {
            Ok(result) => {
                updated += result
                    .get("updated")
                    .and_then(Value::as_u64)
                    .unwrap_or_default();
                counts.absorb(mail_model::UnreadCounts::of(&result));
            }
            Err(err) => {
                failures.push(json!({ "account_id": account, "message": format!("{err:#}") }))
            }
        }
    }
    let mut result = json!({
        "ok": failures.is_empty(),
        "updated": updated,
        "failures": failures,
    });
    counts.write(&mut result);
    Ok(result)
}

/// Mark every item of feed account `account` read.
pub fn mark_feeds_read(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let account = req_str(p, "account")?;
    let updated = rss::mark_account_read(&engine.db.lock().unwrap(), &account)?;
    let mut result = json!({ "ok": true, "updated": updated });
    let mut counts = mail_model::UnreadCounts::default();
    counts.add(&account, "inbox", 0);
    counts.write(&mut result);
    Ok(result)
}

/// The Starred view: starred threads of every account, local folders' too,
/// and starred feed items, filtered by `query`, `filter` (`all`, …) and
/// `attachments`, a page of `limit` (200) from `before_cursor`.
pub fn starred_items(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    const MAX: u32 = 2_000;
    let p: MailStarredItemsParams = super::parse("mail.starredItems", p)?;
    let limit = p.limit.unwrap_or(200);
    // Before taking the store lock: opening the local folders reads it.
    let local = local_starred_cards(engine, MAX);
    let db = engine.db.lock().unwrap();
    let mut cards = mail_model::starred_thread_cards(&db, MAX)?;
    cards.extend(local);
    let feeds = rss::starred_items(&db, i64::from(MAX))?;
    Ok(json!(mail_model::starred_page(
        mail_model::starred_items(cards, feeds),
        &p.query,
        p.filter.as_deref().unwrap_or("all"),
        p.attachments,
        limit as usize,
        p.before_cursor.as_deref(),
    )))
}

/// Starred threads kept in local folders; none when there are none, the
/// local folders not opened for it.
fn local_starred_cards(engine: &Arc<Engine>, max: u32) -> Vec<mail_model::ThreadCard> {
    if !engine.host.has_local_folders(engine).unwrap_or(false) {
        return Vec::new();
    }
    let cards = engine
        .host
        .local_archive(engine)
        .and_then(|archive| mail_model::starred_thread_cards(&archive.db.lock().unwrap(), max));
    cards.unwrap_or_else(|err| {
        crate::elog!("meron-core: local starred threads: {err:#}");
        Vec::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_created_folder_is_found_as_the_server_lists_it() {
        let folder = |name: &str, delimiter: Option<&str>| imap::Folder {
            name: name.into(),
            delimiter: delimiter.map(Into::into),
            ..Default::default()
        };
        let listed = [
            folder("Work", Some("/")),
            folder("Work/Invoices", Some("/")),
            folder("Flat", None),
        ];
        assert_eq!(created_folder(&listed, "Work/Invoices"), Some(1));
        assert_eq!(created_folder(&listed, "Work/"), Some(0));
        assert_eq!(created_folder(&listed, "Flat/"), None);
        assert_eq!(created_folder(&listed, "Other"), None);
    }

    /// A folder change answers with the store's rows, nulls and all.
    #[test]
    fn rows_a_change_returns_read_as_folders() {
        let rows = json!({ "folders": [
            { "name": "&ZeVnLIqe-", "display_name": "日本語", "delimiter": null,
              "special_use": null, "role": "", "unread": 0, "notify": true },
            { "name": "Archives", "display_name": "", "delimiter": "/", "role": "",
              "unread": 3, "notify": false },
            { "name": "", "display_name": "Nameless" },
        ] });
        assert_eq!(
            shaped("ada@example.com", &rows),
            json!({ "folders": [
                { "id": "&ZeVnLIqe-", "account_id": "ada@example.com", "name": "日本語",
                  "role": "folder", "delimiter": "", "unread": 0, "notify": true },
                { "id": "Archives", "account_id": "ada@example.com", "name": "Archives",
                  "role": "archive", "delimiter": "/", "unread": 3, "notify": false },
            ] })
        );
    }
}
