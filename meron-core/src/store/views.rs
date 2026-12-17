//! Custom views: named lists of folders, from any accounts, read as one list.
//!
//! Kept as one settings row under the same key on every platform, so a view
//! made on one device syncs to the others.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// Settings row holding the list of custom views.
pub const CUSTOM_VIEWS_KEY: &str = "custom_views";

/// What an account id starts with when it addresses a view: `view:<id>`.
const VIEW_ACCOUNT_PREFIX: &str = "view:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewFolder {
    pub account_id: String,
    pub folder_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomView {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub folders: Vec<ViewFolder>,
}

/// The view id an account id addresses, or `None` for anything else.
pub fn view_id(account: &str) -> Option<&str> {
    account
        .strip_prefix(VIEW_ACCOUNT_PREFIX)
        .filter(|id| !id.is_empty())
}

/// Every view, in the user's order. An unreadable row is an error rather than
/// an empty list, so an edit can't replace views it failed to read.
pub fn custom_views(conn: &Connection) -> Result<Vec<CustomView>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![CUSTOM_VIEWS_KEY],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match raw {
        Some(raw) => serde_json::from_str::<Option<Vec<CustomView>>>(&raw)?.unwrap_or_default(),
        None => Vec::new(),
    })
}

/// The folders view `id` shows, each once, leaving out accounts this device
/// does not have: a synced view can name one that has not arrived yet. Folders
/// the server no longer lists are left out too, but stay in the view: one
/// renamed on another device is missing here until the view follows.
pub fn view_folders(conn: &Connection, id: &str) -> Result<Vec<(String, String)>> {
    let view = custom_views(conn)?
        .into_iter()
        .find(|view| view.id == id)
        .ok_or_else(|| anyhow::anyhow!("This view no longer exists"))?;
    let mut folders = Vec::new();
    for ViewFolder {
        account_id,
        folder_id,
    } in view.folders
    {
        let known = super::account_engine(conn, &account_id)?.is_some() && {
            // Local folders, kept in the archive, have no names here; an
            // account not listed yet has at most its inbox.
            let names = super::folders::folder_names(conn, &account_id)?;
            let inbox = |name: &String| name.eq_ignore_ascii_case("INBOX");
            names.iter().all(inbox) || inbox(&folder_id) || names.contains(&folder_id)
        };
        let folder = (account_id, folder_id);
        if known && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    Ok(folders)
}

/// Upkeep runs inside folder and account changes, which must go through even
/// when the row is unreadable (a newer version's format): it is left as it is.
fn edit_views(conn: &Connection, edit: impl FnOnce(&mut Vec<CustomView>)) -> Result<()> {
    let Ok(before) = custom_views(conn) else {
        return Ok(());
    };
    let mut views = before.clone();
    edit(&mut views);
    if views != before {
        super::setting_set(conn, CUSTOM_VIEWS_KEY, &serde_json::to_value(views)?)?;
    }
    Ok(())
}

/// Point views at the new names of renamed folders (`(old, new)` pairs).
pub fn rename_view_folders(
    conn: &Connection,
    account: &str,
    pairs: &[(String, String)],
) -> Result<()> {
    edit_views(conn, |views| {
        for folder in views.iter_mut().flat_map(|view| &mut view.folders) {
            if folder.account_id != account {
                continue;
            }
            if let Some((_, to)) = pairs.iter().find(|(from, _)| *from == folder.folder_id) {
                folder.folder_id = to.clone();
            }
        }
    })
}

/// Take deleted folders out of every view. A view left empty stays, for the
/// user to fill or delete.
pub fn forget_view_folders(conn: &Connection, account: &str, gone: &[String]) -> Result<()> {
    edit_views(conn, |views| {
        for view in views {
            view.folders
                .retain(|folder| folder.account_id != account || !gone.contains(&folder.folder_id));
        }
    })
}

/// Keep an account's folders in the views when it is about to be removed: views
/// are shared with devices that may still have it, and [`view_folders`] skips
/// them here. They go under the account's address, which is what sync calls it
/// on every device, as nothing is left to translate this device's id by.
pub fn park_view_account(conn: &Connection, account: &str) -> Result<()> {
    let address: Option<String> = conn
        .query_row(
            "SELECT email FROM accounts WHERE id = ?1 AND engine = 'mail'",
            [account],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let address = address.unwrap_or_default().trim().to_lowercase();
    if address.is_empty() {
        return Ok(());
    }
    edit_views(conn, |views| {
        for view in views {
            for folder in &mut view.folders {
                if folder.account_id == account {
                    folder.account_id.clone_from(&address);
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn db(views: serde_json::Value) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        crate::store::setting_set(&conn, CUSTOM_VIEWS_KEY, &views).unwrap();
        conn
    }

    fn folders(conn: &Connection) -> Vec<String> {
        custom_views(conn).unwrap()[0]
            .folders
            .iter()
            .map(|folder| format!("{}/{}", folder.account_id, folder.folder_id))
            .collect()
    }

    fn sample() -> Connection {
        db(json!([{ "id": "v1", "name": "Addresses", "folders": [
            { "accountId": "a@example.com", "folderId": "INBOX/one" },
            { "accountId": "b@example.com", "folderId": "INBOX/one" },
        ]}]))
    }

    #[test]
    fn only_a_view_account_addresses_a_view() {
        assert_eq!(view_id("view:v1"), Some("v1"));
        assert_eq!(view_id("view:"), None);
        assert_eq!(view_id("unified"), None);
    }

    #[test]
    fn views_follow_a_rename_in_that_account_only() {
        let conn = sample();
        let pairs = [("INBOX/one".to_string(), "INBOX/two".to_string())];
        rename_view_folders(&conn, "a@example.com", &pairs).unwrap();
        assert_eq!(
            folders(&conn),
            ["a@example.com/INBOX/two", "b@example.com/INBOX/one"]
        );
    }

    #[test]
    fn deleted_folders_leave_the_view_in_place() {
        let conn = sample();
        forget_view_folders(&conn, "a@example.com", &["INBOX/one".to_string()]).unwrap();
        assert_eq!(folders(&conn), ["b@example.com/INBOX/one"]);
    }

    #[test]
    fn a_removed_accounts_folders_stay_under_its_address() {
        let conn = db(json!([{ "id": "v1", "name": "Addresses", "folders": [
            { "accountId": "device-id", "folderId": "INBOX/one" },
            { "accountId": "local", "folderId": "Kept" },
        ]}]));
        conn.execute_batch(
            "CREATE TABLE accounts (id TEXT PRIMARY KEY, engine TEXT, email TEXT);
             CREATE TABLE folders (account TEXT, name TEXT);
             INSERT INTO accounts VALUES ('device-id', 'mail', 'A@Example.com');",
        )
        .unwrap();
        // Local folders were never set up here, so only the account's are read.
        let read = [("device-id".to_string(), "INBOX/one".to_string())];
        assert_eq!(view_folders(&conn, "v1").unwrap(), read);
        // Gone from the server: not read, yet still in the view.
        conn.execute("INSERT INTO folders VALUES ('device-id', 'Other')", [])
            .unwrap();
        assert!(view_folders(&conn, "v1").unwrap().is_empty());
        assert_eq!(folders(&conn), ["device-id/INBOX/one", "local/Kept"]);
        conn.execute("DELETE FROM folders", []).unwrap();
        park_view_account(&conn, "device-id").unwrap();
        conn.execute("DELETE FROM accounts", []).unwrap();
        assert_eq!(folders(&conn), ["a@example.com/INBOX/one", "local/Kept"]);
        assert!(view_folders(&conn, "v1").unwrap().is_empty());
    }

    #[test]
    fn upkeep_leaves_an_unreadable_row_alone() {
        let conn = db(json!({ "newer": "format" }));
        forget_view_folders(&conn, "a@example.com", &["INBOX".to_string()]).unwrap();
        let raw: String = conn
            .query_row("SELECT value FROM settings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(raw, r#"{"newer":"format"}"#);
        assert!(custom_views(&conn).is_err());
    }
}
