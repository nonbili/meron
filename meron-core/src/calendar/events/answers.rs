//! What guests answered to an event this app invited them to.
//!
//! Each answer arrives as a mail (`METHOD:REPLY`), in any order and more than
//! once, and is kept on the guest's ATTENDEE line, where another app reading
//! a synced calendar finds it too. Beside it the line says which answer that
//! is ([`ANSWERED`]), so an older mail read later changes nothing, and what
//! they answered for single dates of a series ([`DATES`]). Where the
//! calendar's server invites, it records the answers itself.

use anyhow::Result;
use calcard::icalendar::{
    ICalendar, ICalendarComponent, ICalendarComponentType as Kind, ICalendarEntry,
    ICalendarParameter, ICalendarParameterName as Param, ICalendarParameterValue,
    ICalendarParticipationStatus, ICalendarProperty as Prop,
};
use rusqlite::Connection;

use super::guests::{Guest, MAILED_HERE, mailed_here};
use super::recurrence::{master_index, names_occurrence, recurrence_instant};
use crate::caldav;
use crate::calendar::{self, Attendee, Invite, Response, addr_of};
use crate::store::{self, CalendarEvent};

/// The answer an ATTENDEE line has: `SEQUENCE-DTSTAMP` of the reply, or the
/// revision that asked everyone again and 0. Never sent to anyone.
const ANSWERED: &str = "X-MERON-ANSWERED";

/// Answers to single dates on a series' ATTENDEE line, joined by `_`: see
/// [`DateAnswer`]. Never sent to anyone.
const DATES: &str = "X-MERON-DATE-ANSWERS";

/// When an ATTENDEE line was last asked again, for a reply that does not say
/// which revision it answers. Never sent to anyone.
const ASKED: &str = "X-MERON-ASKED";

const UNANSWERED: &str = "needs-action";

/// Which of a guest's answers is the later: to the newer revision, then the
/// one written last.
type Order = (i64, i64);

/// An answer to the date at `at`, written `at.answer.sequence.stamp.asked`, `at`
/// followed by `f` when it is for every later date too.
struct DateAnswer {
    at: i64,
    and_later: bool,
    /// `None`: asked again, and not answered since.
    response: Option<Response>,
    order: Order,
    /// When the date was last asked about again, as [`ASKED`]; 0 for never.
    asked: i64,
}

impl DateAnswer {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let at = parts.next()?;
        let answer = Self {
            at: at.trim_end_matches('f').parse().ok()?,
            and_later: at.ends_with('f'),
            response: Response::parse(parts.next()?),
            order: (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?),
            asked: parts.next().map_or(Some(0), |asked| asked.parse().ok())?,
        };
        parts.next().is_none().then_some(answer)
    }

    fn partstat(&self) -> &'static str {
        self.response.map_or(UNANSWERED, Response::as_str)
    }

    fn text(&self) -> String {
        let later = if self.and_later { "f" } else { "" };
        let (sequence, stamp) = self.order;
        let (at, answer, asked) = (self.at, self.partstat(), self.asked);
        format!("{at}{later}.{answer}.{sequence}.{stamp}.{asked}")
    }
}

fn named(param: &ICalendarParameter, name: &str) -> bool {
    matches!(&param.name, Param::Other(other) if other.eq_ignore_ascii_case(name))
}

/// Whether `param` is this app's own record of an answer, not to leave it.
pub(crate) fn is_record(param: &ICalendarParameter) -> bool {
    [ANSWERED, DATES, ASKED]
        .iter()
        .any(|name| named(param, name))
}

fn record<'a>(line: &'a ICalendarEntry, name: &str) -> Option<&'a str> {
    line.params
        .iter()
        .find(|param| named(param, name))
        .and_then(|param| param.value.as_text())
}

fn set_record(line: &mut ICalendarEntry, name: &str, value: String) {
    line.params.retain(|param| !named(param, name));
    line.params.push(ICalendarParameter {
        name: Param::Other(name.to_string()),
        value: ICalendarParameterValue::Text(value),
    });
}

/// The answer `line` has; `None` before any.
fn order_of(line: &ICalendarEntry) -> Option<Order> {
    let (sequence, stamp) = record(line, ANSWERED)?.split_once('-')?;
    Some((sequence.parse().ok()?, stamp.parse().ok()?))
}

fn dates_of(line: &ICalendarEntry) -> Vec<DateAnswer> {
    record(line, DATES)
        .unwrap_or_default()
        .split('_')
        .filter_map(DateAnswer::parse)
        .collect()
}

fn set_dates(line: &mut ICalendarEntry, dates: &[DateAnswer]) {
    let dates: Vec<String> = dates.iter().map(DateAnswer::text).collect();
    set_record(line, DATES, dates.join("_"));
}

/// The answer `line` of a series has for the date at `at`, where that is later
/// than the one for the series.
fn date_answer(line: &ICalendarEntry, at: i64) -> Option<DateAnswer> {
    let series = order_of(line);
    dates_of(line)
        .into_iter()
        .filter(|date| date.at == at || (date.and_later && date.at < at))
        // One for the series from before this date was asked about again says
        // nothing of it.
        .filter(|date| series.is_none_or(|series| date.order > series || date.asked > series.1))
        .max_by_key(|date| date.order)
}

/// Forget what `line` answered. With `revision`, the one that asks again,
/// answers to an earlier one no longer count.
pub(super) fn forget(line: &mut ICalendarEntry, revision: Option<i64>) {
    line.params.retain(|param| !is_record(param));
    if let Some(revision) = revision {
        set_record(line, ANSWERED, format!("{revision}-0"));
        set_record(line, ASKED, store::now_unix().to_string());
    }
}

/// One VEVENT of a reply.
struct Answer {
    /// The date it is about; `None` for the whole event.
    date: Option<i64>,
    and_later: bool,
    response: Response,
    /// `None` where the reply leaves it out: when it was written says whether
    /// it is to the event as it is.
    sequence: Option<i64>,
    stamp: i64,
}

/// What `addr` answers in a reply about the event `uid`.
fn answers(reply: &ICalendar, uid: &str, addr: &str) -> Vec<Answer> {
    let read = |component: &ICalendarComponent| {
        let (_, attendees) = calendar::people_of(component);
        let attendee = attendees
            .into_iter()
            .find(|attendee| attendee.addr.trim().eq_ignore_ascii_case(addr))?;
        let date = if component.is_recurrence_override() {
            Some(recurrence_instant(reply, component)?)
        } else {
            None
        };
        Some(Answer {
            date,
            and_later: calendar::is_this_and_future(component),
            response: Response::parse(&attendee.partstat)?,
            sequence: component
                .property(&Prop::Sequence)
                .and_then(|entry| entry.values.first())
                .and_then(|value| value.as_integer()),
            stamp: component
                .property(&Prop::Dtstamp)
                .and_then(|entry| entry.values.first())
                .and_then(|value| value.as_partial_date_time())
                .and_then(|value| value.to_date_time_with_tz(calcard::common::timezone::Tz::UTC))
                .map_or(0, |time| time.timestamp()),
        })
    };
    reply
        .components
        .iter()
        .filter(|component| component.component_type == Kind::VEvent)
        .filter(|component| calendar::text_of(component, Prop::Uid) == uid)
        .filter_map(read)
        .collect()
}

/// Keep what a guest answered, in a reply mailed by `sender`, on the event it
/// is about. Only an event this app invited them to, and only their own
/// answer: anyone else who knows its UID must not give it for them. Mail in
/// Junk answers nothing.
pub fn record_answer(
    conn: &Connection,
    account: &str,
    folder: &str,
    sender: &str,
    invite: &Invite,
) -> Result<()> {
    let answers = answers_in(conn, account, folder, sender, invite)?;
    if answers.is_empty() {
        return Ok(());
    }
    for mut event in own_events(conn, &invite.uid)? {
        keep(conn, &mut event, sender.trim(), &answers)?;
    }
    Ok(())
}

/// What `sender` answers in a mail, for [`record_answer`]; nothing in any that
/// does not count.
fn answers_in(
    conn: &Connection,
    account: &str,
    folder: &str,
    sender: &str,
    invite: &Invite,
) -> Result<Vec<Answer>> {
    let sender = sender.trim();
    if invite.method != "reply"
        || invite.uid.is_empty()
        || sender.is_empty()
        || store::folder_role(conn, account, folder)? == "junk"
    {
        return Ok(Vec::new());
    }
    Ok(calendar::parse_ical(&invite.ics)
        .map(|reply| answers(&reply, &invite.uid, sender))
        .unwrap_or_default())
}

/// [`record_answer`] for the replies downloaded before `event` reached this
/// device.
pub fn record_downloaded_answers(conn: &Connection, event: &CalendarEvent) -> Result<()> {
    if !mailed_here(conn, event) {
        return Ok(());
    }
    let Some(uid) = caldav::ics::uid_of(&event.ics) else {
        return Ok(());
    };
    let mut event = event.clone();
    for mail in store::invite_mails(conn, &uid)? {
        let answers = answers_in(
            conn,
            &mail.account,
            &mail.folder,
            &mail.from_addr,
            &mail.invite,
        )?;
        keep(conn, &mut event, mail.from_addr.trim(), &answers)?;
    }
    Ok(())
}

/// Put `answers` from `sender` on `event`, where they say anything new.
fn keep(
    conn: &Connection,
    event: &mut CalendarEvent,
    sender: &str,
    answers: &[Answer],
) -> Result<()> {
    if let Some(ics) = answered(event, sender, answers) {
        event.ics = ics;
        let saved = store::save_event(conn, event)?;
        if !saved.calendar.is_empty() {
            caldav::store::mark_changed(conn, &saved.id)?;
        }
    }
    Ok(())
}

/// The events with `uid` whose guests this app mails.
fn own_events(conn: &Connection, uid: &str) -> Result<Vec<CalendarEvent>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM events
         WHERE invite_uid = '' AND recurrence_id = 0
           AND instr(ics, ?1) > 0",
    )?;
    let ids = stmt
        .query_map([MAILED_HERE], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut events = Vec::new();
    for id in ids {
        if let Some(event) = store::event(conn, &id)?
            && caldav::ics::uid_of(&event.ics).as_deref() == Some(uid)
            && mailed_here(conn, &event)
        {
            events.push(event);
        }
    }
    Ok(events)
}

/// `event`'s calendar data with `answers` from the guest `addr`; `None` when
/// they change nothing.
fn answered(event: &CalendarEvent, addr: &str, answers: &[Answer]) -> Option<String> {
    let mut ical = calendar::parse_ical(&event.ics)?;
    let series = master_index(&ical)?;
    let revision = super::recurrence::own_sequence(&ical.components[series]);
    let line_of = |component: &ICalendarComponent| {
        component
            .entries
            .iter()
            .position(|entry| entry.name == Prop::Attendee && is_guest(entry, addr))
    };
    let line = line_of(&ical.components[series])?;
    let mut changed = false;
    for answer in answers {
        let entry = &mut ical.components[series].entries[line];
        let asked = record(entry, ASKED)
            .and_then(|asked| asked.parse().ok())
            .unwrap_or(0);
        if answer.sequence.is_none() && answer.stamp < asked {
            continue;
        }
        // Without one it goes by when it was written alone.
        let order_after = |known: Option<Order>| {
            let sequence = answer
                .sequence
                .unwrap_or_else(|| known.map_or(revision, |(sequence, _)| sequence));
            (sequence, answer.stamp)
        };
        let Some(at) = answer.date else {
            let order = order_after(order_of(entry));
            if order_of(entry).is_some_and(|known| known >= order) {
                continue;
            }
            set_record(entry, ANSWERED, format!("{}-{}", order.0, order.1));
            // A date that lists guests of its own says so as well.
            for component in &mut ical.components {
                if component.component_type == Kind::VEvent
                    && let Some(line) = line_of(component)
                {
                    let entry = &mut component.entries[line];
                    set_partstat(entry, Some(answer.response));
                }
            }
            changed = true;
            continue;
        };
        if !names_occurrence(event, at) {
            continue;
        }
        let mut dates = dates_of(entry);
        let known = dates
            .iter()
            .position(|date| date.at == at && date.and_later == answer.and_later);
        // At least as late a revision as the series' answer, to count over it.
        let order = order_after(known.map(|known| dates[known].order).max(order_of(entry)));
        let asked = known.map_or(0, |known| dates[known].asked);
        if known.is_some_and(|known| dates[known].order >= order)
            || (answer.sequence.is_none() && answer.stamp < asked)
        {
            continue;
        }
        if let Some(known) = known {
            dates.remove(known);
        }
        dates.push(DateAnswer {
            at,
            and_later: answer.and_later,
            response: Some(answer.response),
            order,
            asked,
        });
        set_dates(entry, &dates);
        changed = true;
    }
    changed.then(|| ical.to_string())
}

fn is_guest(line: &ICalendarEntry, addr: &str) -> bool {
    addr_of(line).trim().eq_ignore_ascii_case(addr.trim())
}

/// Give `attendees` the answers they have for the date at `at`, where later
/// than the one for the series.
pub(super) fn apply_date_answers(ical: &ICalendar, at: i64, attendees: &mut [Attendee]) {
    let Some(series) = master_index(ical) else {
        return;
    };
    for line in ical.components[series].properties(&Prop::Attendee) {
        let Some(latest) = date_answer(line, at) else {
            continue;
        };
        for attendee in attendees.iter_mut() {
            if is_guest(line, &attendee.addr) {
                attendee.partstat = latest.partstat().to_string();
            }
        }
    }
}

/// [`apply_date_answers`] on `own`, the date's VEVENT as it is mailed; `series`
/// is what the series' has.
pub(super) fn spell_out(series: &[ICalendarEntry], at: i64, own: &mut ICalendarComponent) {
    for line in series.iter().filter(|entry| entry.name == Prop::Attendee) {
        let Some(latest) = date_answer(line, at) else {
            continue;
        };
        let addr = addr_of(line);
        for entry in own
            .entries
            .iter_mut()
            .filter(|entry| entry.name == Prop::Attendee && is_guest(entry, &addr))
        {
            set_partstat(entry, latest.response);
        }
    }
}

fn set_partstat(line: &mut ICalendarEntry, response: Option<Response>) {
    line.params
        .retain(|param| !matches!(param.name, Param::Partstat));
    line.params.push(ICalendarParameter::partstat(
        response.map_or(ICalendarParticipationStatus::NeedsAction, |response| {
            response.partstat()
        }),
    ));
}

/// `ics` with every guest asked again about the date at `at`, by `revision`:
/// answers to an earlier one no longer count for it.
pub(super) fn ask_about(ics: &str, at: i64, revision: i64) -> String {
    let Some(mut ical) = calendar::parse_ical(ics) else {
        return ics.to_string();
    };
    let Some(series) = master_index(&ical) else {
        return ics.to_string();
    };
    let (organizer, _) = calendar::people_of(&ical.components[series]);
    for line in ical.components[series]
        .entries
        .iter_mut()
        .filter(|entry| entry.name == Prop::Attendee && !is_guest(entry, &organizer.addr))
    {
        let mut dates = dates_of(line);
        dates.retain(|date| date.at != at || date.and_later);
        dates.push(DateAnswer {
            at,
            and_later: false,
            response: None,
            order: (revision, 0),
            asked: store::now_unix(),
        });
        set_dates(line, &dates);
    }
    ical.to_string()
}

/// `ics` with `guests` asked by `revision`: what they answered to an earlier
/// one, before they were left out, no longer counts.
pub(super) fn ask(ics: &str, guests: &[Guest], revision: i64) -> String {
    let Some(mut ical) = calendar::parse_ical(ics).filter(|_| !guests.is_empty()) else {
        return ics.to_string();
    };
    for line in ical
        .components
        .iter_mut()
        .filter(|component| component.component_type == Kind::VEvent)
        .flat_map(|component| component.entries.iter_mut())
        .filter(|entry| {
            entry.name == Prop::Attendee && guests.iter().any(|guest| is_guest(entry, &guest.addr))
        })
    {
        forget(line, Some(revision));
    }
    ical.to_string()
}
