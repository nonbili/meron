//! The local calendar: the shape both frontends render for a range of days,
//! and the writes behind its editor.
//!
//! Events the user typed in, and the invitations they accepted (filed by
//! [`super::respond`]), on this device or in a synced CalDAV calendar. A month view
//! asks for a range and gets back occurrences — a repeating event expanded,
//! by calcard, from its own rule — with the open tasks due in it alongside.

#[cfg(test)]
mod tests;

pub(crate) mod answers;
mod guests;
mod invitations;
mod recurrence;
pub use answers::{record_answer, record_downloaded_answers};
pub(crate) use guests::MAILED_HERE;
pub use guests::{Guest, GuestSender, guest_sender};
pub use invitations::{
    AUTO_ADD_INVITES_SETTING_KEY, AUTO_ADDED_RESPONSE, apply_cached_updates, apply_invite_update,
    auto_file_invite, link_synced_invite, record_invite_event, server_answer,
};
pub(crate) use recurrence::{
    OCCURRENCE_RESPONSE, date_lines, early_occurrence_start, excludes_occurrence, first_day,
    has_exceptions, keep_floating_times, rrule_ics, rule_tz,
};
use recurrence::{occurrences, place_rule, series_zone, settle_rule};

use anyhow::{Result, anyhow};
use calcard::common::timezone::Tz;
use chrono::{Datelike, NaiveDate, TimeZone};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::caldav;
use crate::store::{self, CalendarEvent, Task};

const DAY: i64 = 86_400;

/// The setting naming the synced calendar (`dav_calendars.id`) accepted
/// invitations are filed in; unset or empty for this device.
pub const INVITE_CALENDAR_SETTING_KEY: &str = "invite_calendar";

/// The setting that turns this device's own calendar off (`false`); on when
/// unset. See [`local_calendar_off`].
pub const LOCAL_CALENDAR_SETTING_KEY: &str = "local_calendar_enabled";

/// Whether this device's calendar is switched off: its events are kept, but
/// neither shown nor alerted, and nothing new is filed there that a synced
/// calendar can take. Only while there is such a calendar, so events always
/// have somewhere to go.
pub fn local_calendar_off(conn: &Connection) -> Result<bool> {
    let key = LOCAL_CALENDAR_SETTING_KEY.to_string();
    let stored = store::settings_get(conn, std::slice::from_ref(&key))?;
    Ok(stored[&key] == false && first_writable_calendar(conn)?.is_some())
}

/// The first synced calendar events can be written to, in the order the
/// pickers list them.
fn first_writable_calendar(conn: &Connection) -> Result<Option<caldav::store::DavCalendar>> {
    Ok(caldav::store::all_calendars(conn)?
        .into_iter()
        .find(|c| c.enabled && !c.read_only && c.supports("VEVENT")))
}

/// Whether `event` is an invitation that is only ever filed on this device:
/// one added before any answer, one date of a series, or one that came
/// encrypted. It still shows with this device's calendar off, or the meeting
/// would go unseen.
fn only_kept_here(conn: &Connection, event: &CalendarEvent) -> Result<bool> {
    Ok(event.calendar.is_empty()
        && !event.invite_uid.is_empty()
        && matches!(
            event.response.as_str(),
            "accepted" | "tentative" | invitations::AUTO_ADDED_RESPONSE
        )
        && (event.response == invitations::AUTO_ADDED_RESPONSE
            || event.recurrence_id != 0
            || store::invite_encrypted(
                conn,
                &event.account,
                &event.invite_uid,
                &event.message_id,
            )?))
}

/// What the editor sends to keep an event's own repeat rule, one the
/// editor cannot say (see [`super::rrule`]).
pub const CUSTOM_REPEAT: &str = "custom";

/// What the editor sends to create or change an event made here. Each field
/// reads leniently: a value of the wrong type is its empty one (or, for
/// `recurrence_id`, one no series has), never an error.
#[derive(Debug, Default, Clone, PartialEq, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(transform = lenient::require_alerts))]
pub struct EventInput {
    #[serde(default, deserialize_with = "lenient::text")]
    pub title: String,
    #[serde(default, deserialize_with = "lenient::text")]
    pub notes: String,
    #[serde(default, deserialize_with = "lenient::text")]
    pub location: String,
    /// In Unix seconds.
    #[serde(default, deserialize_with = "lenient::int")]
    pub start: i64,
    #[serde(default, deserialize_with = "lenient::int")]
    pub end: i64,
    #[serde(default, deserialize_with = "lenient::flag")]
    pub all_day: bool,
    /// Empty for once, a plain choice (`weekly`), or an RRULE the custom
    /// repeat editor made (see [`super::rrule`]).
    #[serde(default, deserialize_with = "lenient::text")]
    pub repeat: String,
    /// When editing a repeating event, the start of the occurrence the editor
    /// was opened on: `start`/`end` are then that occurrence's new times, and
    /// the series moves by the same amount. 0 for the series itself.
    #[serde(default, deserialize_with = "lenient::int")]
    pub occurrence_start: i64,
    /// Changing one occurrence of a repeating event alone: when its rule
    /// puts it (the `occurrence` `calendar.events` gives it). `start`/`end`
    /// and the texts are then that occurrence's own, and the series, its
    /// repeat and its calendar stay as they are. `None` for the whole series.
    #[serde(default, deserialize_with = "lenient::recurrence_id")]
    pub recurrence_id: Option<i64>,
    /// The event's own alerts, in minutes (days, all day) before it; null
    /// follows the app-wide default. Left out keeps the event's (`None`),
    /// for a caller that doesn't know them: the schema has editors send it.
    #[serde(default, deserialize_with = "lenient::alerts")]
    pub alerts: Option<Option<Vec<i64>>>,
    /// The synced calendar (`dav_calendars.id`) the event goes in; empty for
    /// this device. `None` leaves an edited event where it is (and creates on
    /// this device); a different calendar on update moves it there.
    #[serde(default, deserialize_with = "lenient::calendar")]
    pub calendar: Option<String>,
    /// On update, the fields as the editor showed them when it opened. A
    /// field still equal to them was not edited, so a synced event keeps
    /// whatever its server changed it to meanwhile instead of the stale value.
    #[serde(default, deserialize_with = "lenient::original")]
    pub original: Option<Box<EventInput>>,
    /// Whether `repeat` is the rule as the editor showed it for the start
    /// being saved, the editor having moved it with that start itself. Left
    /// unsaid, an editor that sends `original` is taken to; one that cannot
    /// place a series' days in its own zone (mobile's) says it does not, and
    /// a rule left as it was is then moved here, in the series' zone.
    #[serde(default, deserialize_with = "lenient::opt_flag")]
    pub repeat_as_shown: Option<bool>,
    /// The series' first day (`YYYY-MM-DD`) the editor placed a rule it
    /// chose for. The core moves that rule to the first day as saved, in the
    /// series' own zone, where a time change can cross midnight that the
    /// editor's own calendar does not show.
    #[serde(default, deserialize_with = "lenient::opt_text")]
    pub repeat_from: Option<String>,
    /// Who the event invites, each of them mailed when this changes or the
    /// event does. `None` leaves an edited event's guests as they are.
    #[serde(default, deserialize_with = "lenient::guests")]
    pub guests: Option<Vec<Guest>>,
    /// The mail account invitations go out from when the app sends them;
    /// empty for the calendar's own, else the first. An event with guests
    /// keeps the one it was given.
    #[serde(default, deserialize_with = "lenient::text")]
    pub send_from: String,
}

/// How [`EventInput`] reads each field, as the editor's requests always were.
mod lenient {
    use serde::{Deserialize, Deserializer};
    use serde_json::Value;

    use super::{EventInput, Guest};

    type Read<T> = Result<T, <Value as Deserializer<'static>>::Error>;

    fn value<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Value, D::Error> {
        Value::deserialize(deserializer)
    }

    pub fn text<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        Ok(value(d)?.as_str().unwrap_or_default().to_string())
    }

    pub fn int<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
        Ok(value(d)?.as_i64().unwrap_or(0))
    }

    pub fn flag<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
        Ok(value(d)?.as_bool().unwrap_or(false))
    }

    pub fn opt_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
        Ok(value(d)?.as_bool())
    }

    pub fn opt_text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
        Ok(value(d)?.as_str().map(str::to_string))
    }

    /// Trimmed.
    pub fn calendar<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
        Ok(value(d)?
            .as_str()
            .map(|calendar| calendar.trim().to_string()))
    }

    /// Named but not a number: kept as one no series has, so the update is
    /// refused rather than widened to the whole series.
    pub fn recurrence_id<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        Ok(match value(d)? {
            Value::Null => None,
            id => Some(id.as_i64().unwrap_or(i64::MIN)),
        })
    }

    /// There (even null): the event's own, which anything but a list resets
    /// to the default; numbers only.
    pub fn alerts<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<Vec<i64>>>, D::Error> {
        Ok(Some(value(d)?.as_array().map(|alerts| {
            alerts.iter().filter_map(Value::as_i64).collect()
        })))
    }

    /// Anything but a list leaves the guests alone; one of its entries that
    /// does not read stays as an address no one has, to be refused.
    pub fn guests<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<Guest>>, D::Error> {
        Ok(value(d)?.as_array().map(|guests| {
            guests
                .iter()
                .map(|guest| Guest::deserialize(guest).unwrap_or_default())
                .collect()
        }))
    }

    pub fn original<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Box<EventInput>>, D::Error> {
        let original = value(d)?;
        Ok(original
            .is_object()
            .then(|| Box::new(EventInput::from_params(&original))))
    }

    /// Every field reads: never an error.
    pub(super) fn from_value(params: &Value) -> Read<EventInput> {
        EventInput::deserialize(params.clone())
    }

    /// An editor says what alerts it means: null for the default. Nothing
    /// stands in for it, so it has no default either.
    #[cfg(feature = "schema")]
    pub fn require_alerts(schema: &mut schemars::Schema) {
        if let Some(alerts) = schema
            .get_mut("properties")
            .and_then(|properties| properties.get_mut("alerts"))
            .and_then(serde_json::Value::as_object_mut)
        {
            alerts.remove("default");
        }
        if let Some(required) = schema
            .ensure_object()
            .entry("required")
            .or_insert_with(|| serde_json::json!([]))
            .as_array_mut()
        {
            required.push("alerts".into());
        }
    }
}

/// Alerts an event can carry on its own, like Apple Calendar's "Alert" and
/// "Second Alert".
pub const MAX_ALERTS: usize = 2;

/// The longest timed alert lead the core accepts, in minutes: one week.
pub const MAX_ALERT_MINUTES: i64 = 7 * 24 * 60;

/// The longest all-day alert lead the core accepts, in days.
pub const MAX_ALL_DAY_ALERT_DAYS: i64 = 7;

/// Keep the alerts a client sent that the core can schedule: in range for the
/// kind of event, no repeats, at most [`MAX_ALERTS`], in the order given.
fn sanitize_alerts(alerts: &[i64], all_day: bool) -> Vec<i64> {
    let max = if all_day {
        MAX_ALL_DAY_ALERT_DAYS
    } else {
        MAX_ALERT_MINUTES
    };
    let mut out = Vec::new();
    for &lead in alerts {
        if (0..=max).contains(&lead) && !out.contains(&lead) {
            out.push(lead);
        }
    }
    out.truncate(MAX_ALERTS);
    out
}

impl EventInput {
    /// The editor's request, each field read leniently; anything but an
    /// object is an empty input.
    pub fn from_params(params: &Value) -> Self {
        if !params.is_object() {
            return Self::default();
        }
        lenient::from_value(params).expect("every field reads")
    }
}

/// Apply `input` to `event`: an all-day event covers whole UTC days, an end
/// never precedes its start, and a repeating timed event remembers the zone
/// its wall-clock time belongs to.
fn apply_input(event: &mut CalendarEvent, input: &EventInput) -> Result<()> {
    if input.start <= 0 {
        return Err(anyhow!("an event needs a start"));
    }
    let repeat = input.repeat.trim();
    let (start, end) = if input.all_day {
        let start = input.start.div_euclid(DAY) * DAY;
        let end = (input.end.max(input.start) + DAY - 1).div_euclid(DAY) * DAY;
        (start, end.max(start + DAY))
    } else {
        (input.start, input.end.max(input.start))
    };
    event.title = input.title.trim().to_string();
    event.notes = input.notes.trim().to_string();
    event.location = input.location.trim().to_string();
    event.start_at = start;
    event.end_at = end;
    set_all_day(event, input.all_day);
    event.recurring = !repeat.is_empty();
    // A repeat keeps the zone it was made in: edited after travelling, it must
    // not take on the new zone's DST rules.
    event.tzid = if !event.recurring || input.all_day {
        String::new()
    } else if event.tzid.is_empty() {
        super::local_tzid().unwrap_or_default()
    } else {
        event.tzid.clone()
    };
    event.rrule = super::rrule::from_editor(repeat)?;
    apply_alerts(event, input);
    Ok(())
}

/// Alerts count minutes for a timed event and days for an all-day one, so a
/// switch between the two follows the default until alerts are set again.
fn set_all_day(event: &mut CalendarEvent, all_day: bool) {
    if event.all_day != all_day {
        event.alerts = None;
    }
    event.all_day = all_day;
}

fn apply_alerts(event: &mut CalendarEvent, input: &EventInput) {
    if let Some(alerts) = &input.alerts {
        event.alerts = alerts
            .as_deref()
            .map(|alerts| sanitize_alerts(alerts, event.all_day));
    }
}

pub fn create_event(conn: &Connection, input: &EventInput) -> Result<Value> {
    let mut event = CalendarEvent {
        id: crate::tasks::new_id("event"),
        ..Default::default()
    };
    apply_input(&mut event, input)?;
    settle_rule(&CalendarEvent::default(), &mut event, true)?;
    // The event and its upload together: a sync on another connection (on
    // mobile, one an earlier edit started) must not find one without the other.
    let tx = conn.unchecked_transaction()?;
    if let Some(calendar) = input.calendar.as_deref().filter(|c| !c.is_empty()) {
        let calendar = writable_calendar(&tx, calendar)?;
        caldav::queue_new_event(&tx, &calendar, &mut event)?;
    }
    let saved = store::save_event(&tx, &event)?;
    let mut result = json!({ "event": event_json(&saved) });
    guests::settle(&tx, None, &saved.id, Some(input), &mut result)?;
    tx.commit()?;
    Ok(result)
}

/// A synced calendar events can be written to, or why not.
pub(super) fn writable_calendar(conn: &Connection, id: &str) -> Result<caldav::store::DavCalendar> {
    let calendar = caldav::store::calendar(conn, id)?
        .filter(|c| c.enabled)
        .ok_or_else(|| anyhow!("no such calendar: {id}"))?;
    if calendar.read_only || !calendar.supports("VEVENT") {
        return Err(anyhow!("calendar {} is read-only", calendar.name));
    }
    Ok(calendar)
}

/// Change an event made here. An accepted invitation's time and title are the
/// organizer's, so only its notes, alerts and calendar are the user's to edit
/// (see [`update_filed_invite`]). Read and
/// written in one transaction: a sync on another connection (mobile's) must
/// not change or remove the event between the two.
pub fn update_event(conn: &Connection, id: &str, input: &EventInput) -> Result<Value> {
    let tx = conn.unchecked_transaction()?;
    let before = store::event(&tx, id)?;
    let mut result = update_event_in(&tx, id, input)?;
    match (&before, input.recurrence_id) {
        (Some(before), Some(at)) => {
            guests::settle_date(&tx, before, at, &mut result)?;
        }
        _ => guests::settle(&tx, before.as_ref(), id, Some(input), &mut result)?,
    }
    tx.commit()?;
    Ok(result)
}

fn update_event_in(conn: &Connection, id: &str, input: &EventInput) -> Result<Value> {
    let repeat_from = input
        .repeat_from
        .as_deref()
        .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok());
    let mut event = store::event(conn, id)?.ok_or_else(|| anyhow!("no such event: {id}"))?;
    // One date asked for is never widened to the series, even one that has
    // stopped repeating meanwhile: that is refused instead.
    if let Some(recurrence_id) = input.recurrence_id {
        return set_own_occurrence(conn, event, recurrence_id, Some(input));
    }
    // An editor that says what it opened with (desktop's) shows a repeat as
    // of the start being saved, and moves it with that start itself; so is
    // one chosen in this edit. Otherwise a series' own rule is moved here.
    // An editor that says outright is taken at its word: one that left the
    // rule as it was wants the latest stored rule moved here, even when a
    // sync changed it while the editor was open.
    let rule_as_shown = input.repeat_as_shown.unwrap_or_else(|| {
        input.original.is_some()
            || super::rrule::from_editor(&input.repeat).is_ok_and(|rule| rule != event.rrule)
    });
    // A picker left as it opened is not a move, even if the event has since
    // moved elsewhere (another window, a sync).
    let opened_in = input
        .original
        .as_deref()
        .and_then(|o| o.calendar.as_deref());
    let target = match input.calendar.as_deref() {
        Some(calendar) if Some(calendar) != opened_in => calendar.to_string(),
        _ => event.calendar.clone(),
    };
    let moving = target != event.calendar;
    let destination = match target.as_str() {
        "" => None,
        id => Some(writable_calendar(conn, id)?),
    };
    if !event.invite_uid.is_empty() {
        return update_filed_invite(conn, event, input, destination);
    }
    let synced = !event.calendar.is_empty();
    if synced || !event.ics.is_empty() {
        if synced {
            writable_calendar(conn, &event.calendar)?;
        }
        let before = event.clone();
        let mut input = series_input(&event, &unedited_from_store(input, &before));
        // A repeat the editor cannot represent, such as a series with
        // occurrence exceptions, comes back as `custom` to keep it.
        let keep_custom = before.recurring
            && before.rrule.is_empty()
            && input.repeat.trim().eq_ignore_ascii_case(CUSTOM_REPEAT);
        if keep_custom {
            input.repeat.clear();
        }
        apply_input(&mut event, &input)?;
        if keep_custom {
            event.recurring = true;
        }
        // A save that moved nothing keeps how the server times the event: a
        // UTC series must not become one in this device's zone, which DST
        // would then shift.
        let same_timing = event.start_at == before.start_at
            && event.end_at == before.end_at
            && event.all_day == before.all_day
            && event.recurring == before.recurring
            && event.rrule == before.rrule;
        // A series moved to another time keeps its zone too, UTC included;
        // only one that starts repeating here takes this device's.
        let still_a_timed_series =
            before.recurring && !before.all_day && event.recurring && !event.all_day;
        if keep_custom || same_timing || still_a_timed_series {
            event.tzid = before.tzid.clone();
        }
        place_rule(&mut event, repeat_from);
        settle_rule(&before, &mut event, rule_as_shown)?;
        event.ics = caldav::ics::patch(&before.ics, &before, &event);
        // Dates excluded or changed on their own move with the series, and
        // go with its repeat.
        if before.recurring && event.recurring {
            event.ics = recurrence::rebase_exceptions(&event.ics, &before, &event);
            // Repeating differently: exceptions for dates it no longer has go.
            if before.rrule != event.rrule {
                event.ics = recurrence::prune_exceptions(&event);
            }
        } else if before.recurring {
            event.ics = recurrence::without_overrides(&event.ics);
        }
        if !moving {
            let saved = store::save_event(conn, &event)?;
            if synced {
                caldav::store::mark_changed(conn, &saved.id)?;
            }
            return Ok(json!({ "event": event_json(&saved) }));
        }
        if !synced {
            let calendar = destination
                .as_ref()
                .expect("moving from the local calendar");
            event.calendar = calendar.id.clone();
            caldav::requeue_restored_event(conn, calendar, &mut event)?;
            let saved = store::save_event(conn, &event)?;
            return Ok(json!({ "event": event_json(&saved) }));
        }
        // Moving: deleted from the calendar it leaves, created (with the same
        // UID) in the one it goes to. Moved on again before that copy was
        // sent, deletions waiting for it wait for the newest copy instead.
        let unsent_copy = caldav::store::object_for_event(conn, id)?
            .filter(|object| object.state == caldav::store::CREATED);
        match &destination {
            Some(calendar) => {
                let source = caldav::store::detach_for_move(conn, id)?;
                event.calendar = calendar.id.clone();
                caldav::requeue_restored_event(conn, calendar, &mut event)?;
                let arrival = caldav::store::object_for_event(conn, id)?;
                // The old copy goes only once the new one is on its server.
                if let Some(arrival) = &arrival {
                    if let Some(source) = &source {
                        caldav::store::link_move(conn, source, &arrival.url)?;
                    }
                    if let Some(copy) = &unsent_copy {
                        caldav::store::retarget_moves(conn, &copy.url, &arrival.url)?;
                    }
                }
            }
            // This device repeats only by the rules the editor names.
            None if event.recurring && event.rrule.is_empty() => {
                return Err(anyhow!(
                    "this event repeats by a rule only its calendar server can keep; \
                     choose a repeat before moving it to this device"
                ));
            }
            None => {
                caldav::store::detach_for_move(conn, id)?;
                // Here for good: whatever waited for a copy elsewhere goes.
                if let Some(copy) = &unsent_copy {
                    caldav::store::retarget_moves(conn, &copy.url, "")?;
                }
                keep_floating_times(&mut event);
                event.calendar.clear();
                // Its data goes, but for dates excluded or changed on their
                // own, which this device keeps the way a server does.
                // So are the guests this app mails.
                if !(event.recurring && recurrence::has_exceptions(&event.ics)
                    || guests::mailed_here(conn, &before))
                {
                    event.ics.clear();
                }
            }
        }
        let saved = store::save_event(conn, &event)?;
        // The calendar it left has a deletion to send.
        return Ok(json!({ "event": event_json(&saved), "moved_from": before.calendar }));
    }
    let before = event.clone();
    let input = series_input(&event, input);
    apply_input(&mut event, &input)?;
    // A timed series keeps the zone it repeats in, UTC (no zone) for one
    // brought here from a calendar that kept it so.
    if before.recurring && !before.all_day && event.recurring && !event.all_day {
        event.tzid = before.tzid.clone();
    }
    place_rule(&mut event, repeat_from);
    settle_rule(&before, &mut event, rule_as_shown)?;
    if let Some(calendar) = &destination {
        caldav::queue_new_event(conn, calendar, &mut event)?;
    }
    let saved = store::save_event(conn, &event)?;
    Ok(json!({ "event": event_json(&saved) }))
}

/// Change an accepted invitation: its time and title are the organizer's, so
/// only its notes and alerts, and the calendar it is filed in. It keeps the
/// organizer's UID wherever it goes, so their updates still find it.
fn update_filed_invite(
    conn: &Connection,
    mut event: CalendarEvent,
    input: &EventInput,
    destination: Option<caldav::store::DavCalendar>,
) -> Result<Value> {
    let before = event.clone();
    let synced = !before.calendar.is_empty();
    if synced {
        writable_calendar(conn, &before.calendar)?;
    }
    event.notes = input.notes.trim().to_string();
    apply_alerts(&mut event, input);
    let moving = destination.as_ref().map_or("", |c| c.id.as_str()) != before.calendar;
    // Notes are the event's description wherever a server keeps it.
    if synced || moving {
        keep_own_notes(&mut event);
    }
    if !moving {
        let saved = store::save_event(conn, &event)?;
        if synced {
            caldav::store::mark_changed(conn, &saved.id)?;
        }
        return Ok(json!({ "event": event_json(&saved) }));
    }
    if event.recurrence_id != 0 {
        return Err(anyhow!(
            "one date of an invitation stays in this device's calendar"
        ));
    }
    // Answering files it where answers go; until then it stays here.
    if event.response == AUTO_ADDED_RESPONSE {
        return Err(anyhow!(
            "an unanswered invitation stays in this device's calendar"
        ));
    }
    // Moving: as an event made here moves (see `update_event_in`).
    let unsent_copy = caldav::store::object_for_event(conn, &event.id)?
        .filter(|object| object.state == caldav::store::CREATED);
    let source = if synced {
        caldav::store::detach_for_move(conn, &event.id)?
    } else {
        None
    };
    match &destination {
        Some(calendar) => {
            event.calendar = calendar.id.clone();
            // The calendar has its own copy already (its server's
            // scheduling put it there): that copy's object becomes this
            // invitation's, and what was filed here goes onto it.
            match invitations::synced_copy(conn, &event.invite_uid, Some(&calendar.id))? {
                Some(copy) => {
                    let object = caldav::store::object_for_event(conn, &copy.id)?;
                    store::delete_event(conn, &copy.id)?;
                    // One with the organizer's newer revision keeps it, with
                    // the answer and notes given here.
                    if invite_revision(&copy.ics) > invite_revision(&event.ics) {
                        event = onto_copy(&event, copy);
                    }
                    if let Some(object) = object {
                        caldav::store::save_object(
                            conn,
                            &caldav::store::DavObject {
                                local_id: event.id.clone(),
                                state: caldav::store::CHANGED.into(),
                                ..object
                            },
                        )?;
                    }
                }
                None => caldav::requeue_restored_event(conn, calendar, &mut event)?,
            }
            if let Some(arrival) = caldav::store::object_for_event(conn, &event.id)? {
                if let Some(source) = &source {
                    caldav::store::link_move(conn, source, &arrival.url)?;
                }
                if let Some(copy) = &unsent_copy {
                    caldav::store::retarget_moves(conn, &copy.url, &arrival.url)?;
                }
            }
        }
        None => {
            if let Some(copy) = &unsent_copy {
                caldav::store::retarget_moves(conn, &copy.url, "")?;
            }
            event.calendar.clear();
        }
    }
    let saved = store::save_event(conn, &event)?;
    store::mark_event_placed(conn, &saved.id)?;
    Ok(json!({ "event": event_json(&saved), "moved_from": before.calendar }))
}

/// The organizer's revision (SEQUENCE) of an invitation's calendar data.
fn invite_revision(ics: &str) -> i64 {
    crate::calendar::parse_invite(ics).map_or(0, |invite| invite.sequence)
}

/// `copy`, a synced calendar's own copy of the invitation `filed`, as that
/// invitation: which one it is, the answer, the notes and alerts given here.
fn onto_copy(filed: &CalendarEvent, copy: CalendarEvent) -> CalendarEvent {
    let mut event = CalendarEvent {
        id: filed.id.clone(),
        account: filed.account.clone(),
        thread_id: filed.thread_id.clone(),
        message_id: filed.message_id.clone(),
        invite_uid: filed.invite_uid.clone(),
        recurrence_id: filed.recurrence_id,
        response: filed.response.clone(),
        notes: filed.notes.clone(),
        alerts: filed.alerts.clone(),
        ..copy
    };
    keep_own_notes(&mut event);
    event
}

/// Write `event`'s notes into its `ics`, as the description a synced copy
/// carries: an invitation's `ics` can still hold the organizer's description
/// under notes the user wrote.
pub(crate) fn keep_own_notes(event: &mut CalendarEvent) {
    let Some(described) = caldav::ics::event_from_ics(&event.ics) else {
        return;
    };
    if described.notes.trim() != event.notes.trim() {
        let before = CalendarEvent {
            notes: described.notes,
            ..event.clone()
        };
        event.ics = caldav::ics::patch(&event.ics, &before, event);
    }
}

/// `input` with every field the editor did not change (it still equals
/// `input.original`) taken from `stored`, the event as it is now: a sync may
/// have brought a newer version since the editor opened.
fn unedited_from_store(input: &EventInput, stored: &CalendarEvent) -> EventInput {
    let Some(original) = input.original.as_deref() else {
        return input.clone();
    };
    let mut out = input.clone();
    if input.title == original.title {
        out.title = stored.title.clone();
    }
    if input.notes == original.notes {
        out.notes = stored.notes.clone();
    }
    if input.location == original.location {
        out.location = stored.location.clone();
    }
    if (input.start, input.end, input.all_day) == (original.start, original.end, original.all_day) {
        out.start = stored.start_at;
        out.end = stored.end_at;
        out.all_day = stored.all_day;
        // The series' own times, not an occurrence's.
        out.occurrence_start = 0;
    }
    // Alerts left as they opened (for the same kind of event) keep what a
    // sync brought meanwhile.
    if input.alerts == original.alerts && input.all_day == original.all_day {
        out.alerts = None;
    }
    // A rule the editor says it chose stays, even one that moved back to
    // the text it opened with.
    if input.repeat == original.repeat && input.repeat_as_shown != Some(true) {
        out.repeat = if stored.recurring && stored.rrule.is_empty() {
            CUSTOM_REPEAT.to_string()
        } else {
            stored.rrule.clone()
        };
    }
    out
}

/// An edit made on one occurrence of a repeating event, restated for the
/// series: the editor shows the occurrence it was opened on, and moving that
/// occurrence moves every one by the same amount, from the series' own start.
/// Without this, saving a later occurrence would make it the first and drop
/// the ones before it.
fn series_input(event: &CalendarEvent, input: &EventInput) -> EventInput {
    if !event.recurring || input.occurrence_start <= 0 || input.start <= 0 {
        return input.clone();
    }
    let duration = (input.end - input.start).max(0);
    let start = shift_series_start(event, input)
        .unwrap_or(event.start_at + (input.start - input.occurrence_start));
    EventInput {
        start,
        end: start + duration,
        occurrence_start: 0,
        ..input.clone()
    }
}

/// The series' new start, moved as far on the calendar and the clock as the
/// edited occurrence moved, all read in the zone the series repeats in.
/// Counting seconds instead would carry a DST change between the two into
/// every occurrence: moving a 09:00 across the change by a day would make the
/// whole series 10:00. An all-day bound is a UTC midnight, not a local time,
/// so when either side is all-day — including a switch between the two —
/// the move is counted in whole dates and the time of day comes from the edit.
fn shift_series_start(event: &CalendarEvent, input: &EventInput) -> Option<i64> {
    // A timed series' own zone, UTC included; an all-day one becoming timed
    // the zone it names, or this device's.
    let tz = match event.tzid.parse::<Tz>() {
        Ok(tz) if event.all_day && !event.tzid.is_empty() => tz,
        _ if event.all_day => super::local_tz(),
        _ => rule_tz(event),
    };
    let local = |at: i64| Some(tz.timestamp_opt(at, 0).single()?.naive_local());
    let utc = |at: i64| Some(chrono::DateTime::from_timestamp(at, 0)?.naive_utc());
    let at = |at: i64, all_day: bool| if all_day { utc(at) } else { local(at) };

    if !event.all_day && !input.all_day {
        let shifted =
            local(event.start_at)? + (local(input.start)? - local(input.occurrence_start)?);
        return Some(tz.from_local_datetime(&shifted).earliest()?.timestamp());
    }
    let days =
        at(input.start, input.all_day)?.date() - at(input.occurrence_start, event.all_day)?.date();
    let date = at(event.start_at, event.all_day)?.date() + days;
    if input.all_day {
        Some(date.and_hms_opt(0, 0, 0)?.and_utc().timestamp())
    } else {
        let time = local(input.start)?.time();
        Some(
            tz.from_local_datetime(&date.and_time(time))
                .earliest()?
                .timestamp(),
        )
    }
}

/// Remove an event. Returns it whole, so the caller can offer an undo that
/// hands it straight back to [`restore_event`].
pub fn delete_event(conn: &Connection, id: &str) -> Result<Value> {
    let tx = conn.unchecked_transaction()?;
    let event = store::event(&tx, id)?;
    let placed = store::event_placed(&tx, id)?;
    if let Some(synced) = event.as_ref().filter(|e| !e.calendar.is_empty()) {
        writable_calendar(&tx, &synced.calendar)?;
        caldav::store::mark_deleted(&tx, id)?;
    }
    let cancelled = match &event {
        Some(event) => guests::call_off(&tx, event)?,
        None => None,
    };
    store::delete_event(&tx, id)?;
    tx.commit()?;
    let mailed = cancelled.is_some();
    let mut result = json!({
        "ok": true,
        "restore": event.map(|event| {
            let mut restore = serde_json::to_value(event).unwrap_or(Value::Null);
            if placed {
                restore["placed"] = json!(true);
            }
            if let Some(mail) = cancelled {
                restore["cancelled_by"] = json!(mail);
            }
            restore
        }),
    });
    if mailed {
        result["mailed"] = json!(1);
    }
    Ok(result)
}

/// Remove the one occurrence of a repeating event its rule puts at
/// `recurrence_id`, leaving the rest of the series. Returns what an undo
/// hands [`restore_event`] to bring back that date alone.
pub fn delete_occurrence(conn: &Connection, id: &str, recurrence_id: i64) -> Result<Value> {
    let tx = conn.unchecked_transaction()?;
    let event = store::event(&tx, id)?.ok_or_else(|| anyhow!("no such event: {id}"))?;
    let mut restore = json!({
        "occurrence_of": event.id,
        "recurrence_id": recurrence_id,
        "ics": event.ics,
        "calendar": event.calendar,
    });
    let before = event.clone();
    let mut result = set_own_occurrence(&tx, event, recurrence_id, None)?;
    if let Some(mail) = guests::settle_date(&tx, &before, recurrence_id, &mut result)? {
        restore["cancelled_by"] = json!(mail);
    }
    tx.commit()?;
    result["ok"] = json!(true);
    result["restore"] = restore;
    Ok(result)
}

/// Undo [`delete_occurrence`]: the date back as it was, against the series
/// as it is now, so what changed in it since stays.
fn restore_occurrence(conn: &Connection, restore: &Value) -> Result<Value> {
    let id = restore["occurrence_of"].as_str().unwrap_or_default();
    let recurrence_id = restore["recurrence_id"]
        .as_i64()
        .ok_or_else(|| anyhow!("not an occurrence to restore"))?;
    let tx = conn.unchecked_transaction()?;
    let mut event = store::event(&tx, id)?.ok_or_else(|| anyhow!("no such event: {id}"))?;
    let synced = !event.calendar.is_empty();
    if synced {
        writable_calendar(&tx, &event.calendar)?;
    }
    if event.ics.is_empty() {
        // Nothing excluded any more (moved to this device without it).
        return Ok(json!({ "event": event_json(&event) }));
    }
    let current = event.clone();
    let before = restore["ics"].as_str().unwrap_or_default();
    event.ics = recurrence::restore_occurrence(&event.ics, before, recurrence_id)?;
    let saved = store::save_event(&tx, &event)?;
    if synced {
        caldav::store::mark_changed(&tx, &saved.id)?;
    }
    let mut result = json!({ "event": event_json(&saved) });
    // Undone before its guests were told: nobody needs to hear of it. Else
    // they are asked to that date again.
    let mail = restore["cancelled_by"].as_str().unwrap_or_default();
    if !mail.is_empty() && guests::take_back(&tx, mail)? {
        result["mailed"] = json!(1);
    } else {
        guests::settle_date(&tx, &current, recurrence_id, &mut result)?;
    }
    tx.commit()?;
    Ok(result)
}

/// One occurrence of a repeating event the user made, changed (`input`) or
/// removed (`None`) on its own: an override VEVENT, or an EXDATE, in the
/// series' calendar data, which a synced calendar's server gets as it is.
/// A series kept only on this device is given that data now; from then on it
/// is read from it, as one brought from a server is.
fn set_own_occurrence(
    conn: &Connection,
    mut event: CalendarEvent,
    recurrence_id: i64,
    input: Option<&EventInput>,
) -> Result<Value> {
    if !event.recurring {
        return Err(anyhow!("this event does not repeat"));
    }
    // An invitation's dates are the organizer's to change.
    if !event.invite_uid.is_empty() {
        return Err(anyhow!(
            "an invitation's dates are its organizer's to change"
        ));
    }
    if !recurrence::names_occurrence(&event, recurrence_id) {
        return Err(anyhow!(
            "this date is no longer in the series; it may have changed elsewhere"
        ));
    }
    let synced = !event.calendar.is_empty();
    if synced {
        writable_calendar(conn, &event.calendar)?;
    }
    if event.ics.is_empty() {
        event.ics = caldav::ics::new_ics(&event, &event.id);
    }
    let change = input.map(|input| recurrence::OwnOccurrence {
        title: &input.title,
        notes: &input.notes,
        location: &input.location,
        start: if input.all_day {
            input.start.div_euclid(DAY) * DAY
        } else {
            input.start
        },
        end: if input.all_day {
            (input.end.max(input.start) + DAY - 1).div_euclid(DAY) * DAY
        } else {
            input.end
        },
        all_day: input.all_day,
    });
    if change.as_ref().is_some_and(|change| change.start <= 0) {
        return Err(anyhow!("an event needs a start"));
    }
    event.ics = recurrence::set_occurrence(&event.ics, recurrence_id, event.all_day, change)?;
    let saved = store::save_event(conn, &event)?;
    if synced {
        caldav::store::mark_changed(conn, &saved.id)?;
    }
    Ok(json!({ "event": event_json(&saved) }))
}

pub fn restore_event(conn: &Connection, restore: &Value) -> Result<Value> {
    if restore.get("occurrence_of").is_some() {
        return restore_occurrence(conn, restore);
    }
    let event: CalendarEvent = serde_json::from_value(restore.clone())
        .map_err(|err| anyhow!("not an event to restore: {err}"))?;
    if event.id.is_empty() {
        return Err(anyhow!("not an event to restore"));
    }
    let mut event = event;
    let tx = conn.unchecked_transaction()?;
    if !event.calendar.is_empty() {
        match caldav::store::calendar(&tx, &event.calendar)?.filter(|c| c.enabled) {
            Some(calendar) => caldav::requeue_restored_event(&tx, &calendar, &mut event)?,
            // Its calendar went away meanwhile: keep the event on this device.
            // Its `ics` still describes it, repeats and all.
            None => event.calendar.clear(),
        }
    }
    // Undone before its guests were told: nobody needs to hear of it. Else
    // they are invited again.
    let mail = restore["cancelled_by"].as_str().unwrap_or_default();
    let untold = mail.is_empty() || guests::take_back(&tx, mail)?;
    if !untold {
        guests::called_on_again(&tx, &mut event);
    }
    let saved = store::save_event(&tx, &event)?;
    if restore["placed"] == true {
        store::mark_event_placed(&tx, &saved.id)?;
    }
    let mut result = json!({ "event": event_json(&saved) });
    if mail.is_empty() {
        // Nobody was to be told.
    } else if untold {
        result["mailed"] = json!(1);
    } else {
        guests::settle(&tx, None, &saved.id, None, &mut result)?;
    }
    tx.commit()?;
    Ok(result)
}

/// One event, with who it is between: more than a calendar range carries,
/// for reading it. `occurrence` is the date of a series being read
/// ([`CalendarItem::occurrence`]), which can have its own people.
pub fn event_payload(conn: &Connection, id: &str, occurrence: Option<i64>) -> Result<Value> {
    let Some(event) = store::event(conn, id)? else {
        return Ok(json!(EventDetails::default()));
    };
    let mut item = event_item(&event);
    // The answer for the date being read, which can be its own.
    let (organizer, attendees, answer) = event_people(conn, &event, occurrence);
    item.response = answer;
    // An invitation repeats by its own calendar data, not a rule of ours.
    if event.recurring
        && !event.invite_uid.is_empty()
        && item.repeat.is_empty()
        && !recurrence::is_cut_short(&event)
    {
        item.repeat = caldav::ics::event_from_ics(&event.ics)
            .map(|described| described.rrule)
            .unwrap_or_default();
    }
    Ok(json!(EventDetails {
        event: Some(item),
        organizer: Some(organizer).filter(|person| !person.addr.is_empty()),
        attendees,
        organized_elsewhere: guests::organized_elsewhere(conn, &event),
    }))
}

/// Who organizes an event and who is invited, from its calendar data: the
/// occurrence's own when it lists anyone, else the series'. Last, the user's
/// answer to a filed invitation, empty for any other event.
fn event_people(
    conn: &Connection,
    event: &CalendarEvent,
    occurrence: Option<i64>,
) -> (super::Person, Vec<super::Attendee>, String) {
    let mut answer = event.response.clone();
    let Some(ical) = super::parse_ical(&event.ics) else {
        return (Default::default(), Vec::new(), answer);
    };
    let own = occurrence.and_then(|at| recurrence::override_for(&ical, at));
    let (mut organizer, mut attendees) = own.map(super::people_of).unwrap_or_default();
    if let Some(series) = super::primary_event(&ical).map(|index| &ical.components[index]) {
        let (series_organizer, series_attendees) = super::people_of(series);
        if organizer.addr.is_empty() {
            organizer = series_organizer;
        }
        if attendees.is_empty() {
            attendees = series_attendees;
        }
    }
    if event.invite_uid.is_empty()
        && let Some(at) = occurrence
    {
        answers::apply_date_answers(&ical, at, &mut attendees);
    }
    // A filed invitation's data is as the organizer sent it, still asking:
    // the answer given here is kept beside it.
    if !event.invite_uid.is_empty() {
        let mine = store::self_addrs(conn, &event.account);
        if let Some(own) = own {
            let name = calcard::icalendar::ICalendarProperty::Other(OCCURRENCE_RESPONSE.into());
            let given_here = Some(super::text_of(own, name)).filter(|answer| !answer.is_empty());
            // Else one given to this date alone in another app, which a
            // synced calendar brings on its attendee line. Only in a copy
            // whose series has the answer as it is now: once answered again,
            // the date's line can still have the series' earlier answer.
            let up_to_date = || {
                let series = super::primary_event(&ical).map(|index| &ical.components[index]);
                series
                    .and_then(|series| super::own_partstat(series, &mine))
                    .is_some_and(|series_answer| series_answer == event.response)
            };
            let given_elsewhere = || {
                super::own_partstat(own, &mine)
                    .filter(|_| !event.calendar.is_empty() && up_to_date())
                    .filter(|answer| super::Response::parse(answer).is_some())
            };
            if let Some(own_answer) = given_here.or_else(given_elsewhere) {
                answer = own_answer;
            }
        }
        for attendee in &mut attendees {
            if super::is_mine(&attendee.addr, &mine) {
                attendee.partstat = answer.clone();
            }
        }
    }
    (organizer, attendees, answer)
}

/// Where a calendar item comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ItemSource {
    /// An event made in a calendar.
    #[default]
    Event,
    /// An invitation the user filed from a message.
    Invite,
    /// A task, placed on its due date.
    Task,
}

/// An event, one occurrence of one, or a task due, as the calendar shows it.
/// Times are epoch seconds; an all-day item's are UTC midnights, with `end`
/// exclusive.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CalendarItem {
    /// The event's id, or the task's.
    pub id: String,
    /// Unique within one answer: a repeating event has one item per
    /// occurrence. Empty on a single event's answer.
    pub key: String,
    pub source: ItemSource,
    pub title: String,
    pub notes: String,
    pub location: String,
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub recurring: bool,
    /// The repeat rule, empty for none.
    pub repeat: String,
    /// A task's list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list_id: Option<String>,
    pub account: String,
    pub thread_id: String,
    pub message_id: String,
    /// An invitation's answer: `accepted` or `tentative`.
    pub response: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reminder_after: Option<i64>,
    /// The event's own alerts, minutes (or, see `alerts_all_day`, days)
    /// before it starts: null follows the default, an empty list means none.
    pub alerts: Option<Vec<i64>>,
    /// Whether `alerts` count all-day days rather than minutes: the series'
    /// kind, which one occurrence can differ from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alerts_all_day: Option<bool>,
    /// One date of an invitation's series, filed on its own: it stays in
    /// this device's calendar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invite_occurrence: Option<bool>,
    /// The synced calendar it belongs to; empty for one on this device.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calendar: Option<String>,
    /// A series' first date (`YYYY-MM-DD`), in the zone its repeat's dates are
    /// counted in: what a custom repeat is made from, whichever occurrence is
    /// open. Empty for one that does not repeat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_date: Option<String>,
    /// The zone `series_date` is in, for an editor to place an edited start
    /// in: an IANA name, `UTC`, or empty for this device's own (a floating
    /// series) or for whole days.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_zone: Option<String>,
    /// A repeating event's occurrence: when its rule puts it, before any
    /// change made to it alone. What changing or removing it alone names it
    /// by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<i64>,
    /// This occurrence alone has been moved or resized away from its series.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrence_changed: Option<bool>,
}

/// The items of a calendar range, soonest first.
#[derive(Debug, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CalendarItems {
    pub events: Vec<CalendarItem>,
}

/// One event as `calendar.get` answers it, for reading its details.
#[derive(Debug, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EventDetails {
    /// Null for one that is gone.
    pub event: Option<CalendarItem>,
    /// Left out when its calendar data names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organizer: Option<super::Person>,
    /// Left out when nobody is invited.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attendees: Vec<super::Attendee>,
    /// Someone else organizes it, so who is invited is not the user's to
    /// change. Left out when it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub organized_elsewhere: bool,
}

pub fn event_json(event: &CalendarEvent) -> Value {
    serde_json::to_value(event_item(event)).unwrap_or(Value::Null)
}

pub fn event_item(event: &CalendarEvent) -> CalendarItem {
    CalendarItem {
        id: event.id.clone(),
        key: String::new(),
        source: if event.invite_uid.is_empty() {
            ItemSource::Event
        } else {
            ItemSource::Invite
        },
        title: event.title.clone(),
        notes: event.notes.clone(),
        location: event.location.clone(),
        start: event.start_at,
        end: event.end_at,
        all_day: event.all_day,
        recurring: event.recurring,
        // An invitation cut short since ends earlier than its rule says. (Its
        // repeat is only ever shown, never saved back.)
        repeat: if !event.invite_uid.is_empty() && recurrence::is_cut_short(event) {
            String::new()
        } else {
            event.rrule.clone()
        },
        list_id: None,
        account: event.account.clone(),
        thread_id: event.thread_id.clone(),
        message_id: event.message_id.clone(),
        response: event.response.clone(),
        created_at: Some(event.created_at),
        reminder_after: Some(event.reminder_after),
        alerts: event.alerts.clone(),
        // The kind `alerts` counts in; an occurrence can differ (see
        // `events_payload`).
        alerts_all_day: Some(event.all_day),
        invite_occurrence: Some(!event.invite_uid.is_empty() && event.recurrence_id != 0),
        calendar: Some(event.calendar.clone()),
        series_date: Some(if event.recurring {
            first_day(event).format("%Y-%m-%d").to_string()
        } else {
            String::new()
        }),
        series_zone: Some(series_zone(event)),
        occurrence: None,
        occurrence_changed: None,
    }
}

/// Everything in `[from, to)` for a calendar view: each event's occurrences
/// there and, with `include_tasks`, the open tasks due in it, soonest first.
/// Each item has a `key` unique within the answer, for list identity.
pub fn events_payload(conn: &Connection, from: i64, to: i64, include_tasks: bool) -> Result<Value> {
    events_view_payload(conn, from, to, include_tasks, &[], None)
}

/// Calendar feed with the view's calendar selection applied before hiding
/// duplicate invitations. An empty calendar ID names this device's calendar,
/// which is left out too while it is switched off ([`local_calendar_off`]).
pub fn events_view_payload(
    conn: &Connection,
    from: i64,
    to: i64,
    include_tasks: bool,
    hidden_calendars: &[&str],
    time_zone: Option<&str>,
) -> Result<Value> {
    if to <= from {
        return Ok(json!(CalendarItems::default()));
    }
    let local_off = !hidden_calendars.contains(&"") && local_calendar_off(conn)?;
    let mut hidden_calendars = hidden_calendars.to_vec();
    if local_off {
        hidden_calendars.push("");
    }
    let mut items: Vec<(i64, CalendarItem)> = Vec::new();
    let mut keys = std::collections::HashSet::new();
    // A synced calendar keeps events the user declined (Google shows them
    // only with "Show declined events" on); they are left out here, as a
    // declined invitation is taken out of the calendar.
    let own = caldav::store::own_addresses(conn)?;
    let nobody = std::collections::HashSet::new();
    // An invitation filed in one calendar that another synced calendar has a
    // copy of too (Google puts invitations in the primary calendar itself) is
    // shown once, as the invitation, and alerts once. The other copy is left
    // alone on its server.
    let events = store::events_between(conn, from, to)?;
    let mut kept = std::collections::HashSet::new();
    if local_off {
        for event in &events {
            if only_kept_here(conn, event)? {
                kept.insert(event.id.clone());
            }
        }
    }
    let filed = store::filed_invite_uids(conn, &hidden_calendars, &kept)?;
    for event in events {
        if hidden_calendars.contains(&event.calendar.as_str()) && !kept.contains(&event.id) {
            continue;
        }
        let mine = if event.invite_uid.is_empty() {
            own.get(&event.calendar).unwrap_or(&nobody)
        } else {
            &nobody
        };
        let mut hidden_invite = None;
        if event.invite_uid.is_empty()
            && !event.calendar.is_empty()
            && !filed.is_empty()
            && let Some(copies) = caldav::ics::uid_of(&event.ics).and_then(|uid| filed.get(&uid))
        {
            let revision = invite_revision(&event.ics);
            // A newer revision on the server still shows and asks for its
            // own answer.
            if copies
                .suppress_through
                .is_some_and(|filed| revision <= filed)
            {
                continue;
            }
            if !mine.is_empty()
                && let Some(filed) = copies
                    .hidden
                    .iter()
                    .filter(|filed| revision <= filed.revision)
                    .filter(|filed| !store::self_addrs(conn, &filed.account).is_disjoint(mine))
                    .max_by_key(|filed| filed.revision)
            {
                hidden_invite = store::event(conn, &filed.id)?;
            }
        }
        // Declined since, on another of the user's calendar apps.
        if !event.invite_uid.is_empty() && event.response == super::Response::Declined.as_str() {
            continue;
        }
        // A filed invitation shows as answered here, whatever its attendee
        // lines say (a re-invitation can still carry an earlier decline);
        // dates declined on their own are already out of it.
        let fallback = hidden_invite.as_ref().and_then(|filed| {
            let ical = super::parse_ical(&event.ics)?;
            let answers: std::collections::HashMap<_, _> = occurrences(filed, from, to, &nobody)
                .into_iter()
                .map(|occurrence| (occurrence.recurrence_id, occurrence.response))
                .collect();
            Some((filed, ical, answers))
        });
        // The same for every occurrence: worked out once, the series' first
        // date included, which may mean reading its whole object.
        let series = event_item(&event);
        for occurrence in occurrences(&event, from, to, mine) {
            let mut response = occurrence.response.as_deref();
            if let Some((filed, ical, answers)) = &fallback {
                let original = occurrence.recurrence_id;
                let local = answers.get(&original);
                if local.is_none() && filed.recurring && excludes_occurrence(filed, original) {
                    continue;
                }
                let remote = occurrence.attendee_answer(ical, mine);
                if remote == Some(super::Response::Declined) {
                    continue;
                }
                response = remote
                    .map(super::Response::as_str)
                    .or(response)
                    .or_else(|| local.and_then(Option::as_deref))
                    .or(Some(filed.response.as_str()));
            }
            let start = occurrence.start;
            let mut item = series.clone();
            // Two occurrences can start together (one moved onto another), and
            // clients key their lists by this.
            let base = format!("{}@{start}", event.id);
            let key = (0..)
                .map(|n| {
                    if n == 0 {
                        base.clone()
                    } else {
                        format!("{base}#{n}")
                    }
                })
                .find(|key| !keys.contains(key))
                .unwrap_or(base);
            keys.insert(key.clone());
            item.key = key;
            item.start = start;
            item.end = occurrence.end;
            if let Some(all_day) = occurrence.all_day {
                item.all_day = all_day;
            }
            if let Some(title) = occurrence.title {
                item.title = title;
            }
            if let Some(location) = occurrence.location {
                item.location = location;
            }
            if let Some(notes) = occurrence.notes {
                item.notes = notes;
            }
            if event.recurring {
                // What changing or removing this occurrence alone names it by.
                item.occurrence = Some(occurrence.recurrence_id);
                // Changed on its own, as a later change to it must know.
                item.occurrence_changed = Some(occurrence.overridden);
            }
            if let Some(response) = response {
                item.response = response.to_string();
            }
            items.push((start, item));
        }
    }
    if include_tasks {
        // A due date is a local day (see `fromDateInputValue`), so look a day
        // either side and keep the ones whose day falls in the range. The
        // client's zone, when it names one this machine knows, is the local
        // one: a browser needn't share its worker's.
        for task in store::tasks_due_between(conn, from - DAY, to + DAY)? {
            let day = time_zone
                .and_then(|zone| zone_day_as_utc(task.due_at, zone))
                .unwrap_or_else(|| local_day_as_utc(task.due_at));
            if task.due_has_time {
                if task.due_at >= from && task.due_at < to {
                    items.push((task.due_at, task_item(&task, day)));
                }
            } else if day < to && day + DAY > from {
                items.push((day, task_item(&task, day)));
            }
        }
    }
    items.sort_by(|(a, left), (b, right)| {
        a.cmp(b)
            .then_with(|| right.all_day.cmp(&left.all_day))
            .then_with(|| left.key.cmp(&right.key))
    });
    Ok(json!(CalendarItems {
        events: items.into_iter().map(|(_, item)| item).collect(),
    }))
}

fn task_item(task: &Task, day: i64) -> CalendarItem {
    CalendarItem {
        id: task.id.clone(),
        key: format!("task:{}", task.id),
        source: ItemSource::Task,
        title: task.title.clone(),
        notes: task.notes.clone(),
        start: if task.due_has_time { task.due_at } else { day },
        end: if task.due_has_time {
            task.due_at
        } else {
            day + DAY
        },
        all_day: !task.due_has_time,
        list_id: Some(task.list_id.clone()),
        account: task.account.clone(),
        thread_id: task.thread_id.clone(),
        message_id: task.message_id.clone(),
        ..Default::default()
    }
}

/// The calendar day `at` falls on in the time zone `zone` (an IANA name), as
/// that date's UTC midnight; `None` for a zone this machine doesn't know.
fn zone_day_as_utc(at: i64, zone: &str) -> Option<i64> {
    let date = jiff::Timestamp::from_second(at)
        .ok()?
        .in_tz(zone)
        .ok()?
        .date();
    NaiveDate::from_ymd_opt(
        i32::from(date.year()),
        u32::try_from(date.month()).ok()?,
        u32::try_from(date.day()).ok()?,
    )
    .and_then(|date| date.and_hms_opt(0, 0, 0))
    .map(|midnight| midnight.and_utc().timestamp())
}

/// The local calendar day `at` falls on, as that date's UTC midnight — how
/// all-day items are placed.
fn local_day_as_utc(at: i64) -> i64 {
    chrono::Local
        .timestamp_opt(at, 0)
        .single()
        .map(|time| {
            let date = time.date_naive();
            NaiveDate::from_ymd_opt(date.year(), date.month(), date.day())
                .and_then(|date| date.and_hms_opt(0, 0, 0))
                .map(|midnight| midnight.and_utc().timestamp())
                .unwrap_or(at)
        })
        .unwrap_or(at)
}
