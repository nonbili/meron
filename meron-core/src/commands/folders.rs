//! `mail.folderList`.

use serde_json::Value;
use std::sync::Arc;

use super::{CommandHost, bool_param, str_param};
use crate::engine::{Engine, run_db};
use crate::mail_model::FolderItem;
use crate::rss;
use crate::store::{self, LOCAL_ACCOUNT_ID};

/// A folder as the desktop and web frontends read it (`mail.folderList`
/// and the folder commands): `id` is the wire name and `name` the name to
/// show. Mobile reads [`FolderItem`] instead, the same folder with other
/// meanings: there `name` is the wire name and `display_name` the one to
/// show.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Folder {
    /// The wire name, which every other command names the folder by.
    pub id: String,
    pub account_id: String,
    /// The name to show (a [`FolderItem`]'s `display_name`), not the wire
    /// name.
    pub name: String,
    /// `inbox`, `sent`, `drafts`, `trash`, `junk`, `archive`, `all` or
    /// `folder`.
    pub role: String,
    pub delimiter: String,
    pub unread: u32,
    /// The user opted this folder in to live sync and new-mail notifications.
    pub notify: bool,
    /// The RFC 6154 role the server advertises, when it does.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub special_use: String,
}

/// An account's folders as the desktop and web frontends read them; mobile
/// reads a `FolderList` of [`FolderItem`]s.
#[derive(Debug, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Folders {
    pub folders: Vec<Folder>,
}

impl Folder {
    /// `item` for the frontend, filed under the account it was asked for;
    /// none for a folder without a name.
    pub(super) fn from_item(account_id: &str, item: FolderItem) -> Option<Self> {
        if item.name.is_empty() {
            return None;
        }
        let name = if item.display_name.is_empty() {
            item.name.clone()
        } else {
            item.display_name
        };
        let role = if item.role.is_empty() {
            fallback_role(&item.name).to_string()
        } else {
            item.role
        };
        Some(Self {
            id: item.name,
            account_id: account_id.to_string(),
            name,
            role,
            delimiter: item.delimiter,
            unread: item.unread,
            notify: item.notify,
            special_use: item.special_use.unwrap_or_default(),
        })
    }
}

/// The role of a folder the store gave none, by its name.
fn fallback_role(name: &str) -> &'static str {
    if name.eq_ignore_ascii_case("INBOX") {
        return "inbox";
    }
    match name.to_lowercase().as_str() {
        "archive"
        | "archives"
        | "all mail"
        | "inbox.archive"
        | "inbox.archives"
        | "[gmail]/all mail"
        | "[google mail]/all mail" => "archive",
        _ => "folder",
    }
}

/// An account's folders from the store, at once. With `refresh`, a mail
/// account's folder list is also synced in the background.
pub(super) async fn list(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    params: &Value,
) -> anyhow::Result<Value> {
    let account = str_param(params, "account_id").to_string();
    let refresh = bool_param(params, "refresh");
    let items = if account == LOCAL_ACCOUNT_ID {
        // Local folders live in the archive, and never sync.
        let archive = engine.host.local_archive(engine)?;
        run_db(&archive.db, "folders.list", |db| {
            Ok(store::get_folders(db, LOCAL_ACCOUNT_ID)?
                .into_iter()
                .map(|folder| FolderItem::mail(LOCAL_ACCOUNT_ID, folder))
                .collect())
        })
        .await?
    } else {
        let (items, feeds) = read(engine, &account).await?;
        if refresh && !feeds && !account.is_empty() {
            host.refresh_folders(&account);
        }
        items
    };
    let folders = items
        .into_iter()
        .filter_map(|item| Folder::from_item(&account, item))
        .collect();
    Ok(serde_json::to_value(Folders { folders })?)
}

/// An account's folders as the store keeps them, and whether it is a feed
/// account.
pub async fn read(engine: &Arc<Engine>, account: &str) -> anyhow::Result<(Vec<FolderItem>, bool)> {
    let account = account.to_string();
    run_db(&engine.db, "folders.list", move |db| {
        let feeds = store::account_engine(db, &account)?.as_deref() == Some("rss");
        let folders = if feeds {
            rss::folders(db, &account)?
                .iter()
                .map(FolderItem::feed)
                .collect()
        } else {
            store::get_folders(db, &account)?
                .into_iter()
                .map(|folder| FolderItem::mail(&account, folder))
                .collect()
        };
        Ok((folders, feeds))
    })
    .await
}
