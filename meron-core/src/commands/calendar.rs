//! The calendar: local events and those synced with a CalDAV calendar
//! (`calendar.*`), and invitations in mail (`invite.*`). Importing and
//! exporting files stay the host's, which reads and writes them.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{CommandHost, req_str};
use crate::calendar::events;
use crate::engine::Engine;

/// Answer one calendar or invitation command.
pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    command: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    let result = match command {
        "calendar.events" => {
            let from = p.get("from").and_then(Value::as_i64).unwrap_or(0);
            let to = p.get("to").and_then(Value::as_i64).unwrap_or(0);
            let include_tasks = p
                .get("include_tasks")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let hidden_calendars = p
                .get("hidden_calendars")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            // The client's IANA zone, which a browser's needn't be the host's.
            let time_zone = p.get("time_zone").and_then(Value::as_str);
            return events::events_view_payload(
                &engine.db.lock().unwrap(),
                from,
                to,
                include_tasks,
                &hidden_calendars,
                time_zone,
            );
        }
        "calendar.get" => {
            let event_id = req_str(p, "event_id")?;
            return events::event_payload(&engine.db.lock().unwrap(), &event_id);
        }
        "calendar.create" => events::create_event(
            &engine.db.lock().unwrap(),
            &events::EventInput::from_params(p),
        )?,
        "calendar.update" => {
            let event_id = req_str(p, "event_id")?;
            events::update_event(
                &engine.db.lock().unwrap(),
                &event_id,
                &events::EventInput::from_params(p),
            )?
        }
        "calendar.delete" => {
            let event_id = req_str(p, "event_id")?;
            // A date named is only ever that date: never the series instead.
            let recurrence_id = match p.get("recurrence_id") {
                None | Some(Value::Null) => None,
                Some(id) => Some(
                    id.as_i64()
                        .ok_or_else(|| anyhow::anyhow!("invalid recurrence_id"))?,
                ),
            };
            let db = engine.db.lock().unwrap();
            match recurrence_id {
                Some(recurrence_id) => events::delete_occurrence(&db, &event_id, recurrence_id)?,
                None => events::delete_event(&db, &event_id)?,
            }
        }
        "calendar.restore" => {
            let restore = p.get("restore").cloned().unwrap_or(Value::Null);
            events::restore_event(&engine.db.lock().unwrap(), &restore)?
        }
        "invite.addToCalendar" => {
            let message = req_str(p, "message")?;
            let thread_id = req_str(p, "thread_id").unwrap_or_default();
            let event_id = crate::calendar::add_to_calendar(
                &engine.db.lock().unwrap(),
                &message,
                &thread_id,
                &crate::parse::media_root(),
            )?;
            json!({ "ok": true, "event_id": event_id })
        }
        "invite.removeFromCalendar" => {
            let message = req_str(p, "message")?;
            crate::calendar::remove_from_calendar(
                &engine.db.lock().unwrap(),
                &message,
                &crate::parse::media_root(),
            )?;
            json!({ "ok": true })
        }
        "invite.respond" => return respond_invite(engine, host, p).await,
        other => return Err(anyhow::anyhow!("unknown command: {other}")),
    };
    // Only changes reach here: any surface showing the calendar reads again.
    host.calendar_changed(command);
    // An edit to a synced event goes to its server straight away; only the
    // calendars it touched, so one set to sync only when asked is not asked
    // by an edit elsewhere.
    let calendars: Vec<String> = [
        &result["event"]["calendar"],
        &result["restore"]["calendar"],
        &result["moved_from"],
    ]
    .iter()
    .filter_map(|calendar| calendar.as_str())
    .filter(|calendar| !calendar.is_empty())
    .map(str::to_string)
    .collect();
    if !calendars.is_empty() {
        host.sync_calendars(Some(calendars));
    }
    Ok(result)
}

/// Answer an invitation in mail (`response`: accepted, tentative or
/// declined): the reply goes to the organizer and its copy to Sent, and the
/// calendar follows.
pub async fn respond_invite(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: &Value,
) -> anyhow::Result<Value> {
    let message = req_str(p, "message")?;
    let thread_id = req_str(p, "thread_id").unwrap_or_default();
    let response = req_str(p, "response")?;
    let response = crate::calendar::Response::parse(&response)
        .ok_or_else(|| anyhow::anyhow!("unknown invitation response: {response}"))?;
    let responded = crate::calendar::respond(
        engine,
        &message,
        &thread_id,
        response,
        &engine.host.media_root(),
    )
    .await?;
    host.sent(responded.account, responded.raw);
    host.calendar_changed("invite.respond");
    Ok(json!({
        "ok": true,
        "response": response.as_str(),
        "event_id": responded.event_id,
    }))
}
