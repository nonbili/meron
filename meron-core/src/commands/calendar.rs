//! The calendar: local events and those synced with a CalDAV calendar
//! (`calendar.*`), and invitations in mail (`invite.*`). Importing and
//! exporting files stay the host's, which reads and writes them.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{
    CalendarDeleteParams, CalendarEventsParams, CalendarGetParams, CalendarGuestSenderParams,
    CalendarUpdateParams, CommandHost, InviteParams, InviteRespondParams, RestoreParams, parse,
};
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
            let p: CalendarEventsParams = parse(command, p)?;
            let hidden_calendars: Vec<&str> =
                p.hidden_calendars.iter().map(String::as_str).collect();
            return events::events_view_payload(
                &engine.db.lock().unwrap(),
                p.from,
                p.to,
                p.include_tasks,
                &hidden_calendars,
                p.time_zone.as_deref(),
            );
        }
        "calendar.get" => {
            let p: CalendarGetParams = parse(command, p)?;
            return events::event_payload(&engine.db.lock().unwrap(), &p.event_id, p.occurrence);
        }
        "calendar.guestSender" => {
            let p: CalendarGuestSenderParams = parse(command, p)?;
            let sender = events::guest_sender(
                &engine.db.lock().unwrap(),
                &p.event_id,
                &p.calendar,
                &p.send_from,
            )?;
            return Ok(json!(sender));
        }
        "calendar.create" => {
            let input: events::EventInput = parse(command, p)?;
            events::create_event(&engine.db.lock().unwrap(), &input)?
        }
        "calendar.update" => {
            let p: CalendarUpdateParams = parse(command, p)?;
            events::update_event(&engine.db.lock().unwrap(), &p.event_id, &p.input)?
        }
        "calendar.delete" => {
            let p: CalendarDeleteParams = parse(command, p)?;
            let db = engine.db.lock().unwrap();
            match p.recurrence_id {
                Some(recurrence_id) => events::delete_occurrence(&db, &p.event_id, recurrence_id)?,
                None => events::delete_event(&db, &p.event_id)?,
            }
        }
        "calendar.restore" => {
            let p: RestoreParams = parse(command, p)?;
            events::restore_event(&engine.db.lock().unwrap(), &p.restore)?
        }
        "invite.addToCalendar" => {
            let p: InviteParams = parse(command, p)?;
            let event_id = crate::calendar::add_to_calendar(
                &engine.db.lock().unwrap(),
                &p.message,
                &p.thread_id,
                &crate::parse::media_root(),
            )?;
            json!({ "ok": true, "event_id": event_id })
        }
        "invite.removeFromCalendar" => {
            let p: InviteParams = parse(command, p)?;
            crate::calendar::remove_from_calendar(
                &engine.db.lock().unwrap(),
                &p.message,
                &crate::parse::media_root(),
            )?;
            json!({ "ok": true })
        }
        "invite.respond" => return respond_invite(engine, host, p).await,
        other => return Err(anyhow::anyhow!("unknown command: {other}")),
    };
    // Only changes reach here: any surface showing the calendar reads again.
    host.calendar_changed(command);
    // Guests to tell: their mail is in the outbox.
    if result["mailed"].as_i64().unwrap_or(0) > 0 {
        host.outbox_changed();
    }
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
/// calendar follows. Mobile asks too, with the same JSON.
pub async fn respond_invite(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: &Value,
) -> anyhow::Result<Value> {
    let p: InviteRespondParams = parse("invite.respond", p)?;
    let response = crate::calendar::Response::parse(&p.response)
        .ok_or_else(|| anyhow::anyhow!("unknown invitation response: {}", p.response))?;
    let responded = crate::calendar::respond(
        engine,
        &p.message,
        &p.thread_id,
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
