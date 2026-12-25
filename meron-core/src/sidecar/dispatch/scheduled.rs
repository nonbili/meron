//! The desktop's scheduler for the outbox, whose commands the shared
//! command layer answers (`meron_core::commands`), and the steps a multi-user
//! server's scheduler has a worker take.

use meron_core::engine::{Engine, scheduled};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

use crate::{Writer, emit};

use super::compose::finish_sent_then;

pub(crate) async fn run(engine: Arc<Engine>, out: Writer) {
    tokio::spawn(run_draft_cleanup(engine.clone()));
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        while send_next(&engine, &out).await.unwrap_or_else(|err| {
            meron_core::elog!("scheduled mail: {err:#}");
            false
        }) {}
    }
}

/// Send the message due first, if any is, file its copy in Sent and announce
/// it; reports whether one was due.
async fn send_next(engine: &Arc<Engine>, out: &Writer) -> anyhow::Result<bool> {
    scheduled::send_next_due(
        engine,
        None,
        &mut |sent| {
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
                engine,
                out,
                message.account,
                message.raw,
                move |result| async move {
                    if let Err(err) = scheduled::filed(&filing, &id, result) {
                        meron_core::elog!("scheduled mail filing: {err:#}");
                    }
                    emit(&filing_out, "scheduled.changed", json!({})).await;
                },
            );
            let out = out.clone();
            tokio::spawn(async move { emit(&out, "scheduled.sent", announce).await });
        },
        &mut || {
            let out = out.clone();
            async move { emit(&out, "scheduled.changed", json!({})).await }
        },
    )
    .await
}

/// `worker.outboxNext`: when a multi-user server is to have the outbox run
/// next, in Unix seconds, or null while nothing waits. A worker runs no
/// scheduler of its own: it comes and goes.
pub(crate) fn next(engine: &Engine) -> anyhow::Result<Value> {
    Ok(json!({ "next": scheduled::next_pending_at(engine)? }))
}

/// `worker.outboxRun`: send the message due first, if any is, and discard the
/// drafts queued messages were made from; answers as `worker.outboxNext`. One
/// message a run, so that a worker being closed ends after the one it is
/// sending, however many are due.
pub(crate) async fn run_once(engine: &Arc<Engine>, out: &Writer) -> anyhow::Result<Value> {
    send_next(engine, out).await?;
    scheduled::clean_drafts_on_server(engine).await?;
    next(engine)
}

/// What one user's outbox may hold on a multi-user server, whose disk the
/// attachments kept in it take.
const MAX_WAITING: i64 = 200;
const MAX_WAITING_BYTES: i64 = 256 << 20;

/// Refuses a `scheduled.create` a worker's outbox has no room for.
pub(crate) fn check_room(engine: &Engine, params: &Value) -> anyhow::Result<()> {
    let (count, bytes) = scheduled::size(engine)?;
    let attached: usize = params["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|attachment| attachment["data"].as_str())
        .map(str::len)
        .sum();
    anyhow::ensure!(
        count < MAX_WAITING && bytes + attached as i64 <= MAX_WAITING_BYTES,
        "too much mail is waiting to be sent: wait for some to go, or send this one now"
    );
    Ok(())
}

async fn run_draft_cleanup(engine: Arc<Engine>) {
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        if let Err(err) = scheduled::clean_drafts(&engine, None).await {
            meron_core::elog!("scheduled draft cleanup: {err:#}");
        }
    }
}
