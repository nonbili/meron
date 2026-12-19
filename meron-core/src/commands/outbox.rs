//! The outbox (`scheduled.*`): messages kept to be sent later, by the host's
//! own scheduler (`engine::scheduled::send_due`), and those that need the
//! user after a failed or uncertain send.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{CommandHost, MailSendParams, send, str_param};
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
        }
        "scheduled.list" => return scheduled::list(engine),
        "scheduled.read" => return scheduled::read(engine, id(params)?),
        "scheduled.reschedule" | "scheduled.sendNow" => {
            scheduled::reschedule(engine, params, command == "scheduled.sendNow")?;
            host.outbox_changed();
        }
        "scheduled.cancel" => {
            // Even when the draft could not be restored, sending stopped.
            let result = scheduled::cancel(engine, id(params)?).await;
            host.outbox_changed();
            result?;
        }
        "scheduled.dismiss" => {
            scheduled::dismiss(engine, id(params)?)?;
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
    if str_param(params, "to").is_empty() {
        anyhow::bail!("invalid message");
    }
    // Read as unset, a mistyped one would leave the draft behind.
    if params
        .get("draft_id")
        .is_some_and(|id| !id.is_null() && !id.is_string())
    {
        anyhow::bail!("invalid message: draft_id must be text");
    }
    let message: MailSendParams = super::parse("scheduled.create", params)?;
    let mut request = send::core_request(&message, host.reads_local_files())?;
    request["id"] = params.get("id").cloned().unwrap_or(Value::Null);
    request["send_at"] = params.get("send_at").cloned().unwrap_or(Value::Null);
    request["source_draft_id"] = json!(str_param(params, "draft_id"));
    Ok(request)
}

fn id(params: &Value) -> anyhow::Result<&str> {
    params
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing string param: id"))
}
