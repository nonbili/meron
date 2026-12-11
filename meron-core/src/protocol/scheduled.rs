use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use serde_json::{Value, json};

use crate::engine::{Engine, scheduled};
use crate::ffi::{emit_event, engine_block_on, engine_for};

use super::{finish_mobile_sent, req_account_id, req_str};

// Multiple background and foreground callers can open the same queue. Recover
// the previous process's claims before any one of them can start a new send.
static RECOVERED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

pub(super) fn dispatch(data_dir: &str, method: &str, params: &Value) -> Result<Value, String> {
    let engine = engine_for(data_dir)?;
    {
        let mut recovered = RECOVERED.lock().unwrap();
        if !recovered.contains(data_dir) {
            scheduled::recover_interrupted(&engine).map_err(|err| format!("{err:#}"))?;
            recovered.insert(data_dir.to_owned());
        }
    }

    match method {
        "scheduled.list" => return scheduled::list(&engine).map_err(|err| format!("{err:#}")),
        "scheduled.read" => {
            return scheduled::read(&engine, &req_str(params, "id")?)
                .map_err(|err| format!("{err:#}"));
        }
        "scheduled.next" => {
            let mut next = deadline(&engine)?;
            next["due_accounts"] =
                json!(scheduled::due_accounts(&engine).map_err(|err| format!("{err:#}"))?);
            return Ok(next);
        }
        "scheduled.run" => {
            let accounts: Vec<String> = serde_json::from_value(params["accounts"].clone())
                .map_err(|err| format!("invalid scheduled run accounts: {err}"))?;
            let mut sent_copies = tokio::task::JoinSet::new();
            // What went out, for the host to announce: on Android a run usually
            // happens in the background, where a notification is what is seen.
            let mut sent_messages = Vec::new();
            let send_result = engine_block_on(scheduled::send_due(
                &engine,
                Some(&accounts),
                |sent| {
                    sent_messages.push(json!({
                        "id": sent.id,
                        "subject": sent.subject,
                        "to": sent.to,
                        "sent_at": sent.sent_at,
                    }));
                    let engine = engine.clone();
                    sent_copies.spawn_blocking(move || {
                        let message = &sent.message;
                        let result = finish_mobile_sent(&engine, &message.account, &message.raw);
                        if let Err(err) = scheduled::filed(&engine, &sent.id, result) {
                            crate::mlog!(
                                crate::log::Level::Warn,
                                "scheduled",
                                "filing {}: {err:#}",
                                sent.id
                            );
                        }
                    });
                },
                || async { changed(false) },
            ));
            // WorkManager should keep the process up through Sent filing, even
            // when processing a later queue item fails.
            let cleanup_result = engine_block_on(async {
                while sent_copies.join_next().await.is_some() {}
                scheduled::clean_drafts(&engine, Some(&accounts)).await
            });
            changed(false);
            let mut next = deadline(&engine)?;
            next["run_error"] = json!(send_result.err().or_else(|| cleanup_result.err()));
            next["sent"] = json!(sent_messages);
            return Ok(next);
        }
        "scheduled.create" => {
            let mut payload = params.clone();
            payload["account"] = json!(req_account_id(params)?);
            let attachments = super::parse_mobile_attachments(params)?;
            payload["attachments"] =
                serde_json::to_value(attachments).map_err(|err| format!("{err:#}"))?;
            engine_block_on(scheduled::create(&engine, &payload))?;
        }
        "scheduled.reschedule" | "scheduled.sendNow" => {
            scheduled::reschedule(&engine, params, method == "scheduled.sendNow")
                .map_err(|err| format!("{err:#}"))?;
        }
        "scheduled.cancel" => {
            // A failed Drafts APPEND still removes the message from the send queue.
            let result = engine_block_on(scheduled::cancel(&engine, &req_str(params, "id")?));
            changed(true);
            result?;
            return Ok(json!({ "ok": true }));
        }
        "scheduled.dismiss" => {
            scheduled::dismiss(&engine, &req_str(params, "id")?)
                .map_err(|err| format!("{err:#}"))?;
        }
        _ => unreachable!(),
    }
    changed(true);
    Ok(json!({ "ok": true }))
}

fn deadline(engine: &Engine) -> Result<Value, String> {
    let next = scheduled::next_pending_at(engine).map_err(|err| format!("{err:#}"))?;
    let attention = scheduled::needs_attention(engine).map_err(|err| format!("{err:#}"))?;
    Ok(json!({ "next_at": next, "needs_attention": attention }))
}

fn changed(replan: bool) {
    emit_event("scheduled.changed", json!({ "replan": replan }));
}
