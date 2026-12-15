//! Boards (`tasks.*`): task lists and their tasks, local or synced with a
//! CalDAV calendar or Google Tasks, whose syncs the host runs.

use serde_json::Value;
use std::sync::Arc;

use super::{CommandHost, req_bool, req_str, req_str_array};
use crate::engine::Engine;
use crate::tasks;

/// The task commands that change nothing.
const READS: &[&str] = &["tasks.lists", "tasks.items", "tasks.forThread"];

/// The task commands whose change a synced list sends on.
const SYNCED: &[&str] = &[
    "tasks.create",
    "tasks.update",
    "tasks.setDone",
    "tasks.delete",
    "tasks.clearCompleted",
    "tasks.restore",
];

/// Answer one task command. SQLite and its lock run on the blocking pool;
/// the host hears of a change, and syncs what it left pending, after.
pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    command: &str,
    params: &Value,
) -> anyhow::Result<Value> {
    let method = command.to_string();
    let params = params.clone();
    let (result, calendars, google) =
        crate::engine::run_db(&engine.db, "tasks.dispatch", move |db| {
            let value = execute(db, &method, &params)?;
            if !SYNCED.contains(&method.as_str()) {
                return Ok((value, Vec::new(), false));
            }
            Ok((
                value,
                crate::caldav::todo::calendars_with_pending(db)?,
                crate::google_tasks::pending(db)?,
            ))
        })
        .await?;
    if !READS.contains(&command) {
        host.tasks_changed(command);
    }
    if !calendars.is_empty() {
        host.sync_calendars(Some(calendars));
    }
    if google {
        host.sync_google_tasks();
    }
    Ok(result)
}

fn execute(db: &mut rusqlite::Connection, method: &str, p: &Value) -> anyhow::Result<Value> {
    Ok(match method {
        "tasks.lists" => tasks::lists_payload(db)?,
        "tasks.items" => {
            let include_completed = p
                .get("include_completed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            tasks::tasks_payload(db, &req_str(p, "list_id")?, include_completed)?
        }
        // Which tasks point at a thread, for "already in Tasks" in the mail
        // surfaces.
        "tasks.forThread" => tasks::thread_tasks_payload(db, &req_str(p, "thread_id")?)?,
        "tasks.listCreate" => tasks::create_list(db, &req_str(p, "title").unwrap_or_default())?,
        "tasks.listRename" => {
            let list_id = req_str(p, "list_id")?;
            tasks::rename_list(db, &list_id, &req_str(p, "title")?)?
        }
        "tasks.listDelete" => tasks::delete_list(db, &req_str(p, "list_id")?)?,
        "tasks.listReorder" => tasks::reorder_lists(db, &req_str_array(p, "list_ids")?)?,
        "tasks.create" => {
            let text = |key| req_str(p, key).unwrap_or_default();
            let (list_id, title, notes) = (text("list_id"), text("title"), text("notes"));
            let (account, thread_id, message_id) =
                (text("account"), text("thread_id"), text("message_id"));
            let due_at = p.get("due_at").and_then(Value::as_i64).unwrap_or(0);
            tasks::mutate_with_due_time(db, p, |conn| {
                tasks::create_task(
                    conn,
                    &list_id,
                    &title,
                    &notes,
                    due_at,
                    &account,
                    &thread_id,
                    &message_id,
                )
            })?
        }
        // A patch: an absent field is left alone, so the editor can save a
        // title without knowing the notes.
        "tasks.update" => {
            let task_id = req_str(p, "task_id")?;
            let title = p.get("title").and_then(Value::as_str);
            let notes = p.get("notes").and_then(Value::as_str);
            let due_at = p.get("due_at").and_then(Value::as_i64);
            let list_id = p.get("list_id").and_then(Value::as_str);
            tasks::mutate_with_due_time(db, p, |conn| {
                tasks::update_task(conn, &task_id, title, notes, due_at, list_id)
            })?
        }
        "tasks.setDone" => {
            let task_id = req_str(p, "task_id")?;
            tasks::set_done(db, &task_id, req_bool(p, "done")?)?
        }
        "tasks.delete" => tasks::delete_task(db, &req_str(p, "task_id")?)?,
        "tasks.reorder" => {
            let list_id = req_str(p, "list_id")?;
            tasks::reorder_tasks(db, &list_id, &req_str_array(p, "task_ids")?)?
        }
        // Undo: takes back the `restore` blob a delete answered.
        "tasks.restore" => tasks::restore(db, p.get("restore").unwrap_or(&Value::Null))?,
        "tasks.clearCompleted" => tasks::clear_completed(db, &req_str(p, "list_id")?)?,
        other => return Err(anyhow::anyhow!("unknown command: {other}")),
    })
}
