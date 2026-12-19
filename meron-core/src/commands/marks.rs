//! `mail.markRead` and `mail.markStarred`: flag a thread, some of its
//! messages, or feed items, on the server first and then in the store.
//!
//! A request that names messages (`message_ids` with any non-blank entry)
//! acts on those messages only. When none of them can be read, nothing is
//! changed: the selection is never widened to the whole thread.
//!
//! [`mark_read`] and [`mark_starred`] are also the sidecar's
//! `messages.markRead` and `messages.markStarred`, which take the core's own
//! parameter names (`account`, `folder`, `thread_key`, `uid`, `uids`).

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

use super::read::{Target, target};
use super::{MailMarkReadParams, MailMarkStarredParams, Selection};
use crate::engine::{Engine, canon_folder, mark_starred_copies};
use crate::store::{self, LOCAL_ACCOUNT_ID};
use crate::{mail_model, rss};

/// Which flag a request sets.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Flag {
    Seen,
    Starred,
}

impl Flag {
    /// A sidecar request's value for it: `seen` or `starred`, true unless
    /// false.
    fn value(self, params: &Value) -> bool {
        let key = match self {
            Flag::Seen => "seen",
            Flag::Starred => "starred",
        };
        params.get(key).and_then(Value::as_bool).unwrap_or(true)
    }
}

/// What the frontend asks to mark: `thread_id`, optionally narrowed to
/// `message_ids` (ids of its messages or feed items) or `item_keys`, and
/// moved to `folder`, the folder the messages are in when it is not the
/// thread's; `value` is the flag's, true unless false.
pub(super) struct MarkRequest {
    flag: Flag,
    thread_id: String,
    value: bool,
    folder: String,
    message_ids: Selection,
    item_keys: Selection,
}

impl From<MailMarkReadParams> for MarkRequest {
    fn from(p: MailMarkReadParams) -> Self {
        Self {
            flag: Flag::Seen,
            thread_id: p.thread_id,
            value: p.seen.unwrap_or(true),
            folder: p.folder,
            message_ids: p.message_ids,
            item_keys: p.item_keys,
        }
    }
}

impl From<MailMarkStarredParams> for MarkRequest {
    fn from(p: MailMarkStarredParams) -> Self {
        Self {
            flag: Flag::Starred,
            thread_id: p.thread_id,
            value: p.starred.unwrap_or(true),
            folder: p.folder,
            message_ids: p.message_ids,
            item_keys: p.item_keys,
        }
    }
}

/// Flag what the frontend names.
pub(super) async fn mark(engine: &Arc<Engine>, request: MarkRequest) -> anyhow::Result<Value> {
    let flag = request.flag;
    let thread_id = request.thread_id.as_str();
    let value = request.value;
    let (names_messages, message_ids) = (request.message_ids.names, &request.message_ids.ids);
    let prefix = format!("{thread_id}#");
    match target(thread_id) {
        // Feed ids are minted for feed accounts (`rss-…`) alone: one under a
        // mail account would flag its cached mail without its server.
        Some(Target::Feed) if !thread_id.starts_with("rss-") => Ok(json!({ "ok": true })),
        Some(Target::Feed) => {
            // Items named by message id, or by key as the mobile protocol
            // names them.
            let (names_items, keys) = (request.item_keys.names, &request.item_keys.ids);
            let item_keys: Vec<String> = message_ids
                .iter()
                .filter_map(|id| id.strip_prefix(&prefix))
                // As mobile reads keys: trimmed, a full id allowed.
                .chain(keys.iter().map(|key| {
                    let key = key.trim();
                    key.strip_prefix(&prefix).unwrap_or(key)
                }))
                .filter(|key| !key.is_empty())
                .map(str::to_string)
                .collect();
            if (names_messages || names_items) && item_keys.is_empty() {
                return Ok(json!({ "ok": true }));
            }
            let db = engine.db.lock().unwrap();
            match (flag, item_keys.is_empty()) {
                (Flag::Seen, true) => rss::mark_thread_read(&db, thread_id, value)?,
                (Flag::Seen, false) => rss::mark_items_read(&db, thread_id, &item_keys, value)?,
                (Flag::Starred, true) => rss::mark_thread_starred(&db, thread_id, value)?,
                (Flag::Starred, false) => {
                    rss::mark_items_starred(&db, thread_id, &item_keys, value)?
                }
            }
            Ok(json!({ "ok": true }))
        }
        // A single message's uid is digits only, as in message ids.
        Some(Target::Message { .. })
            if thread_id.rsplit('#').next().and_then(parse_uid).is_none() =>
        {
            Ok(json!({ "ok": true }))
        }
        Some(Target::Thread { .. } | Target::Message { .. }) => {
            let core = imap_request(&request).expect("a mail id");
            match flag {
                Flag::Seen => mark_read(engine, &core).await,
                Flag::Starred => mark_starred(engine, &core).await,
            }
        }
        None => Ok(json!({ "ok": true })),
    }
}

/// What the sidecar's `messages.markRead` or `messages.markStarred` is asked
/// for a mail thread id: its account and folder (or the request's `folder`),
/// and the named messages' `uids` (empty when none could be read), else the
/// thread's key or single uid. None for an id that names no mail.
fn imap_request(request: &MarkRequest) -> Option<Value> {
    let (flag, thread_id) = (request.flag, request.thread_id.as_str());
    let (account, folder, whole) = match target(thread_id)? {
        Target::Thread {
            account,
            folder,
            key,
        } => (account, folder, ("thread_key", json!(key))),
        Target::Message {
            account,
            folder,
            uid,
        } => (account, folder, ("uid", json!(uid))),
        Target::Feed => return None,
    };
    let folder = match request.folder.as_str() {
        "" => folder,
        asked => asked.to_string(),
    };
    let mut core = json!({ "account": account, "folder": folder });
    core[match flag {
        Flag::Seen => "seen",
        Flag::Starred => "starred",
    }] = Value::Bool(request.value);
    if request.message_ids.names {
        let prefix = format!("{thread_id}#");
        let uids: Vec<u32> = request
            .message_ids
            .ids
            .iter()
            .filter_map(|id| message_uid(id, &prefix))
            .collect();
        // Empty when none could be read: then nothing is marked.
        core["uids"] = json!(uids);
    } else {
        core[whole.0] = whole.1;
    }
    Some(core)
}

/// The uid a message id names: `<thread id>#<uid>`, a bare uid, or a single
/// message's own id `account#folder#uid`. The thread is mail, so a folder
/// that looks like a feed's (`acc#rss#7`) is still a folder.
pub(super) fn message_uid(id: &str, thread_prefix: &str) -> Option<u32> {
    if let Some(uid) = parse_uid(id.strip_prefix(thread_prefix).unwrap_or(id)) {
        return Some(uid);
    }
    let (place, uid) = id.rsplit_once('#')?;
    let (account, folder) = place.split_once('#')?;
    if account.is_empty() || folder.is_empty() {
        return None;
    }
    parse_uid(uid)
}

/// Digits only, as the desktop bridge read uids, and above zero: IMAP
/// numbers messages from 1.
pub(super) fn parse_uid(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|&uid| uid > 0)
}

/// The uids a core request names: any `uids` at all, even one that is not
/// a list, scopes the mark to them (none when none can be read).
fn explicit_uids(p: &Value) -> Option<Vec<u32>> {
    let uids = p.get("uids")?;
    Some(
        uids.as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_u64)
                    .filter_map(|n| u32::try_from(n).ok())
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// The id of what a mark changed, for the result's `change`.
fn changed_thread_id(
    account: &str,
    folder: &str,
    thread_key: &str,
    subject_filter: Option<&str>,
    uid: Option<u32>,
) -> String {
    if thread_key.is_empty() {
        return uid
            .map(|uid| format!("{account}#{folder}#{uid}"))
            .unwrap_or_default();
    }
    let key = subject_filter
        .map(|subject| store::branch_compound_key(thread_key, subject))
        .unwrap_or_else(|| thread_key.to_string());
    mail_model::format_thread_id(account, folder, &key)
}

/// A core mark's account, folder, thread key, subject branch and uid.
type CoreTarget = (String, String, String, Option<String>, Option<u32>);

fn core_params(p: &Value) -> anyhow::Result<CoreTarget> {
    let account = p
        .get("account")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing string param: account"))?
        .to_string();
    let folder = p.get("folder").and_then(Value::as_str);
    let (thread_key, subject_filter) = store::split_thread_key(
        p.get("thread_key")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let uid = p.get("uid").and_then(Value::as_u64).map(|n| n as u32);
    let folder = if account == LOCAL_ACCOUNT_ID {
        store::canon_local_folder(folder.unwrap_or_default())
    } else {
        canon_folder(folder.unwrap_or("INBOX"))
    };
    Ok((account, folder, thread_key, subject_filter, uid))
}

/// A host's check before a mark writes to the server, run only when there
/// is something to write: its error is the mark's, and nothing is changed.
pub type BeforeWrite<'a> = &'a (dyn Fn() -> anyhow::Result<()> + Send + Sync);

/// Mark messages read or unread: `uids` (only those; none for an empty
/// list), else `thread_key` (read: every unread message of the thread, in
/// every folder it spans; unread: its newest message), else `uid`.
pub async fn mark_read(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    mark_read_checked(engine, p, &|| Ok(())).await
}

/// [`mark_read`], with `before_write` checked before the server write.
pub async fn mark_read_checked(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let (account, folder, thread_key, subject_filter, uid) = core_params(p)?;
    if account == LOCAL_ACCOUNT_ID {
        return mark_local(engine, Flag::Seen, p, &folder).await;
    }
    let seen = Flag::Seen.value(p);
    let explicit = explicit_uids(p);
    let whole_thread_read = explicit.is_none() && !thread_key.is_empty() && seen;
    let by_folder = if whole_thread_read {
        let db = engine.db.lock().unwrap();
        // The store is only updated after the server write below, so
        // skipping messages it already has read is safe to retry.
        store::thread_uids_by_folder(
            &db,
            &account,
            &folder,
            &thread_key,
            subject_filter.as_deref(),
            true,
        )?
    } else {
        let uids = match explicit {
            Some(uids) => uids,
            None if thread_key.is_empty() => uid.into_iter().collect(),
            // Marking a whole thread unread flags its newest message only.
            None => store::newest_thread_uids(
                &engine.db.lock().unwrap(),
                &account,
                &folder,
                &thread_key,
                subject_filter.as_deref(),
            )?,
        };
        BTreeMap::from([(folder.clone(), uids)])
    };

    if by_folder.values().any(|uids| !uids.is_empty()) {
        before_write()?;
    }
    engine
        .store_seen_by_folder(&account, &by_folder, seen)
        .await?;

    let db = engine.db.lock().unwrap();
    // Per uid, as written to the server, so a sync that re-keyed the thread
    // meanwhile still finds them: a whole-thread update would also flip
    // sibling subject branches sharing the root thread_key, and marking
    // unread only flagged the newest message. One transaction, however many.
    let tx = db.unchecked_transaction()?;
    for (marked_folder, uids) in &by_folder {
        for marked_uid in uids {
            store::update_message_seen(&tx, &account, marked_folder, *marked_uid, seen)?;
        }
    }
    if whole_thread_read && subject_filter.is_none() {
        store::update_thread_seen(&tx, &account, &folder, &thread_key, seen)?;
    }
    tx.commit()?;
    let changed = changed_thread_id(
        &account,
        &folder,
        &thread_key,
        subject_filter.as_deref(),
        uid,
    );
    let mut result = mail_model::mutation_result(
        json!({ "ok": true }),
        &db,
        &account,
        &changed,
        &folder,
        None,
        Some(!seen),
        None,
        false,
    )?;
    mail_model::add_folder_unreads(&mut result, &db, &account, by_folder.keys())?;
    drop(db);
    // Reading starts the clock of rules that act a while after it.
    if seen {
        for marked_folder in by_folder.keys() {
            crate::engine::schedule_due_rules(engine, &account, marked_folder);
        }
    }
    Ok(result)
}

/// Star or unstar messages: `uids` (only those; none for an empty list),
/// else `thread_key` (the thread), else `uid`.
pub async fn mark_starred(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    mark_starred_checked(engine, p, &|| Ok(())).await
}

/// [`mark_starred`], with `before_write` checked before the server write.
pub async fn mark_starred_checked(
    engine: &Arc<Engine>,
    p: &Value,
    before_write: BeforeWrite<'_>,
) -> anyhow::Result<Value> {
    let (account, folder, thread_key, subject_filter, uid) = core_params(p)?;
    if account == LOCAL_ACCOUNT_ID {
        return mark_local(engine, Flag::Starred, p, &folder).await;
    }
    let starred = Flag::Starred.value(p);
    let full_key = p
        .get("thread_key")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let targets = {
        let db = engine.db.lock().unwrap();
        let explicit = explicit_uids(p);
        let message_scoped = explicit.is_some() || full_key.is_empty();
        let uids = explicit.unwrap_or_else(|| uid.into_iter().collect());
        store::starred_mutation_targets(
            &db,
            &account,
            &folder,
            (!message_scoped).then_some(full_key),
            &uids,
            starred,
        )?
    };
    if !targets.is_empty() {
        before_write()?;
    }
    mark_starred_copies(engine, &account, &targets, starred).await?;
    let changed = changed_thread_id(
        &account,
        &folder,
        &thread_key,
        subject_filter.as_deref(),
        uid,
    );
    mail_model::mutation_result(
        json!({ "ok": true }),
        &engine.db.lock().unwrap(),
        &account,
        &changed,
        &folder,
        None,
        None,
        Some(starred),
        false,
    )
}

/// Local folders: flagged in the archive alone, a whole thread in every
/// local folder it spans.
async fn mark_local(
    engine: &Arc<Engine>,
    flag: Flag,
    p: &Value,
    folder: &str,
) -> anyhow::Result<Value> {
    let archive = engine.host.local_archive(engine)?;
    let account = LOCAL_ACCOUNT_ID;
    let value = flag.value(p);
    let db = archive.db.lock().unwrap();
    let explicit = p.get("uids").is_some() || p.get("uid").is_some();
    let (thread_key, subject_filter) = store::split_thread_key(
        p.get("thread_key")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let uid = p.get("uid").and_then(Value::as_u64).map(|n| n as u32);
    let by_folder = if !explicit && !thread_key.is_empty() {
        store::thread_uids_by_folder(
            &db,
            account,
            folder,
            &thread_key,
            subject_filter.as_deref(),
            false,
        )?
    } else {
        // Named uids are those alone, even none: never the thread.
        let uids = match explicit_uids(p) {
            Some(uids) => uids,
            None => store::resolve_message_uids(
                &db,
                account,
                folder,
                &thread_key,
                subject_filter.as_deref(),
                uid,
                &[],
            )?,
        };
        BTreeMap::from([(folder.to_string(), uids)])
    };
    let (seen, starred) = match flag {
        Flag::Seen => (Some(value), None),
        Flag::Starred => (None, Some(value)),
    };
    for (marked_folder, uids) in &by_folder {
        store::set_local_flags(&db, marked_folder, uids, seen, starred)?;
    }
    let changed = changed_thread_id(account, folder, &thread_key, subject_filter.as_deref(), uid);
    let mut result = mail_model::mutation_result(
        json!({ "ok": true }),
        &db,
        account,
        &changed,
        folder,
        None,
        seen.map(|seen| !seen),
        starred,
        false,
    )?;
    mail_model::add_folder_unreads(&mut result, &db, account, by_folder.keys())?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a mark of `params` asks the core for.
    fn imap(flag: Flag, params: &Value) -> Option<Value> {
        let request = match flag {
            Flag::Seen => MarkRequest::from(
                super::super::parse::<MailMarkReadParams>("mail.markRead", params).unwrap(),
            ),
            Flag::Starred => MarkRequest::from(
                super::super::parse::<MailMarkStarredParams>("mail.markStarred", params).unwrap(),
            ),
        };
        imap_request(&request)
    }

    fn thread(account: &str, folder: &str, key: &str) -> String {
        use base64::Engine as _;
        let key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key);
        format!("{account}#{folder}#t.{key}")
    }

    #[test]
    fn a_branch_key_passes_through() {
        let id = thread("acc", "INBOX", "k1#Todo");
        assert_eq!(
            imap(Flag::Seen, &json!({ "thread_id": id })),
            Some(
                json!({ "account": "acc", "folder": "INBOX", "thread_key": "k1#Todo", "seen": true })
            )
        );
        assert_eq!(
            imap(Flag::Starred, &json!({ "thread_id": id, "starred": false })),
            Some(
                json!({ "account": "acc", "folder": "INBOX", "thread_key": "k1#Todo", "starred": false })
            )
        );
    }

    #[test]
    fn messages_are_marked_where_they_are() {
        let id = thread("acc", "INBOX", "topic");
        let params = json!({ "thread_id": id, "folder": "Sent", "message_ids": ["acc#Sent#7", format!("{id}#9"), "11", "acc#rss#12", "acc#Lists#2024#13"] });
        assert_eq!(
            imap(Flag::Seen, &params),
            Some(
                json!({ "account": "acc", "folder": "Sent", "uids": [7, 9, 11, 12, 13], "seen": true })
            )
        );
    }

    /// Named messages none of which can be read are none: never the thread.
    #[test]
    fn unreadable_message_ids_never_widen_to_the_thread() {
        let id = thread("acc", "INBOX", "topic");
        for ids in [
            json!(["bogus"]),
            json!([
                format!("{id}#x"),
                "+7",
                "0",
                format!("{id}#+7"),
                format!("{id}#0"),
                "acc#INBOX#+7",
                "acc#INBOX#0",
                "#INBOX#7",
                "acc##7",
                "acc#INBOX#t.eA"
            ]),
        ] {
            let params = json!({ "thread_id": id, "message_ids": ids });
            assert_eq!(
                imap(Flag::Starred, &params),
                Some(json!({ "account": "acc", "folder": "INBOX", "uids": [], "starred": true }))
            );
        }
        // Blank ids name nothing, as on mobile: the thread is meant.
        let params = json!({ "thread_id": id, "message_ids": ["", "  "] });
        assert_eq!(
            imap(Flag::Seen, &params),
            Some(
                json!({ "account": "acc", "folder": "INBOX", "thread_key": "topic", "seen": true })
            )
        );
    }

    /// A `uids` that is there but not a list still names messages: none.
    #[test]
    fn malformed_core_uids_stay_message_scoped() {
        assert_eq!(explicit_uids(&json!({ "uids": null })), Some(vec![]));
        assert_eq!(explicit_uids(&json!({ "uids": "7" })), Some(vec![]));
        assert_eq!(
            explicit_uids(&json!({ "uids": [7, -1, 4294967296u64] })),
            Some(vec![7])
        );
        assert_eq!(explicit_uids(&json!({ "thread_key": "k" })), None);
    }

    /// Ids that are not strings, or no list at all, name messages none of
    /// which can be read.
    #[test]
    fn malformed_selections_name_messages() {
        let id = thread("acc", "INBOX", "topic");
        for ids in [json!([7]), json!("7"), json!({ "uid": 7 })] {
            let params = json!({ "thread_id": id, "message_ids": ids });
            assert_eq!(
                imap(Flag::Seen, &params),
                Some(json!({ "account": "acc", "folder": "INBOX", "uids": [], "seen": true }))
            );
        }
        for ids in [Value::Null, json!([])] {
            let params = json!({ "thread_id": id, "message_ids": ids });
            assert_eq!(
                imap(Flag::Seen, &params),
                Some(
                    json!({ "account": "acc", "folder": "INBOX", "thread_key": "topic", "seen": true })
                )
            );
        }
    }
}
