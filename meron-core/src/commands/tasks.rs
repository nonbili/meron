//! Boards (`tasks.*`): task lists and their tasks, local or synced with a
//! CalDAV calendar or Google Tasks, whose syncs the host runs.

use serde_json::Value;
use std::sync::Arc;

use super::{
    CommandHost, NoParams, RestoreParams, TasksCreateParams, TasksDeleteParams,
    TasksForThreadParams, TasksItemsParams, TasksListCreateParams, TasksListParams,
    TasksListRenameParams, TasksListReorderParams, TasksReorderParams, TasksSetDoneParams,
    TasksUpdateParams, parse,
};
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
        "tasks.lists" => {
            parse::<NoParams>(method, p)?;
            tasks::lists_payload(db)?
        }
        "tasks.items" => {
            let p: TasksItemsParams = parse(method, p)?;
            tasks::tasks_payload(db, &p.list_id, p.include_completed)?
        }
        // Which tasks point at a thread, for "already in Tasks" in the mail
        // surfaces.
        "tasks.forThread" => {
            let p: TasksForThreadParams = parse(method, p)?;
            tasks::thread_tasks_payload(db, &p.thread_id)?
        }
        "tasks.listCreate" => {
            let p: TasksListCreateParams = parse(method, p)?;
            tasks::create_list(db, &p.title)?
        }
        "tasks.listRename" => {
            let p: TasksListRenameParams = parse(method, p)?;
            tasks::rename_list(db, &p.list_id, &p.title)?
        }
        "tasks.listDelete" => {
            tasks::delete_list(db, &parse::<TasksListParams>(method, p)?.list_id)?
        }
        "tasks.listReorder" => {
            tasks::reorder_lists(db, &parse::<TasksListReorderParams>(method, p)?.list_ids)?
        }
        "tasks.create" => {
            let p: TasksCreateParams = parse(method, p)?;
            tasks::mutate_with_due_time(db, p.due_has_time, |conn| {
                tasks::create_task(
                    conn,
                    &p.list_id,
                    &p.title,
                    &p.notes,
                    p.due_at,
                    &p.account,
                    &p.thread_id,
                    &p.message_id,
                )
            })?
        }
        // A patch: an absent field is left alone, so the editor can save a
        // title without knowing the notes.
        "tasks.update" => {
            let p: TasksUpdateParams = parse(method, p)?;
            tasks::mutate_with_due_time(db, p.due_has_time, |conn| {
                tasks::update_task(
                    conn,
                    &p.task_id,
                    p.title.as_deref(),
                    p.notes.as_deref(),
                    p.due_at,
                    p.list_id.as_deref(),
                )
            })?
        }
        "tasks.setDone" => {
            let p: TasksSetDoneParams = parse(method, p)?;
            tasks::set_done(db, &p.task_id, p.done)?
        }
        "tasks.delete" => tasks::delete_task(db, &parse::<TasksDeleteParams>(method, p)?.task_id)?,
        "tasks.reorder" => {
            let p: TasksReorderParams = parse(method, p)?;
            tasks::reorder_tasks(db, &p.list_id, &p.task_ids)?
        }
        // Undo: takes back the `restore` blob a delete answered.
        "tasks.restore" => tasks::restore(db, &parse::<RestoreParams>(method, p)?.restore)?,
        "tasks.clearCompleted" => {
            tasks::clear_completed(db, &parse::<TasksListParams>(method, p)?.list_id)?
        }
        other => return Err(anyhow::anyhow!("unknown command: {other}")),
    })
}
