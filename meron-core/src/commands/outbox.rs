//! The outbox (`scheduled.*`): messages kept to be sent later, by the host's
//! own scheduler (`engine::scheduled::send_due`), and those that need the
//! user after a failed or uncertain send.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{
    CommandHost, ScheduledCreateParams, ScheduledIdParams, ScheduledRescheduleParams, parse, send,
    str_param,
};
use crate::engine::{Engine, scheduled};

/// Answer one outbox command.
pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    command: &str,
    params: &Value,
) -> anyhow::Result<Value> {
    match command {
        "scheduled.create" => {
            scheduled::create(engine, &create_request(host, params)?).await?;
            host.outbox_changed();
        }
        "scheduled.list" => return scheduled::list(engine),
        "scheduled.read" => return scheduled::read(engine, &id(command, params)?),
        "scheduled.reschedule" | "scheduled.sendNow" => {
            let p: ScheduledRescheduleParams = parse(command, params)?;
            let request = json!({
                "id": p.id,
                "send_at": p.send_at,
                "confirm_uncertain": p.confirm_uncertain,
            });
            scheduled::reschedule(engine, &request, command == "scheduled.sendNow")?;
            host.outbox_changed();
        }
        "scheduled.cancel" => {
            // Even when the draft could not be restored, sending stopped.
            let result = scheduled::cancel(engine, &id(command, params)?).await;
            host.outbox_changed();
            result?;
        }
        "scheduled.dismiss" => {
            scheduled::dismiss(engine, &id(command, params)?)?;
            host.outbox_changed();
        }
        other => anyhow::bail!("unknown command: {other}"),
    }
    Ok(json!({ "ok": true }))
}

/// The message to keep, as a send reads it, with its outbox `id`, when to
/// send it (`send_at`), and the draft it replaces (`draft_id`), which goes
/// once the message is kept.
fn create_request(host: &dyn CommandHost, params: &Value) -> anyhow::Result<Value> {
    // No recipient comes first, as it always did.
    if str_param(params, "to").is_empty() {
        anyhow::bail!("invalid message");
    }
    let p: ScheduledCreateParams = parse("scheduled.create", params)?;
    let mut request = send::core_request(p.composed(), host.reads_local_files())?;
    request["id"] = json!(p.id);
    request["send_at"] = json!(p.send_at);
    request["source_draft_id"] = json!(p.draft_id);
    Ok(request)
}

/// The outbox message a request names.
fn id(command: &str, params: &Value) -> anyhow::Result<String> {
    Ok(parse::<ScheduledIdParams>(command, params)?.id)
}
