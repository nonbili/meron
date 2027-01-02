//! Tags: `mail.setTags`, `mail.tagList` and `mail.replaceTag` as the
//! frontend asks, and under the core's own names (`messages.setTags`,
//! `tags.list`, `tags.replace`) for a server account or local folders.
//! Tags are saved locally first: a server account's go to its server in the
//! background.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

use super::marks::parse_uid;
use super::read::{Target, mail_target};
use super::{MailReplaceTagParams, MailSetTagsParams, parse, str_param};
use crate::engine::{Engine, canon_folder, spawn_tag_push};
use crate::store::{self, LOCAL_ACCOUNT_ID};
use crate::tags::{parse_tag_list, parse_tag_replacement, renamed_queries};

/// `mail.setTags`: `add` and `remove` tags on `thread_id`, seen in `folder`
/// when that is not the thread's own. Answers with the tags it now carries.
pub(super) async fn set(engine: &Arc<Engine>, params: MailSetTagsParams) -> anyhow::Result<Value> {
    let thread_id = params.thread_id.as_str();
    let Some(mut request) = core_request(thread_id) else {
        anyhow::bail!("not a mail thread: {thread_id}");
    };
    if !params.folder.is_empty() {
        request["folder"] = json!(params.folder);
    }
    request["add"] = json!(params.add);
    request["remove"] = json!(params.remove);
    set_tags(engine, &request).await
}

/// The core's names for the thread `thread_id` names: its account and
/// folder, and its key or single uid. None for an id that names no mail.
fn core_request(thread_id: &str) -> Option<Value> {
    match mail_target(thread_id)? {
        Target::Thread {
            account,
            folder,
            key,
        } => Some(json!({ "account": account, "folder": folder, "thread_key": key })),
        // A single message's uid is digits only, as in message ids.
        Target::Message {
            account, folder, ..
        } => {
            let uid = thread_id.rsplit('#').next().and_then(parse_uid)?;
            Some(json!({ "account": account, "folder": folder, "uid": uid }))
        }
        Target::Feed => None,
    }
}

/// Tag messages: `account`, `folder` (INBOX unless named), and `uids`, else
/// `uid`, else every message of `thread_key`; `add` and `remove` are lists
/// of tags.
pub async fn set_tags(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let account = p
        .get("account")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing string param: account"))?;
    let add = parse_tag_list(p.get("add")).map_err(anyhow::Error::msg)?;
    let remove = parse_tag_list(p.get("remove")).map_err(anyhow::Error::msg)?;
    let thread_key = str_param(p, "thread_key");
    let uids = tag_uids(p);
    if account == LOCAL_ACCOUNT_ID {
        let archive = engine.host.local_archive(engine)?;
        let folder = store::canon_local_folder(str_param(p, "folder"));
        let db = archive.db.lock().unwrap();
        let targets = store::tag_targets(&db, account, &folder, thread_key, &uids)?;
        let tags = store::retag(&db, account, &targets, &add, &remove, false)?;
        return Ok(json!(store::TagsSet::new(tags)));
    }
    // INBOX only when none is named: an empty folder names no message.
    let folder = canon_folder(p.get("folder").and_then(Value::as_str).unwrap_or("INBOX"));
    let tags = {
        let db = engine.db.lock().unwrap();
        let targets = store::tag_targets(&db, account, &folder, thread_key, &uids)?;
        store::retag(&db, account, &targets, &add, &remove, true)?
    };
    spawn_tag_push(engine, account);
    Ok(json!(store::TagsSet::new(tags)))
}

/// The explicit uids of a tag change, or none when it names a whole thread.
fn tag_uids(params: &Value) -> Vec<u32> {
    match params.get("uids").and_then(Value::as_array) {
        Some(uids) => uids
            .iter()
            .filter_map(Value::as_u64)
            .map(|uid| uid as u32)
            .collect(),
        None => params
            .get("uid")
            .and_then(Value::as_u64)
            .map(|uid| vec![uid as u32])
            .unwrap_or_default(),
    }
}

/// Every tag in use and on how many messages, for pickers; one `account`'s
/// when named. Local folders count when they are there.
pub fn tag_list(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let account = p.get("account").and_then(Value::as_str);
    if account == Some(LOCAL_ACCOUNT_ID) {
        let archive = engine.host.local_archive(engine)?;
        let counts = store::tag_counts(&archive.db.lock().unwrap(), account)?;
        return Ok(store::tag_counts_json(counts));
    }
    let mut counts = BTreeMap::new();
    // The archive is read before taking the store lock, as opening it reads
    // the store. A local folder that can't be read leaves its tags out.
    if account.is_none() && engine.host.has_local_folders(engine).unwrap_or(false) {
        let local = engine.host.local_archive(engine).and_then(|archive| {
            store::tag_counts(&archive.db.lock().unwrap(), Some(LOCAL_ACCOUNT_ID))
        });
        counts = local.unwrap_or_default();
    }
    let db = engine.db.lock().unwrap();
    for (tag, count) in store::tag_counts(&db, account)? {
        *counts.entry(tag).or_insert(0) += count;
    }
    Ok(store::tag_counts_json(counts))
}

/// Whether `replace_tag` would take request `p`: its params, and the tag
/// and what it becomes, spelled as tags.
pub fn check_replace_tag(p: &Value) -> anyhow::Result<()> {
    replacement(p).map(|_| ())
}

fn replacement(p: &Value) -> anyhow::Result<(MailReplaceTagParams, String, Option<String>)> {
    let p: MailReplaceTagParams = parse("mail.replaceTag", p)?;
    let (tag, to) = parse_tag_replacement(&p.tag, p.to.as_deref()).map_err(anyhow::Error::msg)?;
    Ok((p, tag, to))
}

/// Rename `tag` everywhere to `to`, or delete it when `to` is missing or
/// null, in rules too; and each saved search of `queries` as it reads after.
/// Mobile and the core's own `tags.replace` ask too, with the same JSON.
pub fn replace_tag(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let (p, tag, to) = replacement(p)?;
    // The archive goes first, as opening it reads the store; it is not
    // created for this.
    if engine.host.has_local_folders(engine)? {
        let archive = engine.host.local_archive(engine)?;
        store::replace_tag(&archive.db.lock().unwrap(), &tag, to.as_deref(), false)?;
    }
    let (accounts, rules) = {
        let db = engine.db.lock().unwrap();
        let replaced = store::replace_tag_and_rules(&db, &tag, to.as_deref())?;
        // Views are the core's own; boards follow through `queries`.
        if let Some(to) = &to {
            store::rename_view_tags(&db, &tag, to)?;
        }
        replaced
    };
    for account in &accounts {
        spawn_tag_push(engine, account);
    }
    let queries = renamed_queries(&p.queries, &tag, to.as_deref());
    Ok(json!(store::TagReplacement {
        ok: true,
        tag: to,
        rules,
        queries,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_empty_folder_is_not_the_inbox() {
        let engine = Arc::new(Engine::for_archive(Box::new(Host)).unwrap());
        {
            let db = engine.db.lock().unwrap();
            store::upsert_messages(
                &db,
                "acc",
                "INBOX",
                &[crate::imap::MessageHeader {
                    uid: 12,
                    ..Default::default()
                }],
            )
            .unwrap();
        }
        let tagged = |folder: Value| {
            let mut request = json!({ "account": "acc", "uid": 12, "add": ["paid"] });
            if !folder.is_null() {
                request["folder"] = folder;
            }
            let engine = engine.clone();
            async move { set_tags(&engine, &request).await.unwrap()["tags"].clone() }
        };
        assert_eq!(tagged(json!("")).await, json!([]));
        assert_eq!(tagged(Value::Null).await, json!(["paid"]));
    }

    #[tokio::test]
    async fn one_push_waits_for_any_number_of_changes() {
        let engine = Arc::new(Engine::new(Box::new(Host)).unwrap());
        let turn = engine
            .tag_pushes
            .lock()
            .unwrap()
            .entry("acc".into())
            .or_default()
            .clone();
        let held = turn.lock().await;
        for _ in 0..50 {
            spawn_tag_push(&engine, "acc");
        }
        tokio::task::yield_now().await;
        // Ours, the map's, and the one push waiting.
        assert_eq!(Arc::strong_count(&turn), 3);
        drop(held);
        while engine.tag_push_waiting.lock().unwrap().contains("acc") {
            tokio::task::yield_now().await;
        }
        // One that has started may have missed a newer change.
        spawn_tag_push(&engine, "acc");
        assert!(engine.tag_push_waiting.lock().unwrap().contains("acc"));
    }

    struct Host;
    impl crate::engine::EngineHost for Host {
        fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
            store::open_at(":memory:")
        }
        fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut crate::imap::Creds) {}
        fn store_secret(
            &self,
            _: &rusqlite::Connection,
            _: &str,
            _: &crate::secrets::Secrets,
        ) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn only_mail_is_tagged() {
        assert_eq!(
            core_request("grace@example.org#rss#t.YWJj"),
            Some(json!({ "account": "grace@example.org", "folder": "rss", "thread_key": "abc" }))
        );
        assert_eq!(
            core_request("grace@example.org#INBOX#12"),
            Some(json!({ "account": "grace@example.org", "folder": "INBOX", "uid": 12 }))
        );
        for id in [
            "",
            "nonsense",
            "rss-news#rss#feed-garden",
            "grace@example.org#INBOX#0",
        ] {
            assert_eq!(core_request(id), None, "{id}");
        }
    }
}
