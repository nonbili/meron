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
    /// A saved search: the view lists only its folders' mail that matches.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub query: String,
    /// `person`: the view lists the people of one-to-one mail, each with all
    /// of it exchanged with them, rather than threads. `personAccount` lists them once
    /// for each account, with the mail in it. Empty lists threads. Any other
    /// value is a newer version's, kept so an edit by the core doesn't drop it.
    #[serde(default, rename = "groupBy", skip_serializing_if = "String::is_empty")]
    pub group_by: String,
    /// What a view that lists people takes in of senders never written to,
    /// beyond personal mail: `automated` and `newsletters` (see
    /// [`super::Listing`]). Others are a newer version's, and kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
    /// The view's own image on the side rail, a desktop media path. Kept here
    /// only so an edit by the core doesn't drop it.
    #[serde(
        default,
        rename = "avatarUrl",
        skip_serializing_if = "String::is_empty"
    )]
    pub avatar_url: String,
}

impl CustomView {
    /// Whether it lists people rather than threads. A saved search lists the
    /// mail that matches, whatever else is set.
    pub fn lists_people(&self) -> bool {
        (self.group_by == "person" || self.keeps_accounts_apart()) && self.query.trim().is_empty()
    }

    /// Whether it lists someone once for each account.
    pub fn keeps_accounts_apart(&self) -> bool {
        self.group_by == "personAccount"
    }

    /// How it lists people.
    pub fn listing(&self) -> super::Listing {
        let includes = |kind: &str| self.include.iter().any(|included| included == kind);
        super::Listing {
            apart: self.keeps_accounts_apart(),
            automated: includes("automated"),
            newsletters: includes("newsletters"),
        }
    }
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
        .ok_or_else(|| anyhow::anyhow!("This smart folder no longer exists"))?;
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

/// The saved query of view `id`, '' when it lists all its folders hold.
pub fn view_query(conn: &Connection, id: &str) -> Result<String> {
    Ok(custom_views(conn)?
        .into_iter()
        .find(|view| view.id == id)
        .map(|view| view.query.trim().to_string())
        .unwrap_or_default())
}

/// What a view with the saved query `saved` is read with when searched for
/// `query`, as a Kanban saved search column is: each side of an `AND` must
/// match on its own, and the search starts a line no quote or group left open
/// in the saved query reaches into. A leading `OR` would be a stray word there.
pub fn narrow_view_query(saved: &str, query: &str) -> String {
    let saved = saved.trim();
    let mut extra = query.trim();
    if saved.is_empty() {
        return extra.to_string();
    }
    while let Some(rest) = extra.strip_prefix("OR") {
        if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
            break;
        }
        extra = rest.trim_start();
    }
    if extra.is_empty() {
        saved.to_string()
    } else {
        format!("{saved}\nAND {extra}")
    }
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

/// Rewrite the `tag:` terms of saved searches for a renamed tag.
pub fn rename_view_tags(conn: &Connection, tag: &str, to: &str) -> Result<()> {
    edit_views(conn, |views| {
        for view in views.iter_mut().filter(|view| !view.query.is_empty()) {
            view.query = crate::search_query::rename_tag_terms(&view.query, tag, to);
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
    fn a_view_keeps_its_query_through_upkeep() {
        let conn = db(
            json!([{ "id": "v1", "name": "Boss", "query": " from:boss ", "folders": [
                { "accountId": "a@example.com", "folderId": "INBOX/one" },
            ]}]),
        );
        let pairs = [("INBOX/one".to_string(), "INBOX/two".to_string())];
        rename_view_folders(&conn, "a@example.com", &pairs).unwrap();
        assert_eq!(view_query(&conn, "v1").unwrap(), "from:boss");
        assert_eq!(view_query(&conn, "gone").unwrap(), "");
        // A plain view writes no query field.
        let conn = sample();
        rename_view_folders(&conn, "a@example.com", &pairs).unwrap();
        let raw: String = conn
            .query_row("SELECT value FROM settings", [], |row| row.get(0))
            .unwrap();
        assert!(!raw.contains("query"));
    }

    #[test]
    fn a_view_keeps_its_image_through_upkeep() {
        let conn = db(
            json!([{ "id": "v1", "name": "Boss", "avatarUrl": "/media/avatars/v1/a.png", "folders": [
                { "accountId": "a@example.com", "folderId": "INBOX/one" },
            ]}]),
        );
        let pairs = [("INBOX/one".to_string(), "INBOX/two".to_string())];
        rename_view_folders(&conn, "a@example.com", &pairs).unwrap();
        assert_eq!(
            custom_views(&conn).unwrap()[0].avatar_url,
            "/media/avatars/v1/a.png"
        );
        let raw: String = conn
            .query_row("SELECT value FROM settings", [], |row| row.get(0))
            .unwrap();
        assert!(raw.contains("\"avatarUrl\""));
    }

    #[test]
    fn a_saved_search_follows_a_tag_rename() {
        let conn = db(json!([
            { "id": "v1", "name": "Paid", "query": "tag:old from:a", "folders": [] },
            { "id": "v2", "name": "Plain", "folders": [] },
        ]));
        rename_view_tags(&conn, "old", "new").unwrap();
        assert_eq!(view_query(&conn, "v1").unwrap(), "tag:new from:a");
        assert_eq!(view_query(&conn, "v2").unwrap(), "");
    }

    #[test]
    fn a_search_narrows_a_saved_query() {
        assert_eq!(
            narrow_view_query("from:boss", " budget "),
            "from:boss\nAND budget"
        );
        assert_eq!(narrow_view_query("from:boss", "  "), "from:boss");
        assert_eq!(narrow_view_query("", " budget "), "budget");
        assert_eq!(
            narrow_view_query("from:boss", "OR OR paid"),
            "from:boss\nAND paid"
        );
        assert_eq!(
            narrow_view_query("from:boss", "ORDER"),
            "from:boss\nAND ORDER"
        );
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
