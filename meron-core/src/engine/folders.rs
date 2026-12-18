//! Resolving role folders (Sent, Drafts, Archive) from cached folder lists.

use rusqlite::Connection;
use std::sync::Arc;

use crate::{imap, store};

use super::*;

/// Pick the folder filling a special-use role from a cached folder list. The
/// server-advertised RFC 6154 attribute (recorded by the folder LIST sync)
/// wins when present; folders synced before the attribute was recorded — or
/// servers without the extension — fall back to the name heuristic. `exclude`
/// (the folder currently being synced/viewed) never matches, so callers don't
/// handle the same folder twice.
pub(super) fn find_role_folder(
    folders: Vec<imap::Folder>,
    special_use: &str,
    looks_like: impl Fn(&str) -> bool,
    exclude: &str,
) -> Option<String> {
    folders
        .iter()
        .find(|folder| {
            folder.special_use.as_deref() == Some(special_use)
                && !folder.name.eq_ignore_ascii_case(exclude)
        })
        .map(|folder| folder.name.clone())
        .or_else(|| {
            folders
                .into_iter()
                .map(|folder| folder.name)
                .find(|name| looks_like(name) && !name.eq_ignore_ascii_case(exclude))
        })
}

/// The cached Sent mailbox name for `account`, if any — used so a chat-view
/// search reaches the user's own replies (and old mail filed under Sent), not
/// just the inbox. `inbox` is excluded so we never list it twice.
pub fn cached_sent_folder(engine: &Arc<Engine>, account: &str, inbox: &str) -> Option<String> {
    sent_folder_from_db(&engine.db.lock().unwrap(), account, inbox)
}

/// [`cached_sent_folder`] against a plain connection, for callers that hold the
/// store but not the engine (mobile's offline search).
pub fn sent_folder_from_db(conn: &Connection, account: &str, inbox: &str) -> Option<String> {
    find_role_folder(
        store::get_folders(conn, account).ok()?,
        "sent",
        imap::looks_like_sent,
        inbox,
    )
}

/// Which folders a search reads.
///
/// - `SearchScope::Folder`: only `folder`.
/// - `SearchScope::All`: every folder in the account outside Trash and Junk
///   (and flagged/noselect). Where the account has an All Mail (`\All`)
///   mailbox, as Gmail does, a text search reads `folder`, Inbox, Sent and
///   All Mail:
///   All Mail already holds Drafts and every label once, and searching each
///   label too returned a message once per label it carried. Sent stays in,
///   though All Mail covers it, because it is synced locally while All Mail
///   mostly is not, so cached and offline searches still find sent mail; the
///   Message-ID dedupe drops the All Mail copies.
/// - Queries containing `tag:` always span the whole account (every label)
///   regardless of `scope`, since tags live on the copy they were applied to.
pub fn query_folders(
    conn: &Connection,
    account: &str,
    folder: &str,
    query: &str,
    scope: crate::thread_list::SearchScope,
) -> Vec<String> {
    let tagged = has_tags(query);
    if scope == crate::thread_list::SearchScope::Folder && !tagged {
        return vec![folder.to_string()];
    }
    let known = store::get_folders(conn, account).unwrap_or_default();
    if !tagged
        && let Some(all_mail) = known
            .iter()
            .find(|known| known.special_use.as_deref() == Some("all"))
    {
        let mut folders = vec![folder.to_string()];
        let mut push = |name: String| {
            if !folders
                .iter()
                .any(|known| known.eq_ignore_ascii_case(&name))
            {
                folders.push(name);
            }
        };
        // Inbox ahead of All Mail, so the dedupe keeps a message's Inbox copy
        // and a search from another label labels it Inbox, not All Mail.
        push("INBOX".to_string());
        if let Some(sent) = sent_folder_from_db(conn, account, folder) {
            push(sent);
        }
        push(all_mail.name.clone());
        return folders;
    }
    let mut folders = vec![folder.to_string()];
    folders.extend(
        known
            .into_iter()
            .filter(|known| !known.name.eq_ignore_ascii_case(folder))
            .filter(|known| {
                !matches!(known.role.as_str(), "trash" | "junk")
                    && !matches!(known.special_use.as_deref(), Some("flagged" | "noselect"))
            })
            .map(|known| known.name),
    );
    folders
}

/// The cached Drafts mailbox name for `account`, if any — used so the regular
/// mailbox sync also pulls drafts and replies saved from another client thread
/// into the conversation view straight from the local store. `current` is
/// excluded so we never sync the same folder twice in one pass.
pub fn cached_drafts_folder(engine: &Arc<Engine>, account: &str, current: &str) -> Option<String> {
    let folders = store::get_folders(&engine.db.lock().unwrap(), account).ok()?;
    find_role_folder(folders, "drafts", imap::looks_like_drafts, current)
}

pub fn cached_archive_folder_from_folders(
    folders: Vec<imap::Folder>,
    current: &str,
) -> Option<String> {
    // Gmail advertises All Mail as \All rather than \Archive; either fills the
    // archive role (the live `imap::find_archive_folder` accepts both too, and
    // a localized name defeats the `looks_like_archive` fallback).
    // A real \Archive folder wins over \All, whatever order the folders come
    // in; `imap::find_archive_folder` follows the same rule.
    let by_attr = |attr: &str| {
        folders
            .iter()
            .find(|folder| {
                folder.special_use.as_deref() == Some(attr)
                    && !folder.name.eq_ignore_ascii_case(current)
            })
            .map(|folder| folder.name.clone())
    };
    by_attr("archive")
        .or_else(|| by_attr("all"))
        .or_else(|| find_role_folder(folders, "archive", imap::looks_like_archive, current))
}

/// The account's Archive folder, the same answer on every platform: from the
/// cached folder list, or from the server while nothing is cached yet.
pub async fn archive_folder(engine: &Arc<Engine>, account: &str) -> anyhow::Result<Option<String>> {
    let folders = store::get_folders(&engine.db.lock().unwrap(), account)?;
    if let Some(folder) = cached_archive_folder_from_folders(folders, "") {
        return Ok(Some(folder));
    }
    engine
        .with_read_session(account, |session| {
            Box::pin(async move { imap::find_archive_folder(session).await })
        })
        .await
}

/// Canonicalize folder names so "inbox"/"INBOX" map to one store key + mailbox.
pub fn canon_folder(folder: &str) -> String {
    crate::mail_model::canon_folder(folder)
}

fn has_tags(query: &str) -> bool {
    !crate::search_query::SearchQuery::parse(query)
        .tags
        .is_empty()
}

/// What to read for the custom view `view`: `(cursor key, account, folder,
/// other folders of the view its search covers)`, see [`with_view_folders`].
/// That is each of its folders, except that a search spanning the account
/// ([`query_folders`]) would cover the same mailboxes again from every folder
/// of it. One such search per account is enough, keyed by the account as it
/// stands for all its folders; Trash and Junk are searched only when asked
/// for by name, so those keep their own. A `confined` search (a saved search's)
/// reads the view's folders and nothing else, tags or not: each account's
/// together, Trash and Junk included, so a message in several of them is
/// listed once.
pub fn view_sources(
    conn: &Connection,
    view: &str,
    query: &str,
    scope: crate::thread_list::SearchScope,
    confined: bool,
) -> anyhow::Result<Vec<(String, String, String, Vec<String>)>> {
    let query = query.trim();
    let spans_account = !query.is_empty()
        && (confined || scope == crate::thread_list::SearchScope::All || has_tags(query));
    let mut sources: Vec<(String, String, String, Vec<String>)> = Vec::new();
    for (account, folder) in store::view_folders(conn, view)? {
        let key = crate::unified::folder_key(&account, &folder);
        // Local folders have no server to spare.
        if spans_account && account != store::LOCAL_ACCOUNT_ID {
            let first = sources.iter_mut().find(|source| source.1 == account);
            let Some((_, _, _, covered)) = first else {
                sources.push((account.clone(), account, folder, Vec::new()));
                continue;
            };
            if confined
                || !store::get_folders(conn, &account)?.iter().any(|known| {
                    known.name.eq_ignore_ascii_case(&folder)
                        && matches!(known.role.as_str(), "trash" | "junk")
                })
            {
                covered.push(canon_folder(&folder));
                continue;
            }
        }
        sources.push((key, account, folder, Vec::new()));
    }
    Ok(sources)
}

/// The folders of one search of a view's account: those of [`query_folders`]
/// and the view's others (`view_folders` of `params`), right after the first.
/// With an All Mail mailbox `query_folders` names no other label, and what is
/// cached of those may not be cached of All Mail.
pub fn with_view_folders(mut folders: Vec<String>, params: &serde_json::Value) -> Vec<String> {
    let others = params["view_folders"].as_array().into_iter().flatten();
    let others: Vec<String> = others
        .filter_map(serde_json::Value::as_str)
        .filter(|other| !folders.first().is_some_and(|first| first == other))
        .map(str::to_string)
        .collect();
    folders.retain(|folder| !others.contains(folder));
    let at = folders.len().min(1);
    folders.splice(at..at, others);
    folders
}

#[cfg(test)]
mod query_folder_tests {
    use super::*;
    use crate::test_support::TempDir;
    use crate::thread_list::SearchScope;

    #[test]
    fn a_view_searches_each_account_once_but_trash_by_name() {
        let dir = TempDir::new("vs");
        let conn = store::open_at(dir.join("meron.db")).unwrap();
        conn.execute(
            "INSERT INTO accounts(id, engine, provider, display_name, config, created_at, updated_at, sort_order)
             VALUES('a', 'imap', 'custom', 'A', '{}', 0, 0, 0)",
            [],
        )
        .unwrap();
        for folder in ["One", "Two", "Trash"] {
            store::ensure_folder(&conn, "a", folder).unwrap();
        }
        let folders = ["One", "Two", "Trash"]
            .map(|folder| serde_json::json!({ "accountId": "a", "folderId": folder }));
        store::setting_set(
            &conn,
            store::CUSTOM_VIEWS_KEY,
            &serde_json::json!([{ "id": "v", "name": "View", "folders": folders }]),
        )
        .unwrap();
        let keys = |query, scope| {
            view_sources(&conn, "v", query, scope, false)
                .unwrap()
                .into_iter()
                .map(|(key, _, folder, _)| (key, folder))
                .collect::<Vec<_>>()
        };
        let pair = |key: &str, folder: &str| (key.to_string(), folder.to_string());
        let each = [
            pair("a\nOne", "One"),
            pair("a\nTwo", "Two"),
            pair("a\nTrash", "Trash"),
        ];
        let once = [pair("a", "One"), pair("a\nTrash", "Trash")];
        assert_eq!(keys("", SearchScope::All), each);
        assert_eq!(keys("plain", SearchScope::Folder), each);
        assert_eq!(keys("plain", SearchScope::All), once);
        assert_eq!(keys("tag:todo", SearchScope::Folder), once);

        // The one search still reads the labels it stands for.
        let sources = view_sources(&conn, "v", "plain", SearchScope::All, false).unwrap();
        assert_eq!(sources[0].3, ["Two"]);
        let gmail = ["One", "INBOX", "Sent", "All Mail"].map(str::to_string);
        let params = serde_json::json!({ "view_folders": sources[0].3 });
        assert_eq!(
            with_view_folders(gmail.to_vec(), &params),
            ["One", "Two", "INBOX", "Sent", "All Mail"]
        );
        assert_eq!(
            with_view_folders(gmail.to_vec(), &serde_json::json!({})),
            gmail
        );
    }

    #[test]
    fn scope_controls_folder_vs_all_and_tags_always_span_the_account() {
        let dir = TempDir::new("qf");
        let conn = store::open_at(dir.join("meron.db")).unwrap();
        for folder in ["INBOX", "Archive", "Projects", "Sent", "Trash", "Junk"] {
            store::ensure_folder(&conn, "a", folder).unwrap();
            store::upsert_messages(
                &conn,
                "a",
                folder,
                &[imap::MessageHeader {
                    uid: 1,
                    subject: "Fictional project".to_string(),
                    ..Default::default()
                }],
            )
            .unwrap();
        }
        store::upsert_folders(
            &conn,
            "a",
            &[
                imap::Folder {
                    name: "Sent".to_string(),
                    special_use: Some("sent".to_string()),
                    ..Default::default()
                },
                imap::Folder {
                    name: "Parent".to_string(),
                    special_use: Some("noselect".to_string()),
                    ..Default::default()
                },
            ],
        )
        .unwrap();

        // All-folders scope from INBOX spans the account outside Trash/Junk/noselect.
        let folders = query_folders(&conn, "a", "INBOX", "fictional", SearchScope::All);
        assert_eq!(folders, ["INBOX", "Archive", "Projects", "Sent"]);
        let hits =
            store::search_messages_in_folders(&conn, "a", &folders, "fictional", 10, None).unwrap();
        let mut hit_folders = hits.into_iter().map(|hit| hit.folder).collect::<Vec<_>>();
        hit_folders.sort();
        assert_eq!(hit_folders, ["Archive", "INBOX", "Projects", "Sent"]);

        // All-folders scope from another folder puts that folder first and spans the rest.
        let folders = query_folders(&conn, "a", "Projects", "fictional", SearchScope::All);
        assert_eq!(folders, ["Projects", "Archive", "INBOX", "Sent"]);

        // Folder scope searches ONLY that folder (no Sent, no other folders).
        assert_eq!(
            query_folders(&conn, "a", "INBOX", "fictional", SearchScope::Folder),
            ["INBOX"]
        );
        assert_eq!(
            query_folders(&conn, "a", "Projects", "plain", SearchScope::Folder),
            ["Projects"]
        );

        // Tag searches always span the whole account regardless of scope.
        let mut folders = query_folders(&conn, "a", "INBOX", "tag:todo", SearchScope::All);
        assert_eq!(folders.remove(0), "INBOX");
        assert_eq!(folders, ["Archive", "Projects", "Sent"]);

        let mut folders = query_folders(&conn, "a", "Projects", "tag:todo", SearchScope::Folder);
        assert_eq!(folders.remove(0), "Projects");
        assert_eq!(folders, ["Archive", "INBOX", "Sent"]);
    }

    #[test]
    fn all_mail_account_uses_folder_sent_and_all_mail_for_all_scope_only() {
        let dir = TempDir::new("qf");
        let conn = store::open_at(dir.join("meron.db")).unwrap();
        let folder = |name: &str, special_use: Option<&str>| imap::Folder {
            name: name.to_string(),
            special_use: special_use.map(str::to_string),
            ..Default::default()
        };
        store::upsert_folders(
            &conn,
            "g",
            &[
                folder("INBOX", None),
                folder("[Gmail]/All Mail", Some("all")),
                folder("[Gmail]/Sent Mail", Some("sent")),
                folder("[Gmail]/Trash", Some("trash")),
                folder("Projects", None),
            ],
        )
        .unwrap();
        let hit = |uid: u32| imap::MessageHeader {
            uid,
            subject: "Fictional launch".to_string(),
            message_id: "<launch@example.com>".to_string(),
            date: 1_700_000_000,
            ..Default::default()
        };
        for (name, uid) in [("INBOX", 7), ("[Gmail]/All Mail", 40), ("Projects", 3)] {
            store::upsert_messages(&conn, "g", name, &[hit(uid)]).unwrap();
        }

        let folders = query_folders(&conn, "g", "INBOX", "launch", SearchScope::All);
        assert_eq!(folders, ["INBOX", "[Gmail]/Sent Mail", "[Gmail]/All Mail"]);
        let mut hits =
            store::search_messages_in_folders(&conn, "g", &folders, "launch", 10, None).unwrap();
        assert_eq!(hits.len(), 2);
        store::dedupe_search_hits(&mut hits, &folders);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].folder, "INBOX");

        // All scope from a non-Inbox label keeps that label first, then Inbox
        // ahead of All Mail, so the dedupe keeps the Inbox copy over All Mail.
        let folders = query_folders(&conn, "g", "Projects", "launch", SearchScope::All);
        assert_eq!(
            folders,
            ["Projects", "INBOX", "[Gmail]/Sent Mail", "[Gmail]/All Mail"]
        );
        let folders = query_folders(&conn, "g", "[Gmail]/Sent Mail", "launch", SearchScope::All);
        assert_eq!(folders, ["[Gmail]/Sent Mail", "INBOX", "[Gmail]/All Mail"]);
        let mut hits =
            store::search_messages_in_folders(&conn, "g", &folders, "launch", 10, None).unwrap();
        store::dedupe_search_hits(&mut hits, &folders);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].folder, "INBOX");

        // Folder scope on a Gmail account reads ONLY that folder.
        assert_eq!(
            query_folders(&conn, "g", "INBOX", "launch", SearchScope::Folder),
            ["INBOX"]
        );
        assert_eq!(
            query_folders(&conn, "g", "Projects", "launch", SearchScope::Folder),
            ["Projects"]
        );

        // Sent is synced locally while All Mail mostly is not, so a sent
        // message cached only under Sent is still found offline.
        let sent = imap::MessageHeader {
            uid: 12,
            subject: "Fictional launch notes".to_string(),
            message_id: "<notes@example.com>".to_string(),
            date: 1_700_000_100,
            ..Default::default()
        };
        store::upsert_messages(&conn, "g", "[Gmail]/Sent Mail", &[sent]).unwrap();
        let folders = query_folders(&conn, "g", "INBOX", "launch", SearchScope::All);
        let mut hits =
            store::search_messages_in_folders(&conn, "g", &folders, "launch", 10, None).unwrap();
        store::dedupe_search_hits(&mut hits, &folders);
        let found = hits
            .iter()
            .map(|hit| hit.folder.as_str())
            .collect::<Vec<_>>();
        assert_eq!(found, ["[Gmail]/Sent Mail", "INBOX"]);

        // The first live search can find All Mail after the caller resolved
        // an Inbox-only scope; its copy still gives way to the Inbox one.
        let mut hits =
            store::search_messages_in_folders(&conn, "g", &folders, "launch", 10, None).unwrap();
        hits.retain(|hit| hit.message_id == "<launch@example.com>");
        store::dedupe_search_hits(&mut hits, &["INBOX".to_string()]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].folder, "INBOX");

        // A tag lives on the copy it was put on, so tag searches keep every label,
        // even when scope is Folder.
        let folders = query_folders(&conn, "g", "INBOX", "tag:todo", SearchScope::Folder);
        assert_eq!(
            folders,
            ["INBOX", "Projects", "[Gmail]/All Mail", "[Gmail]/Sent Mail"]
        );
    }
}
