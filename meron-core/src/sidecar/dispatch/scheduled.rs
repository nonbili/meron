//! The desktop's scheduler for the outbox, whose commands the shared
//! command layer answers (`meron_core::commands`).

use meron_core::engine::{Engine, scheduled};
use serde_json::json;
use std::{sync::Arc, time::Duration};

use crate::{Writer, emit};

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
                            meron_core::elog!("scheduled mail filing: {err:#}");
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
            meron_core::elog!("scheduled mail: {err:#}");
        }
    }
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
