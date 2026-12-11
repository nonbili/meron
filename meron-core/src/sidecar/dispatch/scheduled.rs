//! Desktop scheduling lifecycle and bridge events.

use anyhow::Result;
use meron_core::{
    engine::{Engine, scheduled},
    protocol::Request,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

use crate::{Writer, emit, sidecar::params::req_str};

use super::compose::finish_sent_then;

pub(crate) async fn run(engine: Arc<Engine>, out: Writer) {
    tokio::spawn(run_draft_cleanup(engine.clone()));
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        if let Err(err) = scheduled::send_due(
            &engine,
            None,
            |sent| {
                let scheduled::ScheduledSent {
                    id,
                    subject,
                    to,
                    sent_at,
                    message,
                } = sent;
                let announce = json!({
                    "id": id,
                    "account": message.account,
                    "subject": subject,
                    "to": to,
                    "sent_at": sent_at,
                });
                let filing = engine.clone();
                let filing_out = out.clone();
                finish_sent_then(
                    &engine,
                    &out,
                    message.account,
                    message.raw,
                    move |result| async move {
                        if let Err(err) = scheduled::filed(&filing, &id, result) {
                            eprintln!("scheduled mail filing: {err:#}");
                        }
                        emit(&filing_out, "scheduled.changed", json!({})).await;
                    },
                );
                let out = out.clone();
                tokio::spawn(async move { emit(&out, "scheduled.sent", announce).await });
            },
            || {
                let out = out.clone();
                async move { emit(&out, "scheduled.changed", json!({})).await }
            },
        )
        .await
        {
            eprintln!("scheduled mail: {err:#}");
        }
    }
}

async fn run_draft_cleanup(engine: Arc<Engine>) {
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        if let Err(err) = scheduled::clean_drafts(&engine, None).await {
            eprintln!("scheduled draft cleanup: {err:#}");
        }
    }
}

pub(crate) async fn dispatch(engine: &Arc<Engine>, req: &Request, out: &Writer) -> Result<Value> {
    let p = &req.params;
    match req.method.as_str() {
        "scheduled.create" => scheduled::create(engine, p).await?,
        "scheduled.list" => return scheduled::list(engine),
        "scheduled.reschedule" | "scheduled.sendNow" => {
            scheduled::reschedule(engine, p, req.method == "scheduled.sendNow")?;
            emit(out, "scheduled.changed", json!({})).await;
        }
        "scheduled.cancel" => {
            let result = scheduled::cancel(engine, &req_str(p, "id")?).await;
            emit(out, "scheduled.changed", json!({})).await;
            result?;
        }
        "scheduled.read" => return scheduled::read(engine, &req_str(p, "id")?),
        "scheduled.dismiss" => {
            scheduled::dismiss(engine, &req_str(p, "id")?)?;
            emit(out, "scheduled.changed", json!({})).await;
        }
        _ => unreachable!("scheduled mail dispatch"),
    }
    Ok(json!({ "ok": true }))
}
