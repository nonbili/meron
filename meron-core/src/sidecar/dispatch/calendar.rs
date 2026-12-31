use serde_json::{Value, json};
use std::sync::Arc;

use meron_core::calendar::transfer;
use meron_core::engine::Engine;
use meron_core::protocol::Request;

use crate::sidecar::params::*;
use crate::{Writer, emit};

/// Calendar files, which the desktop bridge reads and writes for the user
/// (`calendar.previewImport`, `calendar.importIcs`, `calendar.exportIcs`);
/// the rest of the calendar is the shared command layer's.
pub(crate) async fn dispatch(
    engine: &Arc<Engine>,
    req: &Request,
    out: &Writer,
) -> anyhow::Result<Value> {
    let p = &req.params;
    let (result, into) = match req.method.as_str() {
        "calendar.previewImport" | "calendar.importIcs" => {
            let preview = req.method == "calendar.previewImport";
            let ics = req_str(p, "ics")?;
            let into = p
                .get("calendar")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let summary = transfer::import(&mut engine.db.lock().unwrap(), &ics, into, preview)?;
            if preview || summary.imported == 0 {
                return Ok(json!(summary));
            }
            (json!(summary), into)
        }

        "calendar.exportIcs" => {
            let ics = transfer::export(
                &engine.db.lock().unwrap(),
                p.get("event_id").and_then(Value::as_str),
                p.get("calendar")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )?;
            // The desktop host's JSON-lines reader accepts a 16 MiB line.
            anyhow::ensure!(
                serde_json::to_string(&ics)?.len() < 15 * 1024 * 1024,
                "Calendar exceeds the export size limit"
            );
            return Ok(json!({ "ics": ics }));
        }

        other => return Err(anyhow::anyhow!("unknown method: {other}")),
    };

    // Only an import that brought events in reaches here; any surface
    // showing the calendar re-reads.
    emit(out, "calendar.changed", json!({ "method": req.method })).await;
    // Events imported into a synced calendar go to its server.
    if !into.is_empty() {
        super::caldav::spawn_sync_for_calendars(engine, out, &[into]);
    }
    Ok(result)
}
