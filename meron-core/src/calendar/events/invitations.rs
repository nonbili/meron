use anyhow::{Result, anyhow};
use calcard::icalendar::{ICalendarComponentType, ICalendarProperty, ICalendarValue};
use rusqlite::Connection;

use super::recurrence::{
    OCCURRENCE_RESPONSE, carry_exceptions, cut_from, excludes_occurrence, master_index, overrides,
    own_sequence, recurrence_instant, remove_overrides, settle_start, with_occurrence,
    with_series_sequence, without_occurrence,
};
use super::set_all_day;
use crate::caldav;
use crate::calendar::{self, Invite, Response};
use crate::store::{self, CalendarEvent};

/// File the answer to an invitation in the calendar: an accepted or tentative
/// event is put there (or brought up to date), a declined one taken out.
pub fn record_invite_event(
    conn: &Connection,
    account: &str,
    thread_id: &str,
    message_id: &str,
    invite: &Invite,
    response: Response,
) -> Result<()> {
    let series = store::invite_event(conn, account, &invite.uid)?;
    if invite.recurrence_id != 0 {
        let alone =
            store::invite_occurrence_event(conn, account, &invite.uid, invite.recurrence_id)?;
        // An answer about one occurrence of a series already in the calendar
        // changes that occurrence, not the series.
        if let Some(mut series) = series.filter(|event| event.recurring && !event.ics.is_empty()) {
            series.ics = with_occurrence(&series.ics, invite, Some(response))?;
            settle_start(&mut series);
            save_filed(conn, &series)?;
            if let Some(alone) = alone {
                drop_filed(conn, &alone)?;
            }
            return Ok(());
        }
        // Otherwise the occurrence stands alone, beside any other occurrence
        // of the same event answered the same way.
        if response == Response::Declined {
            if let Some(alone) = alone {
                drop_filed(conn, &alone)?;
            }
            // Declined or cancelled from that date on: the later ones too.
            if invite.this_and_future {
                for later in store::invite_occurrence_events(conn, account, &invite.uid)? {
                    if later.recurrence_id >= invite.recurrence_id {
                        drop_filed(conn, &later)?;
                    }
                }
            }
            return Ok(());
        }
        file_invite(
            conn, alone, account, thread_id, message_id, invite, response,
        )?;
        return Ok(());
    }

    let alone = store::invite_occurrence_events(conn, account, &invite.uid)?;
    if response == Response::Declined {
        for event in series.into_iter().chain(alone) {
            drop_filed(conn, &event)?;
        }
        return Ok(());
    }
    let mut series = file_invite(
        conn, series, account, thread_id, message_id, invite, response,
    )?;
    // Occurrences answered before the series fold into it: accepted ones as
    // its overrides, declined ones (which left nothing filed) as exclusions.
    if series.recurring && !series.ics.is_empty() {
        for (recurrence_id, this_and_future) in
            store::declined_occurrences(conn, account, &invite.uid)?
        {
            series.ics = if this_and_future {
                cut_from(&series.ics, recurrence_id)?
            } else {
                without_occurrence(&series.ics, recurrence_id, series.all_day)?
            };
        }
        for occurrence in alone {
            let answer = Response::parse(&occurrence.response).unwrap_or(Response::Accepted);
            let update = Invite {
                ics: occurrence.ics.clone(),
                recurrence_id: occurrence.recurrence_id,
                ..Default::default()
            };
            series.ics = with_occurrence(&series.ics, &update, Some(answer))?;
            // The series has one set of notes; the user's on this occurrence
            // join them rather than go with its row.
            let notes = occurrence.notes.trim();
            if !notes.is_empty() && !series.notes.contains(notes) {
                series.notes = if series.notes.is_empty() {
                    notes.to_string()
                } else {
                    format!("{}\n\n{notes}", series.notes)
                };
            }
            drop_filed(conn, &occurrence)?;
        }
        settle_start(&mut series);
        save_filed(conn, &series)?;
    }
    Ok(())
}

/// Settings row that puts every invitation in the calendar as soon as its mail
/// is downloaded, before the user answers it. Off unless switched on.
pub const AUTO_ADD_INVITES_SETTING_KEY: &str = "auto_add_invites";

/// The `response` of an event [`auto_file_invite`] put in the calendar: the
/// invitation's, still awaiting an answer (iCalendar's NEEDS-ACTION).
pub const AUTO_ADDED_RESPONSE: &str = "needs-action";

fn auto_add_enabled(conn: &Connection) -> bool {
    store::settings_get(conn, &[AUTO_ADD_INVITES_SETTING_KEY.to_string()])
        .ok()
        .and_then(|stored| {
            stored
                .get(AUTO_ADD_INVITES_SETTING_KEY)
                .and_then(serde_json::Value::as_bool)
        })
        .unwrap_or(false)
}

/// Whether `event` is one [`auto_file_invite`] put in the calendar and the user
/// has not answered since. Those stay on this device: nothing about them has
/// gone to the organizer or a calendar server.
fn is_auto_added(event: &CalendarEvent) -> bool {
    event.response == AUTO_ADDED_RESPONSE && event.calendar.is_empty()
}

/// With [`AUTO_ADD_INVITES_SETTING_KEY`] on, put the event of an invitation
/// that just downloaded in the calendar unanswered, on this device, so it shows
/// before (or without) an RSVP. Nothing is sent. Answering it later files it
/// as any answer does, in the calendar chosen for invitations. Called for every
/// downloaded mail that carries one:
///
/// - a request for a whole event nobody answered and nothing filed yet adds it;
/// - the organizer's newer revision of one added this way moves it along, one
///   date of it included;
/// - the organizer's cancellation of one added this way takes it (or the date
///   it names) out.
///
/// Events added this way are kept up to date even once the setting is off.
/// With this device's calendar off they still show, until answered.
/// An event the user answered (declining included), one already filed, and
/// one a calendar server put in a synced calendar are left to the usual paths.
/// So are the user's own meetings (they organize it: there is nothing to
/// answer) and mail in Sent, Drafts, Trash or Junk, where an invitation is
/// the user's own copy, or one nobody asked for.
pub fn auto_file_invite(
    conn: &Connection,
    account: &str,
    folder: &str,
    sender: &str,
    message_id: &str,
    invite: &Invite,
) -> Result<()> {
    if invite.uid.is_empty() {
        return Ok(());
    }
    match store::invite_event(conn, account, &invite.uid)? {
        Some(filed) if is_auto_added(&filed) => {
            update_auto_added(conn, account, sender, message_id, invite, filed)
        }
        Some(_) => Ok(()),
        None => add_unanswered(conn, account, folder, message_id, invite),
    }
}

/// [`auto_file_invite`] with nothing filed yet: add the invitation unanswered,
/// when the setting is on and it is one to add.
fn add_unanswered(
    conn: &Connection,
    account: &str,
    folder: &str,
    message_id: &str,
    invite: &Invite,
) -> Result<()> {
    if invite.recurrence_id != 0
        || invite.method != "request"
        || invite.cancelled
        || !auto_add_enabled(conn)
    {
        return Ok(());
    }
    // By the role the rest of the app gives it: a plain folder named "Trash"
    // beside the server's own is plain.
    let role = store::folder_role(conn, account, folder).unwrap_or_default();
    if !matches!(role.as_str(), "inbox" | "archive" | "folder") {
        return Ok(());
    }
    let organizer = invite.organizer.addr.trim().to_ascii_lowercase();
    if organizer.is_empty() || store::all_self_addrs(conn).contains(&organizer) {
        return Ok(());
    }
    // Answered here, (as the organizer's own copy says) elsewhere, or some of
    // its dates answered on their own: the answer flow has it.
    let recorded = store::invite_response(conn, account, &invite.uid, 0)?;
    if recorded.is_some()
        || !calendar::my_response(invite, &store::self_addrs(conn, account), None).is_empty()
        || !store::invite_occurrence_events(conn, account, &invite.uid)?.is_empty()
        || !store::declined_occurrences(conn, account, &invite.uid)?.is_empty()
    {
        return Ok(());
    }
    // Mail can download newest first: what the organizer sent since may be
    // here already.
    let mut later: Vec<_> = store::invite_mails(conn, &invite.uid)?
        .into_iter()
        .filter(|mail| {
            mail.account == account
                && mail.message_id != message_id
                && mail.invite.organizer.addr.trim().to_ascii_lowercase() == organizer
                && mail.from_addr.trim().to_ascii_lowercase() == organizer
        })
        .collect();
    // A cancellation of this revision or a later one: the meeting is off.
    let cancelled = later.iter().any(|mail| {
        mail.invite.recurrence_id == 0
            && (mail.invite.cancelled || mail.invite.method == "cancel")
            && mail.invite.sequence >= invite.sequence
    });
    if cancelled || synced_copy(conn, &invite.uid, None)?.is_some() {
        return Ok(());
    }
    let event = CalendarEvent {
        id: crate::tasks::new_id("event"),
        notes: invite.description.clone(),
        ..Default::default()
    };
    save_unanswered(conn, account, message_id, invite, event)?;
    // Then the organizer's later changes, oldest first, as if they came after.
    later.sort_by_key(|mail| mail.invite.sequence);
    for mail in later {
        let Some(filed) = store::invite_event(conn, account, &invite.uid)?.filter(is_auto_added)
        else {
            break;
        };
        update_auto_added(
            conn,
            account,
            &mail.from_addr,
            &mail.message_id,
            &mail.invite,
            filed,
        )?;
    }
    Ok(())
}

/// [`auto_file_invite`] with an event it added, still unanswered: the
/// organizer's newer revision or cancellation, from them, applies to it.
fn update_auto_added(
    conn: &Connection,
    account: &str,
    sender: &str,
    message_id: &str,
    invite: &Invite,
    mut filed: CalendarEvent,
) -> Result<()> {
    let organizer = calendar::parse_invite(&filed.ics)
        .map(|filed| filed.organizer.addr.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if organizer.is_empty()
        || organizer != invite.organizer.addr.trim().to_ascii_lowercase()
        || organizer != sender.trim().to_ascii_lowercase()
    {
        return Ok(());
    }
    let rid = invite.recurrence_id;
    // One date of the series: its own revision, or its cancellation.
    if rid != 0 {
        if !filed.recurring || filed.ics.is_empty() || excludes_occurrence(&filed, rid) {
            return Ok(());
        }
        let sequence = filed_sequence(&filed, rid);
        if invite.cancelled || invite.method == "cancel" {
            if invite.sequence < sequence {
                return Ok(());
            }
            // A date moved before it was called off goes with it.
            let series = without_moved(&filed.ics, rid, invite.this_and_future);
            filed.ics = if invite.this_and_future {
                cut_from(&series, rid)?
            } else {
                without_occurrence(&series, rid, filed.all_day)?
            };
        } else if invite.method == "request" && invite.sequence > sequence {
            let answer = occurrence_answer(&filed.ics, rid);
            filed.ics = with_occurrence(&filed.ics, invite, answer)?;
        } else {
            return Ok(());
        }
        settle_start(&mut filed);
        store::save_event(conn, &filed)?;
        return Ok(());
    }
    let sequence = filed_sequence(&filed, 0);
    if invite.cancelled || invite.method == "cancel" {
        // A stale cancellation does not take out a meeting reissued since.
        if invite.sequence >= sequence {
            drop_filed(conn, &filed)?;
        }
        return Ok(());
    }
    // Something in it newer than what is filed (the series, or one date it
    // carries), and the series not older: as `apply_invite_update` decides.
    let newer = revisions(invite)
        .iter()
        .any(|&(recurrence_id, revision)| revision > filed_sequence(&filed, recurrence_id));
    if invite.method != "request" || !newer || invite.sequence < sequence {
        return Ok(());
    }
    save_unanswered(conn, account, message_id, invite, filed)
}

/// `series` without its overrides of the date at `recurrence_id` (and, with
/// `and_later`, of every later one): the dates a cancellation calls off.
pub(super) fn without_moved(series: &str, recurrence_id: i64, and_later: bool) -> String {
    let Some(mut ical) = calendar::parse_ical(series) else {
        return series.to_string();
    };
    let dates: Vec<i64> = overrides(&ical)
        .filter_map(|component| recurrence_instant(&ical, component))
        .filter(|&date| date == recurrence_id || (and_later && date > recurrence_id))
        .collect();
    if dates.is_empty() {
        return series.to_string();
    }
    for date in dates {
        remove_overrides(&mut ical, date);
    }
    ical.to_string()
}

/// `event` as `invite` describes it, saved unanswered on this device.
fn save_unanswered(
    conn: &Connection,
    account: &str,
    message_id: &str,
    invite: &Invite,
    mut event: CalendarEvent,
) -> Result<()> {
    let thread_id = store::invite_mails(conn, &invite.uid)?
        .into_iter()
        .find(|mail| mail.account == account && mail.message_id == message_id)
        .map(|mail| crate::mail_model::format_thread_id(account, &mail.folder, &mail.thread_key))
        .unwrap_or_default();
    event.title = invite.summary.clone();
    event.location = invite.location.clone();
    event.start_at = invite.start;
    event.end_at = invite.end;
    set_all_day(&mut event, invite.all_day);
    event.recurring = invite.recurring;
    event.account = account.to_string();
    if !thread_id.is_empty() {
        event.thread_id = thread_id;
    }
    event.message_id = message_id.to_string();
    event.invite_uid = invite.uid.clone();
    event.recurrence_id = 0;
    event.response = AUTO_ADDED_RESPONSE.to_string();
    // A revised series keeps the dates already changed or taken out.
    let incoming = with_series_sequence(&invite.ics)?;
    event.ics = if event.recurring && !event.ics.is_empty() {
        carry_exceptions(&event.ics, &incoming)?
    } else {
        incoming
    };
    settle_start(&mut event);
    store::save_event(conn, &event)?;
    Ok(())
}

/// Bring a filed invitation up to date with the organizer's newer revision of
/// it (a later SEQUENCE: moved, renamed, ...), as soon as that message is read.
/// The calendar would otherwise keep the old time until the user answered
/// again. The answer they gave carries over; the card asks for a new one.
/// `sender` is the message's From address.
pub fn apply_invite_update(
    conn: &Connection,
    account: &str,
    sender: &str,
    message_id: &str,
    invite: &Invite,
) -> Result<()> {
    if invite.method != "request" || invite.cancelled || invite.uid.is_empty() {
        return Ok(());
    }
    let alone = if invite.recurrence_id == 0 {
        None
    } else {
        store::invite_occurrence_event(conn, account, &invite.uid, invite.recurrence_id)?
    };
    let Some(filed) = alone.or(store::invite_event(conn, account, &invite.uid)?) else {
        return Ok(());
    };
    // An occurrence the calendar leaves out stays out.
    if invite.recurrence_id != 0
        && filed.recurrence_id == 0
        && filed.recurring
        && excludes_occurrence(&filed, invite.recurrence_id)
    {
        return Ok(());
    }
    // Only the organizer revises an event, and only in mail from them: anyone
    // else who knows its UID (another attendee, say) must not move it on the
    // user's calendar unasked. Answering their copy still can.
    let organizer = calendar::parse_invite(&filed.ics)
        .map(|filed| filed.organizer.addr.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if organizer.is_empty()
        || organizer != invite.organizer.addr.trim().to_ascii_lowercase()
        || organizer != sender.trim().to_ascii_lowercase()
    {
        return Ok(());
    }
    // Something in it is newer than what is filed, and the series it brings
    // (if it brings one) is not older: that replaces the filed one whole.
    let revisions = revisions(invite);
    let newer = revisions
        .iter()
        .any(|&(recurrence_id, sequence)| sequence > filed_sequence(&filed, recurrence_id));
    let older_series = invite.recurrence_id == 0
        && revisions.iter().any(|&(recurrence_id, sequence)| {
            recurrence_id == 0 && sequence < filed_sequence(&filed, 0)
        });
    if !newer || older_series {
        return Ok(());
    }
    let recorded = store::invite_response(conn, account, &invite.uid, invite.recurrence_id)?;
    let Some(response) = recorded
        .and_then(|recorded| Response::parse(&recorded.response))
        .or_else(|| Response::parse(&filed.response))
        .filter(|response| *response != Response::Declined)
    else {
        return Ok(());
    };
    // An automatic update is no answer: the dates the user answered one by
    // one keep those answers, and the others stay with the series'.
    if invite.recurrence_id != 0
        && filed.recurrence_id == 0
        && filed.recurring
        && !filed.ics.is_empty()
    {
        let mut series = filed;
        let answer = occurrence_answer(&series.ics, invite.recurrence_id);
        series.ics = with_occurrence(&series.ics, invite, answer)?;
        settle_start(&mut series);
        save_filed(conn, &series)?;
        return Ok(());
    }
    let invite = if invite.recurrence_id == 0 && filed.recurring {
        &with_occurrence_answers(conn, account, invite, &filed)?
    } else {
        invite
    };
    record_invite_event(
        conn,
        account,
        &filed.thread_id,
        message_id,
        invite,
        response,
    )
}

/// The answer the user gave the date at `recurrence_id` on its own, if any.
fn occurrence_answer(series_ics: &str, recurrence_id: i64) -> Option<Response> {
    let series = calendar::parse_ical(series_ics)?;
    overrides(&series)
        .filter(|component| recurrence_instant(&series, component) == Some(recurrence_id))
        .find_map(|component| {
            Response::parse(&calendar::text_of(
                component,
                ICalendarProperty::Other(OCCURRENCE_RESPONSE.to_string()),
            ))
        })
}

/// [`apply_invite_update`] for the revisions of `uid` already downloaded,
/// oldest first: an update can arrive before the user answers the invitation
/// it revises, and then had nothing filed to change.
pub fn apply_cached_updates(conn: &Connection, account: &str, uid: &str) -> Result<()> {
    let mut cached = store::cached_invites(conn, account, uid)?;
    cached.sort_by_key(|(_, _, invite)| invite.sequence);
    for (sender, message_id, invite) in cached {
        apply_invite_update(conn, account, &sender, &message_id, &invite)?;
    }
    Ok(())
}

/// The revised series `invite` with the user's own answers about its dates:
/// the organizer's override of a date they declined goes, so the decline (put
/// back by [`record_invite_event`]) still holds, and an override of a date
/// they answered otherwise than the series takes that answer.
fn with_occurrence_answers(
    conn: &Connection,
    account: &str,
    invite: &Invite,
    filed: &CalendarEvent,
) -> Result<Invite> {
    let (Some(mut incoming), Some(stored)) = (
        calendar::parse_ical(&invite.ics),
        calendar::parse_ical(&filed.ics),
    ) else {
        return Ok(invite.clone());
    };
    for (recurrence_id, _) in store::declined_occurrences(conn, account, &invite.uid)? {
        remove_overrides(&mut incoming, recurrence_id);
    }
    let private = ICalendarProperty::Other(OCCURRENCE_RESPONSE.to_string());
    let answers: Vec<(i64, String)> = overrides(&stored)
        .filter_map(|component| {
            let answer = calendar::text_of(component, private.clone());
            (!answer.is_empty())
                .then(|| Some((recurrence_instant(&stored, component)?, answer)))
                .flatten()
        })
        .collect();
    let at: Vec<(usize, i64)> = incoming
        .components
        .iter()
        .enumerate()
        .filter(|(_, component)| {
            component.component_type == ICalendarComponentType::VEvent
                && component.is_recurrence_override()
        })
        .filter_map(|(index, component)| Some((index, recurrence_instant(&incoming, component)?)))
        .collect();
    for (index, recurrence_id) in at {
        if let Some((_, answer)) = answers.iter().find(|(rid, _)| *rid == recurrence_id) {
            let component = &mut incoming.components[index];
            component.entries.retain(|entry| entry.name != private);
            component.add_property(private.clone(), ICalendarValue::Text(answer.clone()));
        }
    }
    Ok(Invite {
        ics: incoming.to_string(),
        ..invite.clone()
    })
}

/// A synced series with the answers another app gave to single dates, which
/// only their attendee lines say, kept as the user's own (see
/// [`OCCURRENCE_RESPONSE`]): sending it would write the series' answer over
/// them. `series_answer` is what the series itself says there.
fn with_dates_answered_elsewhere(
    ics: &str,
    mine: &std::collections::HashSet<String>,
    series_answer: Response,
) -> String {
    let Some(mut ical) = calendar::parse_ical(ics) else {
        return ics.to_string();
    };
    let private = ICalendarProperty::Other(OCCURRENCE_RESPONSE.to_string());
    let mut changed = false;
    for component in ical.components.iter_mut().filter(|component| {
        component.component_type == ICalendarComponentType::VEvent
            && component.is_recurrence_override()
    }) {
        let answer = calendar::own_partstat(component, mine)
            .as_deref()
            .and_then(Response::parse)
            .filter(|answer| *answer != series_answer);
        if let Some(answer) = answer
            && calendar::text_of(component, private.clone()).is_empty()
        {
            component.add_property(
                private.clone(),
                ICalendarValue::Text(answer.as_str().to_string()),
            );
            changed = true;
        }
    }
    if changed {
        ical.to_string()
    } else {
        ics.to_string()
    }
}

/// Each event `invite` carries, as (RECURRENCE-ID, SEQUENCE): a series may
/// bring occurrences the organizer revised on their own, at their own count.
fn revisions(invite: &Invite) -> Vec<(i64, i64)> {
    if invite.recurrence_id != 0 {
        return vec![(invite.recurrence_id, invite.sequence)];
    }
    let Some(ical) = calendar::parse_ical(&invite.ics) else {
        return vec![(0, invite.sequence)];
    };
    ical.components
        .iter()
        .filter(|component| component.component_type == ICalendarComponentType::VEvent)
        .filter_map(|component| {
            let recurrence_id = if component.is_recurrence_override() {
                recurrence_instant(&ical, component)?
            } else {
                0
            };
            Some((recurrence_id, own_sequence(component)))
        })
        .collect()
}

/// The revision of `filed` an update about `recurrence_id` must be newer than.
/// An occurrence moved within a series keeps its own (see [`super::recurrence::OWN_SEQUENCE`]);
/// the series' counts too, as an organizer's SEQUENCE only grows.
fn filed_sequence(filed: &CalendarEvent, recurrence_id: i64) -> i64 {
    if recurrence_id == 0 || filed.recurrence_id != 0 {
        return calendar::parse_invite(&filed.ics).map_or(0, |filed| filed.sequence);
    }
    let Some(ical) = calendar::parse_ical(&filed.ics) else {
        return 0;
    };
    ical.components
        .iter()
        .enumerate()
        .filter(|(index, component)| {
            Some(*index) == master_index(&ical)
                || (component.component_type == ICalendarComponentType::VEvent
                    && component.is_recurrence_override()
                    && recurrence_instant(&ical, component) == Some(recurrence_id))
        })
        .map(|(_, component)| own_sequence(component))
        .max()
        .unwrap_or(0)
}

/// Put the event `invite` describes in the calendar, over `existing` (the row
/// an earlier answer filed) when there is one.
fn file_invite(
    conn: &Connection,
    existing: Option<CalendarEvent>,
    account: &str,
    thread_id: &str,
    message_id: &str,
    invite: &Invite,
    response: Response,
) -> Result<CalendarEvent> {
    // An event put in the calendar unanswered (see [`auto_file_invite`]) gives
    // way to the first answer, which files it where answers go. The notes and
    // alerts the user gave it meanwhile go with the answer.
    let mut carried = None;
    let existing = match existing {
        Some(auto) if is_auto_added(&auto) => {
            drop_filed(conn, &auto)?;
            carried = Some((auto.notes, auto.alerts, auto.ics));
            None
        }
        existing => existing,
    };
    // The first answer to a whole event goes in the calendar chosen for
    // invitations. One date of a series stays here: beside the others
    // answered on their own, it would be a second object with the series'
    // UID there.
    // An invitation that came end-to-end encrypted stays on this device: its
    // details are not for a calendar provider to read, unless the user moves
    // it there.
    let destination = if existing.is_none()
        && invite.recurrence_id == 0
        && !store::invite_encrypted(conn, account, &invite.uid, message_id)?
    {
        invite_calendar(conn, account)?
    } else {
        None
    };
    // The copy a calendar server already put in that calendar (its own
    // scheduling, or another client of the user's) becomes the filed one,
    // rather than a second. A copy elsewhere is left be, and shown once.
    let existing = match (existing, &destination) {
        (None, Some(calendar)) => match synced_copy(conn, &invite.uid, Some(&calendar.id))? {
            // One with the organizer's newer revision than the mail answered
            // keeps it: only the answer goes onto it.
            Some(copy) if super::invite_revision(&copy.ics) > invite.sequence => {
                let (notes, alerts) = carried
                    .clone()
                    .map(|(notes, alerts, _)| (notes, alerts))
                    .unwrap_or_else(|| (copy.notes.clone(), copy.alerts.clone()));
                let filed = CalendarEvent {
                    account: account.to_string(),
                    thread_id: thread_id.to_string(),
                    message_id: message_id.to_string(),
                    invite_uid: invite.uid.clone(),
                    response: response.as_str().to_string(),
                    notes,
                    alerts,
                    id: copy.id.clone(),
                    ..Default::default()
                };
                let saved = save_filed(conn, &super::onto_copy(&filed, copy))?;
                store::mark_event_placed(conn, &saved.id)?;
                return Ok(saved);
            }
            copy => copy,
        },
        (existing, _) => existing,
    };
    let new = existing.is_none();
    let placed = destination.is_some();
    let mut event = existing.unwrap_or_else(|| CalendarEvent {
        id: crate::tasks::new_id("event"),
        ..Default::default()
    });
    if let Some((notes, alerts, ics)) = carried {
        event.notes = notes;
        event.alerts = alerts;
        // Dates the organizer changed or cancelled meanwhile, and those the
        // user answered on their own, carry over as onto an earlier answer.
        if new && event.ics.is_empty() {
            event.ics = ics;
        }
    }
    event.title = invite.summary.clone();
    // The user's own notes on an earlier revision outlive the organizer's.
    if event.notes.is_empty() {
        event.notes = invite.description.clone();
    }
    event.location = invite.location.clone();
    event.start_at = invite.start;
    event.end_at = invite.end;
    set_all_day(&mut event, invite.all_day);
    event.recurring = invite.recurring;
    event.account = account.to_string();
    if !thread_id.is_empty() {
        event.thread_id = thread_id.to_string();
    }
    event.message_id = message_id.to_string();
    event.invite_uid = invite.uid.clone();
    event.recurrence_id = invite.recurrence_id;
    event.response = response.as_str().to_string();
    // A series answered again keeps the dates the user already dealt with.
    let incoming = if invite.recurrence_id == 0 {
        with_series_sequence(&invite.ics)?
    } else {
        invite.ics.clone()
    };
    event.ics = if invite.recurrence_id == 0 && event.recurring && !event.ics.is_empty() {
        carry_exceptions(&event.ics, &incoming)?
    } else {
        incoming
    };
    settle_start(&mut event);
    if new && let Some(calendar) = destination {
        let mut synced = event.clone();
        synced.calendar = calendar.id.clone();
        // The answer is sent by now; a calendar that will not take the
        // event leaves it on this device rather than unfiled.
        if caldav::requeue_restored_event(conn, &calendar, &mut synced).is_ok() {
            event = synced;
        }
    }
    // The organizer's revision came with their description; the user's notes,
    // kept above, are what the server's copy carries.
    if !event.calendar.is_empty() {
        super::keep_own_notes(&mut event);
    }
    let saved = save_filed(conn, &event)?;
    // Filed where answers went at the time: choosing another calendar for them
    // later does not move it.
    if placed {
        store::mark_event_placed(conn, &saved.id)?;
    }
    Ok(saved)
}

/// The synced calendar `account`'s accepted invitations are filed in, while
/// it can take them; `None` for this device. The account's own choice, when
/// it made one and that calendar can still take them; else the app-wide one.
/// With this device's calendar off, the first that can take them stands in
/// for it.
fn invite_calendar(conn: &Connection, account: &str) -> Result<Option<caldav::store::DavCalendar>> {
    let usable = |id: &str| super::writable_calendar(conn, id).ok();
    let local_off = super::local_calendar_off(conn)?;
    match store::invite_calendar_pref(conn, account)?.as_deref() {
        Some("") if !local_off => return Ok(None),
        Some(id) => {
            if let Some(calendar) = usable(id) {
                return Ok(Some(calendar));
            }
        }
        None => {}
    }
    let key = super::INVITE_CALENDAR_SETTING_KEY.to_string();
    let stored = store::settings_get(conn, std::slice::from_ref(&key))?;
    let chosen = stored[&key]
        .as_str()
        .filter(|id| !id.is_empty())
        .and_then(usable);
    if chosen.is_none() && local_off {
        return super::first_writable_calendar(conn);
    }
    Ok(chosen)
}

/// On a device that did not answer the invitation: the event another of the
/// user's devices filed in a synced calendar (or their calendar server put
/// there), linked to the invitation mail here, so it opens that mail and the
/// card knows it is in the calendar. Whichever of the two arrives second
/// calls this. Only the organizer's own request, and only an event the
/// account's attendee line says was accepted or answered maybe: one the user
/// has not answered anywhere stays a plain event, and the card asks.
/// With copies in several calendars, the one in the calendar chosen for
/// invitations is it, even once another was linked (see [`refile`]),
/// unless it was put there by an answer given here or by the user moving it.
/// Returns whether an event was linked.
pub fn link_synced_invite(conn: &Connection, uid: &str) -> Result<bool> {
    let mut mails = store::invite_mails(conn, uid)?;
    mails.retain(|mail| {
        mail.invite.method == "request" && !mail.invite.cancelled && mail.invite.recurrence_id == 0
    });
    if mails.is_empty() {
        return Ok(false);
    }
    // The newest revision first: its message is the one to open.
    mails.sort_by_key(|mail| std::cmp::Reverse(mail.invite.sequence));
    // Any calendar's copy will do: one answered elsewhere, beside an older
    // one still awaiting an answer, is the one. The chosen calendar's first.
    let mut chosen = Vec::new();
    for mail in &mails {
        chosen.extend(invite_calendar(conn, &mail.account)?.map(|calendar| calendar.id));
    }
    let mut copies = synced_copies(conn, uid, None)?;
    copies.sort_by_key(|copy| !chosen.contains(&copy.calendar));
    for copy in copies {
        if link_copy(conn, uid, copy, &mails)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// [`link_synced_invite`] with one calendar's copy.
fn link_copy(
    conn: &Connection,
    uid: &str,
    mut copy: CalendarEvent,
    mails: &[store::InviteMail],
) -> Result<bool> {
    let organizer = calendar::parse_invite(&copy.ics)
        .map(|filed| filed.organizer.addr.trim().to_ascii_lowercase())
        .unwrap_or_default();
    for mail in mails {
        if organizer.is_empty()
            || mail.invite.organizer.addr.trim().to_ascii_lowercase() != organizer
        {
            continue;
        }
        // Already filed for this account: the copy is someone else's event.
        // One only put there unanswered gives way to the copy, which the
        // user answered on another device.
        // So does one filed in another synced calendar than the one chosen
        // for invitations, when the copy is in that one and the other was only
        // linked, not put there by an answer given here or a move.
        let (auto, elsewhere) = match store::invite_event(conn, &mail.account, uid)? {
            Some(filed) if is_auto_added(&filed) => (Some(filed), None),
            Some(filed)
                if !filed.calendar.is_empty()
                    && filed.calendar != copy.calendar
                    && !store::event_placed(conn, &filed.id)?
                    && invite_calendar(conn, &mail.account)?
                        .is_some_and(|chosen| chosen.id == copy.calendar) =>
            {
                (None, Some(filed))
            }
            Some(_) => continue,
            None => (None, None),
        };
        let recorded = store::invite_response(conn, &mail.account, uid, 0)?;
        // Declined here, unless accepted since to a newer revision elsewhere.
        let revision = calendar::parse_invite(&copy.ics).map_or(0, |filed| filed.sequence);
        if recorded.as_ref().is_some_and(|recorded| {
            recorded.response == Response::Declined.as_str() && recorded.sequence >= revision
        }) {
            continue;
        }
        let answer = server_answer(conn, &mail.account, &copy.ics);
        // Declined on another device: what was put here unanswered goes,
        // unless the organizer has revised the meeting since.
        if answer == Some(Response::Declined) {
            if let Some(auto) = &auto
                && revision >= filed_sequence(auto, 0)
            {
                store::record_invite_response(
                    conn,
                    &mail.account,
                    uid,
                    0,
                    Response::Declined.as_str(),
                    revision,
                )?;
                drop_filed(conn, auto)?;
            }
            continue;
        }
        let Some(answer) = answer else {
            continue;
        };
        if let Some(filed) = elsewhere {
            // All of it or none: an object must not be left naming the other
            // calendar's event. The caller may hold a transaction already.
            conn.execute_batch("SAVEPOINT refile")?;
            let moved = refile(conn, filed, copy.clone(), answer, mails);
            if moved.is_err() {
                conn.execute_batch("ROLLBACK TO refile")?;
            }
            conn.execute_batch("RELEASE refile")?;
            if !moved? {
                continue;
            }
            apply_cached_updates(conn, &mail.account, uid)?;
            return Ok(true);
        }
        // The server's copy has the latest answer, given on another device,
        // to the revision it holds; one given here to a newer revision stands.
        let sequence = calendar::parse_invite(&copy.ics).map_or(0, |filed| filed.sequence);
        let newer_here = recorded
            .as_ref()
            .is_some_and(|recorded| recorded.sequence > sequence);
        let response = match &recorded {
            Some(recorded) if newer_here => Response::parse(&recorded.response).unwrap_or(answer),
            _ => answer,
        };
        copy.account = mail.account.clone();
        copy.thread_id =
            crate::mail_model::format_thread_id(&mail.account, &mail.folder, &mail.thread_key);
        copy.message_id = mail.message_id.clone();
        copy.invite_uid = uid.to_string();
        copy.recurrence_id = 0;
        copy.response = response.as_str().to_string();
        if let Some(auto) = &auto {
            // What the user gave it meanwhile stays on this device: nothing
            // is sent to the server for it.
            if auto.alerts.is_some() {
                copy.alerts = auto.alerts.clone();
            }
            // Notes the user wrote (not the organizer's description it
            // started with) win over the copy's.
            let description = calendar::parse_invite(&auto.ics)
                .map(|invite| invite.description)
                .unwrap_or_default();
            if copy.notes.trim().is_empty() || auto.notes.trim() != description.trim() {
                copy.notes = auto.notes.clone();
            }
            drop_filed(conn, auto)?;
        }
        // The server has it so already: nothing to send.
        store::save_event(conn, &copy)?;
        // Kept against that revision: a newer request still asks.
        if !newer_here
            && recorded.is_none_or(|recorded| {
                recorded.response != response.as_str() || recorded.sequence != sequence
            })
        {
            store::record_invite_response(
                conn,
                &mail.account,
                uid,
                0,
                response.as_str(),
                sequence,
            )?;
        }
        // A newer revision downloaded already had nothing filed to change.
        apply_cached_updates(conn, &mail.account, uid)?;
        return Ok(true);
    }
    Ok(false)
}

/// Move `filed`, an invitation filed in a synced calendar, onto `copy`, the
/// copy the calendar chosen for invitations has, which gives `answer`. The
/// calendar it leaves keeps its own copy as a plain event, and is sent nothing
/// more about it. The invitation keeps its id, so an open editor and the alerts
/// already given still go with it. Its notes start out as the
/// organizer's description, in one of `mails`. Returns whether it moved.
fn refile(
    conn: &Connection,
    filed: CalendarEvent,
    copy: CalendarEvent,
    answer: Response,
    mails: &[store::InviteMail],
) -> Result<bool> {
    let (Some(left), Some(arrival)) = (
        caldav::store::object_for_event(conn, &filed.id)?,
        caldav::store::object_for_event(conn, &copy.id)?,
    ) else {
        return Ok(false);
    };
    let left_ics = caldav::sync::outgoing(conn, &filed.id)?.unwrap_or_default();
    let (filed_revision, copy_revision) = (
        super::invite_revision(&filed.ics),
        super::invite_revision(&copy.ics),
    );

    let mut event = filed.clone();
    // Notes the user wrote here win over the copy's.
    let notes = event.notes.trim();
    if notes.is_empty()
        || mails
            .iter()
            .any(|mail| mail.invite.description.trim() == notes)
    {
        event.notes = copy.notes.clone();
    }
    // Alerts count minutes or, all day, days: not carried between the two.
    let final_all_day = if copy_revision >= filed_revision {
        copy.all_day
    } else {
        filed.all_day
    };
    event.alerts = [&filed, &copy]
        .into_iter()
        .filter(|from| from.all_day == final_all_day)
        .find_map(|from| from.alerts.clone());
    // The latest answer to the newer revision: the one recorded here, or one
    // given on another device, as of when the copy last changed here.
    let recorded = store::invite_response(conn, &filed.account, &filed.invite_uid, 0)?;
    let responded_at = recorded
        .as_ref()
        .map_or(0, |recorded| recorded.responded_at);
    let answered = recorded.map_or(filed_revision, |recorded| recorded.sequence);
    if copy_revision > answered || (copy_revision == answered && copy.updated_at > responded_at) {
        event.response = answer.as_str().to_string();
        store::record_invite_response(
            conn,
            &filed.account,
            &filed.invite_uid,
            0,
            answer.as_str(),
            copy_revision,
        )?;
    }
    let answer_stands = event.response == answer.as_str();
    // Dates of a series answered or taken out on their own, in either, stay so.
    let dates_from = if copy_revision >= filed_revision {
        event = super::onto_copy(&event, copy.clone());
        if filed.recurring && event.recurring {
            let onto = Invite {
                uid: filed.invite_uid.clone(),
                ics: event.ics,
                ..Default::default()
            };
            event.ics = with_occurrence_answers(conn, &filed.account, &onto, &filed)?.ics;
        }
        &filed
    } else {
        event.calendar = copy.calendar.clone();
        super::keep_own_notes(&mut event);
        &copy
    };
    if dates_from.recurring && event.recurring {
        event.ics = carry_exceptions(&dates_from.ics, &event.ics)?;
        settle_start(&mut event);
    }
    // Whether the copy already says all there is to say.
    let written = |ics: &str| calendar::parse_ical(ics).map(|ical| ical.to_string());
    let same = left.state.is_empty()
        && arrival.state.is_empty()
        && answer_stands
        && written(&event.ics) == written(&copy.ics);
    if !same {
        event.ics = with_dates_answered_elsewhere(
            &event.ics,
            &store::self_addrs(conn, &filed.account),
            answer,
        );
    }

    if left.state == caldav::store::CREATED {
        // Never on that server: nothing to leave there. A move waiting for it
        // to land waits for the copy.
        caldav::store::retarget_moves(conn, &left.url, &arrival.url)?;
        caldav::store::delete_object(conn, &left.calendar, &left.url)?;
        store::delete_event(conn, &copy.id)?;
    } else {
        // The two events trade ids. The one left is read from its data, as a
        // sync reads it.
        let mut plain = caldav::ics::event_from_ics(&left_ics)
            .ok_or_else(|| anyhow!("invitation is not iCalendar"))?;
        plain.id = copy.id.clone();
        plain.calendar = filed.calendar.clone();
        plain.alerts = filed.alerts.clone();
        store::save_event(conn, &plain)?;
        // An edit that never got there is not what the server has: the next
        // sync reads its copy again.
        let refused = !left.state.is_empty();
        caldav::store::save_object(
            conn,
            &caldav::store::DavObject {
                local_id: copy.id.clone(),
                etag: if refused { String::new() } else { left.etag },
                state: String::new(),
                ..left
            },
        )?;
        if refused {
            caldav::store::reset_listing(conn, &filed.calendar)?;
        }
    }
    let state = if same {
        ""
    } else if arrival.state == caldav::store::CREATED {
        caldav::store::CREATED
    } else {
        caldav::store::CHANGED
    };
    caldav::store::save_object(
        conn,
        &caldav::store::DavObject {
            local_id: event.id.clone(),
            state: state.into(),
            ..arrival
        },
    )?;
    store::save_event(conn, &event)?;
    Ok(true)
}

/// The answer `account`'s attendee line gives in a synced copy of an
/// invitation; `None` while it awaits one, or when the user is not on it.
pub fn server_answer(conn: &Connection, account: &str, ics: &str) -> Option<Response> {
    let ical = calendar::parse_ical(ics)?;
    let master = &ical.components[calendar::primary_event(&ical)?];
    calendar::own_partstat(master, &store::self_addrs(conn, account))
        .as_deref()
        .and_then(Response::parse)
}

/// An event with `uid` in a synced calendar the user can write to (`in_calendar`
/// when given), not yet any invitation's.
pub(super) fn synced_copy(
    conn: &Connection,
    uid: &str,
    in_calendar: Option<&str>,
) -> Result<Option<CalendarEvent>> {
    Ok(synced_copies(conn, uid, in_calendar)?.into_iter().next())
}

/// Every [`synced_copy`], oldest first.
fn synced_copies(
    conn: &Connection,
    uid: &str,
    in_calendar: Option<&str>,
) -> Result<Vec<CalendarEvent>> {
    let mut copies = Vec::new();
    if uid.is_empty() {
        return Ok(copies);
    }
    let mut stmt = conn.prepare(
        "SELECT id FROM events
         WHERE calendar <> '' AND invite_uid = '' AND recurrence_id = 0 AND instr(ics, ?1) > 0
         ORDER BY created_at, id",
    )?;
    let ids = stmt
        .query_map([uid], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        if let Some(event) = store::event(conn, &id)?
            && caldav::ics::uid_of(&event.ics).as_deref() == Some(uid)
            && in_calendar.is_none_or(|calendar| calendar == event.calendar)
            && super::writable_calendar(conn, &event.calendar).is_ok()
        {
            copies.push(event);
        }
    }
    Ok(copies)
}

/// Write a filed invitation; one in a synced calendar goes up to it on the
/// next sync.
fn save_filed(conn: &Connection, event: &CalendarEvent) -> Result<CalendarEvent> {
    let saved = store::save_event(conn, event)?;
    if !saved.calendar.is_empty() {
        caldav::store::mark_changed(conn, &saved.id)?;
    }
    Ok(saved)
}

/// Take a filed invitation out of the calendar, and off its server.
fn drop_filed(conn: &Connection, event: &CalendarEvent) -> Result<()> {
    if !event.calendar.is_empty() {
        caldav::store::mark_deleted(conn, &event.id)?;
    }
    store::delete_event(conn, &event.id)?;
    Ok(())
}
