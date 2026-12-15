//! Moving mail as the frontend asks: `mail.delete`, `mail.move`, `mail.copy`
//! and `mail.archive`, by thread id (`thread_id`), optionally narrowed to
//! some of its messages (`message_ids`). The work is `placement`'s.

use serde_json::{Value, json};
use std::sync::Arc;

use super::marks::{message_uid, parse_uid, selection};
use super::placement;
use super::read::{Target, mail_target, target};
use super::str_param;
use crate::engine::Engine;
use crate::mail_model::format_thread_id;

/// What a thread id names for a change of place.
enum Place {
    /// A feed's: feeds keep their items where they are.
    Feed,
    /// Mail: its account and folder, and what to name it by.
    Mail {
        account: String,
        folder: String,
        whole: Whole,
    },
    /// Nothing: an id that names no mail.
    Nothing,
}

/// A thread by its key, or a single message by its uid.
enum Whole {
    Thread(String),
    Message(u32),
}

impl Whole {
    /// Its key as `format_thread_id` reads it.
    fn key(&self) -> String {
        match self {
            Whole::Thread(key) => key.clone(),
            Whole::Message(uid) => format!("uid:{uid}"),
        }
    }
}

fn place(thread_id: &str) -> Place {
    // Feed ids are minted for feed accounts (`rss-…`) alone: under a mail
    // account it is a mail folder that happens to be called `rss`.
    if thread_id.starts_with("rss-") && matches!(target(thread_id), Some(Target::Feed)) {
        return Place::Feed;
    }
    match mail_target(thread_id) {
        Some(Target::Thread {
            account,
            folder,
            key,
        }) => Place::Mail {
            account,
            folder,
            whole: Whole::Thread(key),
        },
        // A single message's uid is digits only, as in message ids.
        Some(Target::Message {
            account, folder, ..
        }) => match thread_id.rsplit('#').next().and_then(parse_uid) {
            Some(uid) => Place::Mail {
                account,
                folder,
                whole: Whole::Message(uid),
            },
            None => Place::Nothing,
        },
        _ => Place::Nothing,
    }
}

/// The messages a request names, under the core's names: `uids` when it
/// names some (None when it names messages but none could be read: then
/// nothing is meant, never the whole thread), else the thread's key or uid.
fn selected(params: &Value, thread_id: &str, whole: &Whole) -> Option<Value> {
    let (names_messages, message_ids) = selection(params);
    if names_messages {
        let prefix = format!("{thread_id}#");
        let uids: Vec<u32> = message_ids
            .iter()
            .filter_map(|id| message_uid(id, &prefix))
            .collect();
        return (!uids.is_empty()).then(|| json!({ "uids": uids }));
    }
    Some(match whole {
        Whole::Thread(key) => json!({ "thread_key": key }),
        Whole::Message(uid) => json!({ "uid": uid }),
    })
}

fn with(mut request: Value, more: Value) -> Value {
    if let (Some(request), Value::Object(more)) = (request.as_object_mut(), more) {
        request.extend(more);
    }
    request
}

/// `mail.delete`: to Trash, from the folder the thread is viewed in
/// (`folder`, when it is not the thread's own). The answer names where the
/// thread is now (`thread_id`) when it went to Trash.
pub(super) async fn delete(engine: &Arc<Engine>, params: &Value) -> anyhow::Result<Value> {
    let thread_id = str_param(params, "thread_id");
    if thread_id.is_empty() {
        return Ok(json!({ "ok": true }));
    }
    let (account, folder, whole) = match place(thread_id) {
        Place::Feed => anyhow::bail!("feed items cannot be moved to trash"),
        Place::Nothing => return Ok(json!({ "ok": true, "deleted": 0 })),
        Place::Mail {
            account,
            folder,
            whole,
        } => (account, folder, whole),
    };
    let folder = match str_param(params, "folder") {
        "" => folder,
        viewed => viewed.to_string(),
    };
    let Some(selected) = selected(params, thread_id, &whole) else {
        return Ok(json!({ "ok": true, "deleted": 0 }));
    };
    let request = with(json!({ "account": account, "folder": folder }), selected);
    let mut result = placement::delete_messages(engine, &request).await?;
    name_in_trash(&mut result, &account, &whole);
    Ok(result)
}

/// Names the thread where a delete put it (`thread_id`), when it went to
/// Trash (`trash`): the same thread, or branch, or message, there.
fn name_in_trash(result: &mut Value, account: &str, whole: &Whole) {
    if let Some(trash) = result
        .get("trash")
        .and_then(Value::as_str)
        .map(str::to_string)
        && !trash.is_empty()
    {
        result["thread_id"] = json!(format_thread_id(account, &trash, &whole.key()));
    }
}

/// `mail.move`: to `target_folder_id`, of `target_account_id` when given.
pub(super) async fn move_to(engine: &Arc<Engine>, params: &Value) -> anyhow::Result<Value> {
    let thread_id = str_param(params, "thread_id");
    let target_folder = str_param(params, "target_folder_id");
    let target_account = str_param(params, "target_account_id");
    if thread_id.is_empty() || target_folder.is_empty() {
        return Ok(json!({ "ok": true }));
    }
    let (account, folder, whole) = match place(thread_id) {
        Place::Feed => anyhow::bail!("feed items cannot be moved between folders"),
        Place::Nothing => return Ok(json!({ "ok": true })),
        Place::Mail {
            account,
            folder,
            whole,
        } => (account, folder, whole),
    };
    let same_account = target_account.is_empty() || target_account == account;
    if same_account && canon(&folder) == canon(target_folder) {
        return Ok(json!({ "ok": true, "moved": 0 }));
    }
    let Some(selected) = selected(params, thread_id, &whole) else {
        return Ok(json!({ "ok": true, "moved": 0 }));
    };
    let mut request = json!({
        "account": account,
        "folder": folder,
        "target_folder": target_folder,
    });
    if !target_account.is_empty() {
        request["target_account"] = json!(target_account);
    }
    placement::move_messages(engine, &with(request, selected)).await
}

/// `mail.copy`: to `target_folder_id` of `target_account_id`. A whole
/// thread's answer names its copy (`target_thread_id`).
pub(super) async fn copy(engine: &Arc<Engine>, params: &Value) -> anyhow::Result<Value> {
    let thread_id = str_param(params, "thread_id");
    let target_folder = str_param(params, "target_folder_id");
    let target_account = str_param(params, "target_account_id");
    if thread_id.is_empty() || target_account.is_empty() || target_folder.is_empty() {
        return Ok(json!({ "ok": true }));
    }
    let (account, folder, whole) = match place(thread_id) {
        Place::Feed => anyhow::bail!("feed items cannot be copied between folders"),
        Place::Nothing => return Ok(json!({ "ok": true })),
        Place::Mail {
            account,
            folder,
            whole,
        } => (account, folder, whole),
    };
    let Some(selected) = selected(params, thread_id, &whole) else {
        return Ok(json!({ "ok": true, "copied": 0 }));
    };
    let names_messages = selected.get("uids").is_some();
    let request = with(
        json!({
            "account": account,
            "folder": folder,
            "target_account": target_account,
            "target_folder": target_folder,
        }),
        selected,
    );
    let mut result = placement::copy_messages(engine, &request).await?;
    if let (false, Whole::Thread(key)) = (names_messages, &whole)
        && let Some(result) = result.as_object_mut()
    {
        result.insert(
            "target_thread_id".into(),
            json!(format_thread_id(target_account, target_folder, key)),
        );
    }
    Ok(result)
}

/// `mail.archive`: the core decides what archiving means where the thread
/// is viewed (`mail_model::archive_plan`), from the Archive folder too.
pub(super) async fn archive(engine: &Arc<Engine>, params: &Value) -> anyhow::Result<Value> {
    let thread_id = str_param(params, "thread_id");
    if thread_id.is_empty() {
        return Ok(json!({ "ok": true }));
    }
    let (account, folder, whole) = match place(thread_id) {
        Place::Feed => anyhow::bail!("feed items cannot be archived"),
        Place::Nothing => return Ok(json!({ "ok": true })),
        Place::Mail {
            account,
            folder,
            whole,
        } => (account, folder, whole),
    };
    let named = match whole {
        Whole::Thread(key) => json!({ "thread_key": key }),
        Whole::Message(uid) => json!({ "uid": uid }),
    };
    let request = with(json!({ "account": account, "folder": folder }), named);
    placement::archive_messages(engine, &request).await
}

/// A folder as thread ids spell it: the inbox in any case is `INBOX`.
fn canon(folder: &str) -> &str {
    if folder.eq_ignore_ascii_case("inbox") {
        "INBOX"
    } else {
        folder
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeds_are_feed_accounts_own() {
        assert!(matches!(place("rss-news#rss#feed-garden"), Place::Feed));
        // A mail folder called `rss`.
        assert!(matches!(
            place("grace@example.org#rss#t.YWJj"),
            Place::Mail { whole: Whole::Thread(ref key), .. } if key == "abc"
        ));
        for id in [
            "nonsense",
            "grace@example.org#INBOX#0",
            "grace@example.org#INBOX#+5",
        ] {
            assert!(matches!(place(id), Place::Nothing), "{id}");
        }
    }

    #[test]
    fn a_branch_key_passes_through() {
        let id = "acc#INBOX#t.azEjVG9kbw"; // k1#Todo
        let Place::Mail { whole, .. } = place(id) else {
            panic!("not mail");
        };
        assert_eq!(
            selected(&json!({}), id, &whole),
            Some(json!({ "thread_key": "k1#Todo" }))
        );
        let mut deleted = json!({ "ok": true, "deleted": 2, "trash": "Trash" });
        name_in_trash(&mut deleted, "acc", &whole);
        assert_eq!(deleted["thread_id"], "acc#Trash#t.azEjVG9kbw");
        let mut message = json!({ "ok": true, "trash": "Trash" });
        name_in_trash(&mut message, "acc", &Whole::Message(7));
        assert_eq!(message["thread_id"], "acc#Trash#7");
        let mut permanent = json!({ "ok": true, "permanent": true });
        name_in_trash(&mut permanent, "acc", &whole);
        assert!(permanent.get("thread_id").is_none());
    }

    #[test]
    fn unreadable_message_ids_name_nothing() {
        let whole = Whole::Thread("k".into());
        let id = "grace@example.org#INBOX#t.aw";
        assert_eq!(
            selected(&json!({ "message_ids": ["bogus"] }), id, &whole),
            None
        );
        assert_eq!(
            selected(&json!({ "message_ids": [""] }), id, &whole),
            Some(json!({ "thread_key": "k" }))
        );
        assert_eq!(
            selected(
                &json!({ "message_ids": [format!("{id}#7"), "grace@example.org#INBOX#8"] }),
                id,
                &whole
            ),
            Some(json!({ "uids": [7, 8] }))
        );
    }
}
