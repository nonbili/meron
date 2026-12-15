use serde_json::{Value, json};
use std::sync::Arc;

use meron_core::engine::Engine;
use meron_core::engine::*;
use meron_core::protocol::Request;
use meron_core::{mail_model, rss, store};

use crate::Writer;
use crate::sidecar::params::*;
use crate::sidecar::spawn::*;

/// Handle mailbox and thread reads: listing, sync, thread reads, contacts.
pub(crate) async fn dispatch(
    engine: &Arc<Engine>,
    req: &Request,
    out: &Writer,
) -> anyhow::Result<Value> {
    let p = &req.params;
    match req.method.as_str() {
        // Every starred item across all accounts, local cache only (the
        // IMAP-backed starred filter keeps mail flags fresh; no round-trip
        // here). Core returns one final, searchable, paginated item model for
        // both mail and RSS so transport adapters do not mint ids or reshape it.
        // Which notified messages are still unread, so the bridge can withdraw
        // notifications for mail read, moved or deleted since.
        "messages.stillUnread" => {
            meron_core::protocol::messages_still_unread(&engine.db.lock().unwrap(), p)
                .map_err(anyhow::Error::msg)
        }
        // Every tag in use, for pickers, or one account's. The archive is read
        // before taking the store lock, as opening it reads the store.
        "tags.list" => {
            let account = req_str(p, "account").ok();
            let mut counts = if account.is_none() {
                crate::sidecar::local::tag_counts(engine)
            } else {
                Default::default()
            };
            let db = engine.db.lock().unwrap();
            for (tag, count) in store::tag_counts(&db, account.as_deref())? {
                *counts.entry(tag).or_insert(0) += count;
            }
            Ok(store::tag_counts_json(counts))
        }

        "rules.list" => Ok(json!(store::RuleList::new(store::rules_for_editing(
            &engine.db.lock().unwrap()
        )?))),
        "rules.parse" => Ok(json!(store::RuleList::new(vec![store::parse_rule_source(
            &req_str(p, "source")?
        )?]))),
        "rules.source" => {
            let rule = serde_json::from_value(p.get("rule").cloned().unwrap_or_default())?;
            Ok(json!(store::RuleSource {
                source: store::rule_source(&rule)?
            }))
        }
        "rules.targets" => {
            let mut targets = store::rule_targets(&engine.db.lock().unwrap())?;
            if let Some(folders) = local_rule_folders(engine) {
                let folders: Vec<_> = folders
                    .into_iter()
                    .map(|folder| json!({ "id": folder.name, "name": folder.display_name }))
                    .collect();
                targets["local"] = json!({ "id": store::LOCAL_ACCOUNT_ID, "folders": folders });
            }
            Ok(targets)
        }
        "rules.set" => {
            let rules = serde_json::from_value(p.get("rules").cloned().unwrap_or_default())?;
            let db = engine.db.lock().unwrap();
            if let Some(expected) = p.get("expected_rules").filter(|value| !value.is_null()) {
                let expected: Vec<store::Rule> = serde_json::from_value(expected.clone())?;
                let (rules, saved) = store::set_rules_if_current(&db, &expected, rules)?;
                return Ok(json!(store::RuleList {
                    rules,
                    conflict: Some(!saved)
                }));
            }
            let rules = store::set_rules(&db, rules)?;
            Ok(json!(store::RuleList::new(rules)))
        }
        "rules.create" | "rules.update" | "rules.delete" => {
            let read_rule = || serde_json::from_value::<store::Rule>(p["rule"].clone());
            let edit = match req.method.as_str() {
                "rules.create" => store::RuleEdit::Create(read_rule()?),
                "rules.update" => store::RuleEdit::Update(
                    req_str(p, "rule_id")?,
                    serde_json::from_value(p["rule"].clone())?,
                ),
                _ => store::RuleEdit::Delete(req_str(p, "rule_id")?),
            };
            let local_folders = if matches!(edit, store::RuleEdit::Delete(_)) {
                Vec::new()
            } else {
                local_rule_folders(engine)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|folder| folder.name)
                    .collect()
            };
            let rule = store::edit_rule_with_local_folders(
                &engine.db.lock().unwrap(),
                edit,
                &local_folders,
            )?;
            Ok(json!({ "rule": rule }))
        }
        "rules.create_many" => {
            let rules: Vec<store::Rule> = serde_json::from_value(p["rules"].clone())?;
            anyhow::ensure!(!rules.is_empty(), "rules is empty");
            anyhow::ensure!(rules.len() <= 100, "at most 100 rules at once");
            let local_folders: Vec<String> = local_rule_folders(engine)
                .unwrap_or_default()
                .into_iter()
                .map(|folder| folder.name)
                .collect();
            let rules = store::create_rules(&engine.db.lock().unwrap(), rules, &local_folders)?;
            Ok(json!(store::RuleList::new(rules)))
        }
        "rules.test" => {
            let db = engine.db.lock().unwrap();
            let rule = match p.get("rule").filter(|rule| !rule.is_null()) {
                Some(rule) => serde_json::from_value(rule.clone())?,
                None => store::saved_rule(&db, &req_str(p, "id")?)?,
            };
            let visible: Option<Vec<String>> = p
                .get("visible_accounts")
                .filter(|accounts| !accounts.is_null())
                .map(|accounts| serde_json::from_value(accounts.clone()))
                .transpose()?;
            let limit = req_u32(p, "limit").unwrap_or(20).min(100) as usize;
            let with_uids = p["with_uids"].as_bool().unwrap_or(false);
            Ok(store::test_rule(
                &db,
                rule,
                limit,
                visible.as_deref(),
                with_uids,
            )?)
        }
        "rules.status" => {
            let db = engine.db.lock().unwrap();
            Ok(json!(store::rule_status(&db)?))
        }
        "rules.stop" => {
            store::stop_rule(&engine.db.lock().unwrap(), &req_str(p, "id")?)?;
            Ok(json!({ "ok": true }))
        }
        "rules.matches" => {
            let id = req_str(p, "id")?;
            let db = engine.db.lock().unwrap();
            let expected: Option<store::Rule> = serde_json::from_value(p["expected_rule"].clone())?;
            if let Some(rule) = expected.as_ref() {
                store::require_current_rule(&db, &id, rule)?;
            }
            let count = store::count_existing_rule_matches(&db, &id)?;
            let without_body = store::count_existing_rule_without_body(&db, &id)?;
            Ok(json!(store::RuleCount {
                count,
                without_body: Some(without_body)
            }))
        }
        "rules.run" => {
            let id = req_str(p, "id")?;
            let expected: Option<store::Rule> = serde_json::from_value(p["expected_rule"].clone())?;
            let only: Option<Vec<store::RuleRunScope>> = p
                .get("only")
                .filter(|only| !only.is_null())
                .map(|only| serde_json::from_value(only.clone()))
                .transpose()?;
            let count =
                run_rule_on_existing_if_current(engine, &id, expected.as_ref(), only.as_deref())
                    .await?;
            Ok(json!(store::RuleCount {
                count,
                without_body: None
            }))
        }

        "starred.items" => {
            let limit = req_u32(p, "limit").unwrap_or(200);
            // Before taking the store lock: opening the archive reads the store.
            let local = crate::sidecar::local::starred_cards(engine, 2_000);
            let db = engine.db.lock().unwrap();
            let mut cards = mail_model::starred_thread_cards(&db, 2_000)?;
            cards.extend(local);
            let feeds = rss::starred_items(&db, 2_000)?;
            Ok(json!(mail_model::starred_page(
                mail_model::starred_items(cards, feeds),
                &req_str(p, "query").unwrap_or_default(),
                &req_str(p, "filter").unwrap_or_else(|_| "all".to_string()),
                p.get("attachments")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                limit as usize,
                p.get("before_cursor").and_then(Value::as_str),
            )))
        }

        "identity.allocate" => Ok(json!({
            "message_id": mail_model::allocate_message_id(
                &req_str(p, "account_id").unwrap_or_default(),
                p.get("draft").and_then(Value::as_bool).unwrap_or(false),
            )
        })),

        "contacts.threads" => {
            let addr = req_str(p, "addr")?;
            anyhow::ensure!(!addr.trim().is_empty(), "addr is required");
            let db = engine.db.lock().unwrap();
            let limit = req_u32(p, "limit").unwrap_or(50).clamp(1, 200) as usize;
            store::contact_thread_page(
                &db,
                &addr,
                p.get("before_cursor").and_then(Value::as_str),
                limit,
            )
        }

        // Recipient autocomplete and the Contacts panel (`directory`):
        // distinct correspondents from cached messages, matched against
        // `query`, in the order `sort` names (frequency by default).
        "contacts.suggest" => {
            let account = req_str(p, "account").unwrap_or_default();
            let query = req_str(p, "query").unwrap_or_default();
            let limit = req_u32(p, "limit").unwrap_or(8);
            let sort =
                store::ContactSort::parse(p.get("sort").and_then(Value::as_str).unwrap_or(""));
            let directory = p.get("directory").and_then(Value::as_bool).unwrap_or(false);
            // Only addresses no address book holds, or for autocomplete,
            // which collected addresses it offers (`from`).
            let source = store::ContactSource::from_params(
                p.get("unsaved").and_then(Value::as_bool).unwrap_or(false),
                p.get("from").and_then(Value::as_str).unwrap_or(""),
            );
            let contacts = store::list_contacts_in(
                &engine.db.lock().unwrap(),
                &account,
                &query,
                limit,
                sort,
                directory,
                source,
            )?;
            Ok(json!(store::ContactList { contacts }))
        }

        // Fire-and-forget background sync; the result arrives via mail.synced.
        "messages.sync" => {
            let account = req_str(p, "account")?;
            let read_account = account.clone();
            let rss_account =
                crate::sidecar::db::run(&engine.db, "messages.sync.account", move |db| {
                    Ok(store::account_engine(db, &read_account)?.as_deref() == Some("rss"))
                })
                .await?;
            if rss_account {
                spawn_rss_sync(engine.clone(), out.clone(), account);
                return Ok(json!({ "ok": true, "queued": true }));
            }
            let folder =
                canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
            let limit = req_u16(p, "limit").unwrap_or(50) as u32;
            spawn_message_sync(engine.clone(), out.clone(), account, folder, limit);
            Ok(json!({ "ok": true, "queued": true }))
        }

        "messages.read" => {
            let account = req_str(p, "account")?;
            let folder = req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string());
            meron_core::commands::read_message(engine, &account, &folder, req_u32(p, "uid")?).await
        }

        "messages.thread" => {
            let account = req_str(p, "account")?;
            let folder = req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string());
            let key = req_str(p, "thread_key")?;
            // The frontend's exact thread id, so message ids match what the UI
            // keys on; direct callers (tests) may omit it.
            let thread_id = req_str(p, "thread_id").unwrap_or_else(|_| {
                mail_model::format_thread_id(&account, &canon_folder(&folder), &key)
            });
            meron_core::commands::read_thread(
                engine,
                &super::CommandHost::new(engine, out),
                meron_core::commands::ThreadRequest {
                    account: &account,
                    folder: &folder,
                    thread_id: &thread_id,
                    key: &key,
                    // Pagination is opt-in: without `limit`, the whole thread.
                    limit: p.get("limit").and_then(Value::as_u64).map(|n| n as u32),
                    before_cursor: p.get("before_cursor").and_then(Value::as_str),
                    for_print: p.get("for_print").and_then(Value::as_bool).unwrap_or(false),
                },
            )
            .await
        }

        "messages.threadHeaders" => {
            let account = req_str(p, "account")?;
            let folder =
                canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
            let (thread_key, subject_filter) = store::split_thread_key(&req_str(p, "thread_key")?);
            let headers = {
                let db = engine.db.lock().unwrap();
                store::get_thread_headers(&db, &account, &folder, &thread_key)?
            };
            let headers =
                store::branch_members_or_thread(headers, subject_filter.as_deref(), |header| {
                    (&header.subject, header.encrypted)
                })
                .into_iter()
                .map(|header| {
                    json!({
                        "uid": header.uid,
                        "folder": folder,
                        "subject": header.subject,
                        "seen": header.seen,
                        "starred": header.starred,
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({ "headers": headers }))
        }

        other => Err(anyhow::anyhow!("unknown method: {other}")),
    }
}

/// Server rule targets remain available when local folders cannot be opened.
fn local_rule_folders(engine: &Engine) -> Option<Vec<meron_core::imap::Folder>> {
    let archive = engine.host.local_archive(engine).ok()?;
    store::get_folders(&archive.db.lock().unwrap(), store::LOCAL_ACCOUNT_ID).ok()
}
