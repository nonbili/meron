use serde_json::{Value, json};
use std::sync::Arc;

use meron_core::engine::Engine;
use meron_core::engine::*;
use meron_core::protocol::Request;
use meron_core::tags::{parse_tag_list, parse_tag_replacement, renamed_queries};
use meron_core::{imap, mail_model, store};

use crate::Writer;
use crate::sidecar::params::*;

/// Handle message flag and placement changes: read, starred, delete, move, copy.
pub(crate) async fn dispatch(
    engine: &Arc<Engine>,
    req: &Request,
    out: &Writer,
) -> anyhow::Result<Value> {
    let p = &req.params;
    match req.method.as_str() {
        // The shared marks under the core's own parameter names.
        "messages.markRead" => meron_core::commands::mark_read(engine, p).await,
        "messages.markStarred" => meron_core::commands::mark_starred(engine, p).await,

        "messages.setTags" => {
            let account = req_str(p, "account")?;
            let folder =
                canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));
            let add = parse_tag_list(p.get("add")).map_err(anyhow::Error::msg)?;
            let remove = parse_tag_list(p.get("remove")).map_err(anyhow::Error::msg)?;
            let tags = {
                let db = engine.db.lock().unwrap();
                let targets = store::tag_targets(
                    &db,
                    &account,
                    &folder,
                    &req_str(p, "thread_key").unwrap_or_default(),
                    &tag_uids(p),
                )?;
                store::retag(&db, &account, &targets, &add, &remove, true)?
            };
            spawn_tag_push(&engine, &account);
            Ok(json!({ "ok": true, "tags": tags }))
        }

        // Rename a tag everywhere, or delete it. The archive goes first, as
        // opening it reads the store.
        "tags.replace" => {
            let (tag, to) = parse_tag_replacement(p).map_err(anyhow::Error::msg)?;
            crate::sidecar::local::replace_tag(engine, &tag, to.as_deref())?;
            let (accounts, rules) =
                store::replace_tag_and_rules(&engine.db.lock().unwrap(), &tag, to.as_deref())?;
            for account in &accounts {
                spawn_tag_push(&engine, account);
            }
            let queries = renamed_queries(p, &tag, to.as_deref());
            Ok(json!({ "ok": true, "tag": to, "rules": rules, "queries": queries }))
        }

        "messages.delete" => meron_core::commands::delete_messages(engine, p).await,

        "messages.move" => meron_core::commands::move_messages(engine, p).await,

        "messages.archive" => meron_core::commands::archive_messages(engine, p).await,

        "messages.copy" => meron_core::commands::copy_messages(engine, p).await,

        // Mark every message in a folder as read: set \Seen on the server for the
        // currently-unseen UIDs, then flip the whole folder seen in the store.
        "messages.markAllRead" => {
            let account = req_str(p, "account")?;
            let folder =
                canon_folder(&req_str(p, "folder").unwrap_or_else(|_| "INBOX".to_string()));

            let uids = {
                let db = engine.db.lock().unwrap();
                store::get_unseen_uids(&db, &account, &folder)?
            };

            let _noted = engine.local_flag_writes.writing(&account, &folder, &uids);
            if !uids.is_empty() {
                engine
                    .with_flag_write_session(
                        &account,
                        |session| {
                            let folder = folder.clone();
                            Box::pin(
                                async move { imap::prepare_flag_update(session, &folder).await },
                            )
                        },
                        |session| {
                            let uids = uids.clone();
                            Box::pin(async move { imap::store_seen(session, &uids, true).await })
                        },
                    )
                    .await?;
            }

            {
                let db = engine.db.lock().unwrap();
                store::mark_folder_seen(&db, &account, &folder, true)?;
            }
            mail_model::mutation_result(
                json!({ "ok": true, "updated": uids.len(), "folder": folder }),
                &engine.db.lock().unwrap(),
                &account,
                "",
                &folder,
                None,
                Some(false),
                None,
                false,
            )
        }

        "messages.markAllReadUnified" => {
            let role = req_str(p, "folder").unwrap_or_else(|_| "inbox".to_string());
            let account_folders = {
                let db = engine.db.lock().unwrap();
                store::list_accounts(&db)?
                    .into_iter()
                    .filter(|account| {
                        account
                            .get("included_in_unified")
                            .and_then(Value::as_bool)
                            .unwrap_or(true)
                    })
                    .filter(|account| {
                        account.get("auth_type").and_then(Value::as_str) != Some("rss")
                    })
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
                let request = Request {
                    id: req.id,
                    method: "messages.markAllRead".to_string(),
                    params: json!({ "account": account, "folder": folder }),
                };
                match Box::pin(dispatch(engine, &request, out)).await {
                    Ok(result) => {
                        updated += result
                            .get("updated")
                            .and_then(Value::as_u64)
                            .unwrap_or_default();
                        counts.absorb(meron_core::mail_model::UnreadCounts::of(&result));
                    }
                    Err(err) => failures
                        .push(json!({ "account_id": account, "message": format!("{err:#}") })),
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

        other => Err(anyhow::anyhow!("unknown method: {other}")),
    }
}
