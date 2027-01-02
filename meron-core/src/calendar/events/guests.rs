//! Guests of an event the user organizes: who is invited, and who tells them.
//!
//! Guests live where a server keeps them, on the ATTENDEE lines of the
//! event's calendar data. Invitations, updates and cancellations are mailed
//! once: by the calendar's server when it schedules for the user (Google, and
//! any server with RFC 6638's `calendar-auto-schedule`), else by this app,
//! through the outbox. An event this app mails for says so ([`MAILED_HERE`]),
//! so one that came with guests some other way (a file, another client) never
//! mails anyone by being edited.

use std::collections::HashSet;

use anyhow::{Result, anyhow, ensure};
use calcard::common::PartialDateTime;
use calcard::icalendar::{
    ICalendar, ICalendarComponent, ICalendarComponentType as Kind, ICalendarEntry, ICalendarMethod,
    ICalendarParameter, ICalendarParameterName as Param, ICalendarParticipationRole,
    ICalendarParticipationStatus, ICalendarProperty as Prop, ICalendarScheduleAgentValue,
    ICalendarStatus, ICalendarValue, Uri,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use super::recurrence::{
    OCCURRENCE_RESPONSE, OwnOccurrence, excludes_occurrence, master_index, overrides, own_sequence,
    recurrence_instant, set_occurrence,
};
use super::{EventInput, answers, writable_calendar};
use crate::caldav;
use crate::calendar::{self, Person, addr_of};
use crate::store::{self, CalendarEvent};

/// Marks an event whose guests this app mails. Never sent to anyone.
pub(crate) const MAILED_HERE: &str = "X-MERON-MAILS-GUESTS";

/// Someone to invite, as an editor names them.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Guest {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub addr: String,
    /// Whether the meeting can go on without them.
    #[serde(default)]
    pub optional: bool,
}

/// Who mails the guests of an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Sender {
    /// The calendar's server, for the user as `organizer`.
    Server { organizer: Person },
    /// This app, from `organizer`, an address of the mail account `account`.
    Mail { account: String, organizer: Person },
}

impl Sender {
    fn organizer(&self) -> &Person {
        match self {
            Self::Server { organizer } | Self::Mail { organizer, .. } => organizer,
        }
    }
}

/// Who would mail the guests of an event in `calendar` (empty for this
/// device), from the mail account `account` when it is this app; empty picks
/// the one the calendar belongs to, else the first.
pub fn sender(conn: &Connection, calendar: &str, account: &str) -> Result<Sender> {
    let (dav, url) = match calendar {
        "" => (None, String::new()),
        id => {
            let calendar = writable_calendar(conn, id)?;
            let account = caldav::store::account(conn, &calendar.account)?;
            (account, calendar.url)
        }
    };
    if let Some(dav) = &dav {
        if dav.google {
            let address = caldav::google_calendar_id(&url).unwrap_or(dav.username.clone());
            return Ok(Sender::Server {
                organizer: named(conn, &address),
            });
        }
        let scheduling = caldav::store::scheduling(conn, &dav.id)?
            .ok_or_else(|| anyhow!("sync this calendar once before inviting people from it"))?;
        if let Some(address) = server_address(conn, &scheduling) {
            return Ok(Sender::Server {
                organizer: named(conn, &address),
            });
        }
    }
    let accounts = mail_accounts(conn)?;
    let chosen = if account.is_empty() {
        let login = dav.map(|dav| dav.username).unwrap_or_default();
        accounts
            .iter()
            .find(|(_, email)| !login.is_empty() && email.eq_ignore_ascii_case(login.trim()))
            .or_else(|| accounts.first())
    } else {
        accounts.iter().find(|(id, _)| id == account)
    };
    let (account, email) = chosen.ok_or_else(|| anyhow!("add a mail account to invite people"))?;
    let (addr, name) = store::resolve_send_from(conn, account, email, "")?;
    Ok(Sender::Mail {
        account: account.clone(),
        organizer: Person { name, addr },
    })
}

/// Who would invite an event's guests, for an editor to say.
#[derive(Debug, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GuestSender {
    /// The calendar's server sends invitations, rather than this app.
    pub server: bool,
    /// The address they come from.
    pub from: String,
    /// The mail account this app sends them with; empty when it does not.
    pub account: String,
    /// The event has guests this app invited: they are mailed of a change to
    /// it, or that it is off.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub invited: bool,
}

/// [`sender`], as an editor shows it: for the event `event_id` when it has
/// guests this app mails already, whatever is asked for.
pub fn guest_sender(
    conn: &Connection,
    event_id: &str,
    calendar: &str,
    account: &str,
) -> Result<GuestSender> {
    let event = store::event(conn, event_id)?;
    let existing = match &event {
        Some(event) => existing_sender(conn, event)?,
        None => None,
    };
    let invited = existing.is_some();
    let stays = event
        .as_ref()
        .is_some_and(|event| event.calendar == calendar);
    let sender = match existing {
        // Mailed from here once, it always is, from the same address, in any
        // calendar whose server does not invite.
        Some(existing) if stays => existing,
        Some(existing) => match sender(conn, calendar, account)? {
            Sender::Mail { .. } => existing,
            server => server,
        },
        None => as_organized(conn, event.as_ref(), sender(conn, calendar, account)?),
    };
    Ok(match sender {
        Sender::Server { organizer } => GuestSender {
            server: true,
            from: organizer.addr,
            account: String::new(),
            invited,
        },
        Sender::Mail { account, organizer } => GuestSender {
            server: false,
            from: organizer.addr,
            account,
            invited,
        },
    })
}

/// The address the server schedules for the user under: one of a mail
/// account here when it knows several. `None` when it does not schedule, or
/// knows no address of theirs, without which it would leave guests untold.
fn server_address(conn: &Connection, scheduling: &caldav::Scheduling) -> Option<String> {
    if !scheduling.automatic {
        return None;
    }
    let mine = store::all_self_addrs(conn);
    scheduling
        .addresses
        .iter()
        .find(|address| mine.contains(&address.to_ascii_lowercase()))
        .or_else(|| scheduling.addresses.first())
        .cloned()
}

/// Mail accounts that can send, in the order the app lists them, each with its
/// address: the login, as `account.list` has it, for one stored without.
fn mail_accounts(conn: &Connection) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT id, COALESCE(NULLIF(TRIM(email), ''),
                             CASE WHEN json_valid(config) THEN json_extract(config, '$.user') END,
                             '')
         FROM accounts WHERE engine = 'mail' ORDER BY sort_order, id",
    )?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?;
    let mut accounts: Vec<(String, String)> = rows.collect::<rusqlite::Result<_>>()?;
    // A login that is only a name is no address to invite anyone from.
    accounts.retain(|(_, address)| address.contains('@'));
    Ok(accounts)
}

/// `address` with the name its mail account sends under, if one has it.
fn named(conn: &Connection, address: &str) -> Person {
    let address = address.trim();
    let name = account_of(conn, address)
        .and_then(|account| store::resolve_send_from(conn, &account, address, address).ok())
        .map(|(_, name)| name)
        .unwrap_or_default();
    Person {
        name,
        addr: address.to_string(),
    }
}

/// The mail account that has `address`, its own before an alias.
fn account_of(conn: &Connection, address: &str) -> Option<String> {
    let accounts = mail_accounts(conn).ok()?;
    let address = address.trim().to_ascii_lowercase();
    accounts
        .iter()
        .find(|(_, email)| email.trim().eq_ignore_ascii_case(&address))
        .or_else(|| {
            accounts
                .iter()
                .find(|(id, _)| store::self_addrs(conn, id).contains(&address))
        })
        .map(|(id, _)| id.clone())
}

fn is_event(component: &ICalendarComponent) -> bool {
    component.component_type == Kind::VEvent
}

fn marker_name() -> Prop {
    Prop::Other(MAILED_HERE.to_string())
}

/// Whether the series has [`MAILED_HERE`], not merely its name in some text.
fn is_marked(ics: &str) -> bool {
    calendar::parse_ical(ics)
        .and_then(|ical| {
            let series = master_index(&ical)?;
            Some(ical.components[series].has_property(&marker_name()))
        })
        .unwrap_or(false)
}

/// Whether this app mails the guests of `event`: it says so, and its
/// organizer is a mail account here. In a calendar shared with someone, or
/// with that account gone, they are not this user's to mail.
pub(super) fn mailed_here(conn: &Connection, event: &CalendarEvent) -> bool {
    // The quick look first: most events have no such thing anywhere.
    event.invite_uid.is_empty()
        && event.ics.contains(MAILED_HERE)
        && is_marked(&event.ics)
        && series_people(&event.ics)
            .is_some_and(|(organizer, _)| account_of(conn, &organizer.addr).is_some())
}

/// Whether someone else organizes `event`, whose guests are theirs to choose.
pub(super) fn organized_elsewhere(conn: &Connection, event: &CalendarEvent) -> bool {
    if !event.invite_uid.is_empty() {
        return true;
    }
    if mailed_here(conn, event) {
        return false;
    }
    let Some(organizer) = series_people(&event.ics).map(|(organizer, _)| organizer.addr) else {
        return false;
    };
    let organizer = organizer.trim().to_ascii_lowercase();
    if organizer.is_empty() || store::all_self_addrs(conn).contains(&organizer) {
        return false;
    }
    let found = caldav::store::calendar(conn, &event.calendar)
        .ok()
        .flatten()
        .and_then(|calendar| {
            let dav = caldav::store::account(conn, &calendar.account).ok()??;
            Some((dav, calendar.url))
        });
    let Some((dav, url)) = found else {
        return true;
    };
    if dav.google
        && caldav::google_calendar_id(&url)
            .is_some_and(|address| address.eq_ignore_ascii_case(&organizer))
    {
        return false;
    }
    let known = caldav::store::scheduling(conn, &dav.id)
        .ok()
        .flatten()
        .unwrap_or_default();
    organizer != dav.username.trim().to_ascii_lowercase()
        && !known
            .addresses
            .iter()
            .any(|address| address.eq_ignore_ascii_case(&organizer))
}

fn series_people(ics: &str) -> Option<(Person, Vec<calendar::Attendee>)> {
    let ical = calendar::parse_ical(ics)?;
    let series = master_index(&ical)?;
    Some(calendar::people_of(&ical.components[series]))
}

/// The guests of an event, its organizer left out where listed among them.
fn guests_of(ics: &str) -> Vec<Guest> {
    let Some((organizer, attendees)) = series_people(ics) else {
        return Vec::new();
    };
    without_organizer(&organizer, attendees)
}

fn without_organizer(organizer: &Person, attendees: Vec<calendar::Attendee>) -> Vec<Guest> {
    attendees
        .into_iter()
        .filter(|attendee| !attendee.addr.eq_ignore_ascii_case(&organizer.addr))
        .map(|attendee| Guest {
            name: attendee.name,
            addr: attendee.addr,
            optional: attendee.optional,
        })
        .collect()
}

/// The guests an editor sent: each address once, without the organizer's own.
fn cleaned(guests: &[Guest], organizer: &str) -> Result<Vec<Guest>> {
    let mut seen = HashSet::from([organizer.trim().to_ascii_lowercase()]);
    let mut out = Vec::new();
    for guest in guests {
        let addr = guest.addr.trim();
        let whole = addr.split_once('@').is_some_and(|(user, domain)| {
            !user.is_empty() && !domain.is_empty() && !domain.contains('@')
        });
        ensure!(
            whole
                && !addr.contains(|c: char| c.is_whitespace()
                    || c.is_control()
                    || "<>,;\"".contains(c)),
            "not an email address: {addr}"
        );
        if seen.insert(addr.to_ascii_lowercase()) {
            out.push(Guest {
                name: guest
                    .name
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect::<String>()
                    .trim()
                    .to_string(),
                addr: addr.to_string(),
                optional: guest.optional,
            });
        }
    }
    Ok(out)
}

fn same_guests(left: &[Guest], right: &[Guest]) -> bool {
    let key = |guests: &[Guest]| {
        guests
            .iter()
            .map(|guest| (guest.addr.trim().to_ascii_lowercase(), guest.optional))
            .collect::<HashSet<_>>()
    };
    key(left) == key(right)
}

fn mailto(addr: &str) -> ICalendarValue {
    ICalendarValue::Uri(Uri::Location(format!("mailto:{addr}")))
}

/// `ics` inviting exactly `guests`. Someone invited already keeps their line,
/// answer and all. None left: it is a meeting no more.
fn with_guests(ics: &str, sender: &Sender, guests: &[Guest]) -> Result<String> {
    let mut ical =
        calendar::parse_ical(ics).ok_or_else(|| anyhow!("stored event is not iCalendar"))?;
    let organizer = sender.organizer();
    let here = matches!(sender, Sender::Mail { .. });
    let series_had = guests_of(ics);
    for component in ical.components.iter_mut().filter(|c| is_event(c)) {
        // A date changed on its own follows the series' guests unless it
        // lists its own.
        let series = !component.is_recurrence_override();
        if !series && !component.has_property(&Prop::Attendee) {
            continue;
        }
        let (named, _) = calendar::people_of(component);
        let lines: Vec<ICalendarEntry> = component
            .entries
            .iter()
            .filter(|entry| entry.name == Prop::Attendee)
            .cloned()
            .collect();
        component
            .entries
            .retain(|entry| entry.name != Prop::Attendee && entry.name != marker_name());
        if guests.is_empty() {
            component
                .entries
                .retain(|entry| entry.name != Prop::Organizer);
            continue;
        }
        // An address of the user's no mail account here has (their calendar
        // login, say) gives way to the one that mails: see [`as_organized`].
        let replaced = here && !named.addr.eq_ignore_ascii_case(&organizer.addr);
        if replaced {
            component
                .entries
                .retain(|entry| entry.name != Prop::Organizer);
        }
        if named.addr.is_empty() || replaced {
            let mut params = Vec::new();
            if !organizer.name.trim().is_empty() {
                params.push(ICalendarParameter::cn(organizer.name.trim().to_string()));
            }
            component.add_property_with_params(Prop::Organizer, params, mailto(&organizer.addr));
        }
        if here && series {
            component.add_property(marker_name(), ICalendarValue::Text("1".to_string()));
        }
        // The organizer's own line, where the calendar keeps one.
        component.entries.extend(
            lines
                .iter()
                .filter(|line| {
                    !replaced
                        && !named.addr.is_empty()
                        && addr_of(line).eq_ignore_ascii_case(&named.addr)
                })
                .cloned(),
        );
        let listed = if series {
            guests.to_vec()
        } else {
            on_date(&guests_on(&lines, &named), &series_had, guests)
        };
        for guest in &listed {
            let mut line = lines
                .iter()
                .find(|line| addr_of(line).eq_ignore_ascii_case(&guest.addr))
                .cloned()
                .unwrap_or_else(|| {
                    let mut params = vec![
                        ICalendarParameter::partstat(ICalendarParticipationStatus::NeedsAction),
                        ICalendarParameter::rsvp(true),
                    ];
                    if !guest.name.is_empty() {
                        params.push(ICalendarParameter::cn(guest.name.clone()));
                    }
                    ICalendarEntry {
                        name: Prop::Attendee,
                        params,
                        values: vec![mailto(&guest.addr)],
                    }
                });
            line.params
                .retain(|param| !matches!(param.name, Param::Role | Param::ScheduleAgent));
            line.params
                .push(ICalendarParameter::role(if guest.optional {
                    ICalendarParticipationRole::OptParticipant
                } else {
                    ICalendarParticipationRole::ReqParticipant
                }));
            // A server that schedules after all leaves these to this app.
            if here {
                line.params.push(ICalendarParameter::schedule_agent(
                    ICalendarScheduleAgentValue::Client,
                ));
            }
            component.entries.push(line);
        }
    }
    Ok(ical.to_string())
}

/// `ics` with each date changed on its own naming the series' people where it
/// names none: a server that invites reads one without as having no guests.
/// Those of the date at `asked` are asked again.
fn people_on_dates(ics: &str, asked: Option<i64>) -> String {
    let Some(mut ical) = calendar::parse_ical(ics) else {
        return ics.to_string();
    };
    let Some(series) = master_index(&ical) else {
        return ics.to_string();
    };
    let (organizer, _) = calendar::people_of(&ical.components[series]);
    let people: Vec<ICalendarEntry> = ical.components[series]
        .entries
        .iter()
        .filter(|entry| matches!(entry.name, Prop::Organizer | Prop::Attendee))
        .cloned()
        .collect();
    let asked = asked.and_then(|at| date_index(&ical, at).ok());
    let mut changed = false;
    for (index, component) in ical.components.iter_mut().enumerate() {
        if !is_event(component) || !component.is_recurrence_override() {
            continue;
        }
        if !component.has_property(&Prop::Attendee) {
            component
                .entries
                .retain(|entry| entry.name != Prop::Organizer);
            component.entries.extend(people.iter().cloned());
            changed = true;
        }
        if asked == Some(index) {
            ask_lines(component, &organizer, None);
            changed = true;
        }
    }
    if changed {
        ical.to_string()
    } else {
        ics.to_string()
    }
}

/// The guests `lines` name, `organizer` left out.
fn guests_on(lines: &[ICalendarEntry], organizer: &Person) -> Vec<Guest> {
    let mut component = ICalendarComponent::new(Kind::VEvent);
    component.entries = lines.to_vec();
    without_organizer(organizer, calendar::people_of(&component).1)
}

/// A date's `own` guests after the series' went from `before` to `after`: who
/// was added, left out or needed otherwise is on the date too, and who the
/// date alone has, or has not, stays so.
pub(super) fn on_date(own: &[Guest], before: &[Guest], after: &[Guest]) -> Vec<Guest> {
    fn find<'a>(list: &'a [Guest], guest: &Guest) -> Option<&'a Guest> {
        list.iter()
            .find(|other| other.addr.eq_ignore_ascii_case(&guest.addr))
    }
    let kept = own.iter().filter_map(|guest| {
        let mut guest = guest.clone();
        match (find(before, &guest), find(after, &guest)) {
            (Some(_), None) => return None,
            (Some(was), Some(now)) if was.optional != now.optional => guest.optional = now.optional,
            _ => {}
        }
        Some(guest)
    });
    let added = after
        .iter()
        .filter(|guest| find(before, guest).is_none() && find(own, guest).is_none())
        .cloned();
    kept.chain(added).collect()
}

/// `ics` with every guest asked again: an answer was to the time it had.
/// `revision` is the one that asks, where their answers are mailed here.
fn unanswered(ics: &str, revision: Option<i64>) -> String {
    let Some(mut ical) = calendar::parse_ical(ics) else {
        return ics.to_string();
    };
    for component in ical.components.iter_mut().filter(|c| is_event(c)) {
        let (organizer, _) = calendar::people_of(component);
        ask_lines(component, &organizer, revision);
    }
    ical.to_string()
}

fn ask_lines(component: &mut ICalendarComponent, organizer: &Person, revision: Option<i64>) {
    for line in component.entries.iter_mut().filter(|entry| {
        entry.name == Prop::Attendee && !addr_of(entry).eq_ignore_ascii_case(&organizer.addr)
    }) {
        line.params
            .retain(|param| !matches!(param.name, Param::Partstat | Param::Rsvp));
        line.params.push(ICalendarParameter::partstat(
            ICalendarParticipationStatus::NeedsAction,
        ));
        line.params.push(ICalendarParameter::rsvp(true));
        answers::forget(line, revision);
    }
}

/// `ics` as a revision past `than`, in the series and in each date of its own.
fn revised(ics: &str, than: i64) -> String {
    let Some(mut ical) = calendar::parse_ical(ics) else {
        return ics.to_string();
    };
    let next = than + 1;
    for component in ical.components.iter_mut().filter(|c| is_event(c)) {
        if own_sequence(component) < next {
            component
                .entries
                .retain(|entry| entry.name != Prop::Sequence);
            component.add_sequence(next);
        }
    }
    ical.to_string()
}

fn series_sequence(ics: &str) -> i64 {
    calendar::parse_ical(ics)
        .and_then(|ical| master_index(&ical).map(|index| own_sequence(&ical.components[index])))
        .unwrap_or(0)
}

/// Apply the guests `input` asks for to `event`, just saved.
fn apply_guests(conn: &Connection, event: &mut CalendarEvent, input: &EventInput) -> Result<()> {
    let Some(asked) = &input.guests else {
        return Ok(());
    };
    let current = guests_of(&event.ics);
    // Left as the editor opened: whatever a sync brought since stays.
    let opened = input
        .original
        .as_deref()
        .and_then(|original| original.guests.as_deref());
    if opened.is_some_and(|opened| same_guests(opened, asked)) || same_guests(&current, asked) {
        return Ok(());
    }
    ensure!(
        !organized_elsewhere(conn, event),
        "an event's guests are its organizer's to change"
    );
    // Mailed from here once, it always is, from the same address.
    let sender = match existing_sender(conn, event)? {
        Some(sender) => sender,
        None => as_organized(
            conn,
            Some(event),
            sender(conn, &event.calendar, &input.send_from)?,
        ),
    };
    let guests = cleaned(asked, &sender.organizer().addr)?;
    if event.ics.is_empty() {
        event.ics = caldav::ics::new_ics(event, &event.id);
    }
    event.ics = with_guests(&event.ics, &sender, &guests)?;
    if matches!(sender, Sender::Server { .. }) && !guests.is_empty() {
        event.ics = people_on_dates(&event.ics, None);
    }
    Ok(())
}

/// `sender`, or for an `event` that names one of the user's mail accounts as its
/// organizer already (one from a file, say), that account: it stays theirs.
fn as_organized(conn: &Connection, event: Option<&CalendarEvent>, sender: Sender) -> Sender {
    let organizer = event
        .and_then(|event| series_people(&event.ics))
        .map(|(organizer, _)| organizer)
        .filter(|organizer| !organizer.addr.is_empty());
    match (sender, organizer) {
        (Sender::Mail { account, organizer }, Some(named)) => match account_of(conn, &named.addr) {
            Some(account) => Sender::Mail {
                account,
                organizer: named,
            },
            None => Sender::Mail { account, organizer },
        },
        (sender, _) => sender,
    }
}

/// Whether changing `event` has its guests asked again, by this app or the
/// calendar's server.
fn asks_again(conn: &Connection, event: &CalendarEvent) -> bool {
    mailed_here(conn, event)
        || (!event.calendar.is_empty()
            && !organized_elsewhere(conn, event)
            && matches!(sender(conn, &event.calendar, ""), Ok(Sender::Server { .. })))
}

/// Who mails for an event this app already does.
fn existing_sender(conn: &Connection, event: &CalendarEvent) -> Result<Option<Sender>> {
    if !mailed_here(conn, event) {
        return Ok(None);
    }
    let (organizer, _) =
        series_people(&event.ics).ok_or_else(|| anyhow!("stored event is not iCalendar"))?;
    let account = account_of(conn, &organizer.addr)
        .ok_or_else(|| anyhow!("no mail account for {}", organizer.addr))?;
    Ok(Some(Sender::Mail { account, organizer }))
}

/// After a create, an edit or an undo saved `id`: the guests asked for, and
/// the mail this app owes them, queued in the same transaction. `before` is
/// the event as it was, `None` for one that was not there.
pub(super) fn settle(
    conn: &Connection,
    before: Option<&CalendarEvent>,
    id: &str,
    input: Option<&EventInput>,
    result: &mut Value,
) -> Result<()> {
    let Some(mut event) = store::event(conn, id)? else {
        return Ok(());
    };
    if !event.invite_uid.is_empty() {
        return Ok(());
    }
    if let Some(before) = before.filter(|before| before.calendar != event.calendar) {
        ensure_same_sender(conn, before, &event, input)?;
    }
    let unsettled = event.ics.clone();
    if let Some(input) = input.filter(|input| input.recurrence_id.is_none()) {
        apply_guests(conn, &mut event, input)?;
    }
    let was_mailed = before.filter(|before| mailed_here(conn, before));
    let moved = before.is_some_and(|before| {
        (
            before.start_at,
            before.end_at,
            before.all_day,
            &before.rrule,
        ) != (event.start_at, event.end_at, event.all_day, &event.rrule)
    });
    // With nobody to ask them again, what they answered is all there is.
    if moved && !guests_of(&event.ics).is_empty() && asks_again(conn, &event) {
        let asks = mailed_here(conn, &event)
            .then(|| before.map_or(0, |before| series_sequence(&before.ics)) + 1);
        event.ics = unanswered(&event.ics, asks);
    }
    let mut mails = 0;
    if was_mailed.is_some() || mailed_here(conn, &event) {
        mails = tell(conn, before, was_mailed.is_some(), &mut event)?;
    }
    if event.ics != unsettled {
        keep(conn, &event, result)?;
    }
    if mails > 0 {
        result["mailed"] = json!(mails);
    }
    Ok(())
}

fn keep(conn: &Connection, event: &CalendarEvent, result: &mut Value) -> Result<()> {
    let saved = store::save_event(conn, event)?;
    if !saved.calendar.is_empty() {
        caldav::store::mark_changed(conn, &saved.id)?;
    }
    result["event"] = super::event_json(&saved);
    Ok(())
}

/// [`settle`] after the date at `at` of the series `before` was changed,
/// dropped or brought back on its own: its guests are told of that date, and
/// of nothing else. A new time asks them about it again. For a dropped date,
/// returns the queued message, for an undo to [`take_back`].
pub(super) fn settle_date(
    conn: &Connection,
    before: &CalendarEvent,
    at: i64,
    result: &mut Value,
) -> Result<Option<String>> {
    let Some(mut event) = store::event(conn, &before.id)? else {
        return Ok(None);
    };
    if !mailed_here(conn, &event) {
        // The calendar's server tells them, if that date says who they are.
        if !event.calendar.is_empty() && !guests_of(&event.ics).is_empty() {
            let times = |event| OneDate::of(event, at).ok().map(|date| date.times());
            let moved = !excludes_occurrence(&event, at) && times(before) != times(&event);
            let asked = (moved && asks_again(conn, &event)).then_some(at);
            let named = people_on_dates(&event.ics, asked);
            if named != event.ics {
                event.ics = named;
                keep(conn, &event, result)?;
            }
        }
        return Ok(None);
    }
    let was = (!excludes_occurrence(before, at))
        .then(|| OneDate::of(before, at))
        .transpose()?;
    let dropped = excludes_occurrence(&event, at);
    let now = if dropped {
        None
    } else {
        Some(OneDate::of(&event, at)?)
    };
    if was.as_ref().map(OneDate::gist) == now.as_ref().map(OneDate::gist) {
        return Ok(None);
    }
    let sequence = series_sequence(&before.ics);
    event.ics = revised(&event.ics, sequence);
    let mut mail = None;
    match (&was, &now) {
        (Some(was), None) => {
            let guests = was.guests();
            if !guests.is_empty() {
                let ics = cancel_ics(&was.ics, Some(at), &guests)?;
                let id = queue(conn, &was.shown(before), &guests, Notice::CancelDate, ics)?;
                hold(conn, &id)?;
                mail = Some(id);
            }
        }
        (_, Some(now)) => {
            let moved = was.as_ref().is_none_or(|was| was.times() != now.times());
            if moved {
                event.ics = answers::ask_about(&event.ics, at, sequence + 1);
            }
            let now = OneDate::of(&event, at)?;
            let guests = now.guests();
            if !guests.is_empty() {
                let ics = request_ics(&now.ics, Some(at))?;
                let instead_of = was
                    .filter(|_| moved)
                    .map(|was| when(&was.shown(before)))
                    .unwrap_or_default();
                let kind = Notice::UpdateDate { instead_of };
                mail = Some(queue(conn, &now.shown(&event), &guests, kind, ics)?);
            }
        }
        (None, None) => {}
    }
    keep(conn, &event, result)?;
    if mail.is_some() {
        result["mailed"] = json!(1);
    }
    Ok(mail.filter(|_| dropped))
}

/// One date of a series, as its guests have it.
struct OneDate {
    /// The series' data, with an override for the date.
    ics: String,
    /// The override, with what it takes from the series.
    alone: calendar::Invite,
}

impl OneDate {
    fn of(event: &CalendarEvent, at: i64) -> Result<Self> {
        let ics = with_own_date(event, at)?;
        let alone = calendar::parse_invite(&request_ics(&ics, Some(at))?)
            .ok_or_else(|| anyhow!("this date cannot be read"))?;
        Ok(Self { ics, alone })
    }

    fn times(&self) -> (i64, i64, bool) {
        (self.alone.start, self.alone.end, self.alone.all_day)
    }

    /// What its guests see of it: see [`gist`].
    fn gist(&self) -> ((i64, i64, bool), [&str; 3]) {
        let texts = [
            &self.alone.summary,
            &self.alone.location,
            &self.alone.description,
        ];
        (self.times(), texts.map(|text| text.trim()))
    }

    fn guests(&self) -> Vec<Guest> {
        without_organizer(&self.alone.organizer, self.alone.attendees.clone())
    }

    /// `series` with this date's own title, place, notes and times, for the
    /// text of a message about it.
    fn shown(&self, series: &CalendarEvent) -> CalendarEvent {
        CalendarEvent {
            title: self.alone.summary.clone(),
            location: self.alone.location.clone(),
            notes: self.alone.description.clone(),
            start_at: self.alone.start,
            end_at: self.alone.end,
            all_day: self.alone.all_day,
            recurring: false,
            ..series.clone()
        }
    }
}

/// `event`'s data with an override for the date at `at`, as the series has it
/// when it has none.
fn with_own_date(event: &CalendarEvent, at: i64) -> Result<String> {
    let ical =
        calendar::parse_ical(&event.ics).ok_or_else(|| anyhow!("stored event is not iCalendar"))?;
    if overrides(&ical).any(|own| recurrence_instant(&ical, own) == Some(at)) {
        return Ok(event.ics.clone());
    }
    let series = &ical.components
        [master_index(&ical).ok_or_else(|| anyhow!("stored event has no series"))?];
    set_occurrence(
        &event.ics,
        at,
        event.all_day,
        Some(OwnOccurrence {
            title: &calendar::text_of(series, Prop::Summary),
            notes: &calendar::text_of(series, Prop::Description),
            location: &calendar::text_of(series, Prop::Location),
            start: at,
            end: at + (event.end_at - event.start_at),
            all_day: event.all_day,
        }),
    )
}

/// A meeting stays with whoever mails its guests: moved to the other, they
/// would be told twice, or that it is off.
fn ensure_same_sender(
    conn: &Connection,
    before: &CalendarEvent,
    after: &CalendarEvent,
    input: Option<&EventInput>,
) -> Result<()> {
    let guests = guests_of(&before.ics);
    if guests.is_empty() || organized_elsewhere(conn, before) {
        return Ok(());
    }
    // A server tells guests itself that an event it loses is off, even one
    // that only went to another calendar.
    let here = mailed_here(conn, before);
    let lands_here = match after.calendar.as_str() {
        "" => true,
        id => matches!(sender(conn, id, "")?, Sender::Mail { .. }),
    };
    // All its guests gone in the same edit, there is nobody left to confuse.
    let emptied = input
        .and_then(|input| input.guests.as_ref())
        .is_some_and(Vec::is_empty);
    ensure!(
        (here && lands_here) || emptied,
        "an event with guests cannot move to this calendar without telling them it is \
         cancelled; remove its guests first"
    );
    Ok(())
}

/// Tell the guests of an event this app mails for what changed since
/// `before`: those new to it that they are invited, those left out that it is
/// off for them, and the others of the change, if they would see one.
/// Those of an event not `mailed` from here until now (one from a file, say)
/// were invited by other means: they hear of it only if it changed.
/// Returns how many messages were queued.
fn tell(
    conn: &Connection,
    before: Option<&CalendarEvent>,
    mailed: bool,
    event: &mut CalendarEvent,
) -> Result<usize> {
    let revision = before.map(|before| series_sequence(&before.ics));
    let old = before
        .map(|before| guests_of(&before.ics))
        .unwrap_or_default();
    let new = guests_of(&event.ics);
    let without = |from: &[Guest], list: &[Guest]| -> Vec<Guest> {
        from.iter()
            .filter(|guest| {
                !list
                    .iter()
                    .any(|other| other.addr.eq_ignore_ascii_case(&guest.addr))
            })
            .cloned()
            .collect()
    };
    let removed = without(&old, &new);
    let added = without(&new, &old);
    // Needed now, or no more: for them to know.
    let needed: Vec<Guest> = new
        .iter()
        .filter(|guest| {
            old.iter().any(|other| {
                other.addr.eq_ignore_ascii_case(&guest.addr) && other.optional != guest.optional
            })
        })
        .cloned()
        .collect();
    let changed = before.is_some_and(|before| gist(&before.ics) != gist(&event.ics));
    // Someone added can have been called off before: theirs is a later
    // revision than that too, and what they answered then is over.
    if let Some(revision) = revision
        && (changed || !removed.is_empty() || !added.is_empty() || !needed.is_empty())
    {
        event.ics = answers::ask(&revised(&event.ics, revision), &added, revision + 1);
    }
    let mut mails = 0;
    if let Some(before) = before.filter(|_| mailed && !removed.is_empty()) {
        cancel(conn, before, &removed)?;
        mails += 1;
    }
    let told = if changed {
        without(&new, &added)
    } else {
        needed
    };
    for (to, kind) in [(added, Notice::Invite), (told, Notice::Update)] {
        if !to.is_empty() {
            queue(conn, event, &to, kind, request_ics(&event.ics, None)?)?;
            mails += 1;
        }
    }
    Ok(mails)
}

/// How long a deletion can be undone before its guests hear of it, in
/// seconds: a little longer than the undo is offered.
const UNDO_GRACE: i64 = 15;

/// Tell every guest of `event`, being deleted, that it is off. Returns the
/// queued message, for an undo to [`take_back`].
pub(super) fn call_off(conn: &Connection, event: &CalendarEvent) -> Result<Option<String>> {
    let guests = guests_of(&event.ics);
    if !mailed_here(conn, event) || guests.is_empty() {
        return Ok(None);
    }
    let mail = cancel(conn, event, &guests)?;
    hold(conn, &mail)?;
    Ok(Some(mail))
}

/// Keep the queued `mail` back for as long as what it tells can be undone.
fn hold(conn: &Connection, mail: &str) -> Result<()> {
    conn.execute(
        "UPDATE scheduled_mail SET send_at = send_at + ?2 WHERE id = ?1",
        params![mail, UNDO_GRACE],
    )?;
    Ok(())
}

/// Drop a message from [`call_off`] or [`settle_date`] that has not gone out; whether it had not.
pub(super) fn take_back(conn: &Connection, mail: &str) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM scheduled_mail WHERE id = ?1 AND status = 'queued' AND retry_count = 0",
        [mail],
    )? > 0)
}

/// `event`, brought back after [`call_off`], past the revision that said it
/// was off: its guests are asked anew.
pub(super) fn called_on_again(conn: &Connection, event: &mut CalendarEvent) {
    if mailed_here(conn, event) {
        let called_off = series_sequence(&event.ics) + 1;
        event.ics = unanswered(&revised(&event.ics, called_off), Some(called_off + 1));
    }
}

#[derive(PartialEq)]
enum Notice {
    Invite,
    Update,
    Cancel,
    /// One date of a series changed; `instead_of` is when it was, if it moved.
    UpdateDate {
        instead_of: String,
    },
    CancelDate,
}

fn cancel(conn: &Connection, event: &CalendarEvent, guests: &[Guest]) -> Result<String> {
    let ics = cancel_ics(&event.ics, None, guests)?;
    queue(conn, event, guests, Notice::Cancel, ics)
}

/// Properties no guest is to get: how this app and the calendar's server keep
/// the event.
fn private(name: &Prop) -> bool {
    matches!(name, Prop::Other(name) if name == MAILED_HERE || name == OCCURRENCE_RESPONSE)
}

/// What guests see of an event besides who else is invited, to tell an edit
/// worth mailing from one that is not (alerts, an answer coming in).
fn gist(ics: &str) -> Vec<String> {
    let Some(mut ical) = calendar::parse_ical(ics) else {
        return Vec::new();
    };
    strip(&mut ical);
    let mut out = Vec::new();
    for component in ical.components.iter_mut().filter(|c| is_event(c)) {
        component.entries.retain(|entry| {
            matches!(
                entry.name,
                Prop::Summary
                    | Prop::Description
                    | Prop::Location
                    | Prop::Dtstart
                    | Prop::Dtend
                    | Prop::Duration
                    | Prop::Rrule
                    | Prop::Rdate
                    | Prop::Exdate
                    | Prop::RecurrenceId
            )
        });
        let mut lines: Vec<String> = component
            .entries
            .iter()
            .map(|entry| format!("{entry:?}"))
            .collect();
        lines.sort();
        out.push(lines.join("\n"));
    }
    out.sort();
    out
}

/// Take out what is the user's own: alarms, and how the event is kept.
fn strip(ical: &mut ICalendar) {
    let alarms: Vec<u32> = ical
        .components
        .iter()
        .enumerate()
        .filter(|(_, component)| component.component_type == Kind::VAlarm)
        .map(|(index, _)| index as u32)
        .collect();
    if !alarms.is_empty() {
        ical.remove_component_ids(&alarms);
    }
    for component in ical.components.iter_mut().filter(|c| is_event(c)) {
        component.entries.retain(|entry| !private(&entry.name));
        for entry in &mut component.entries {
            entry.params.retain(|param| {
                !answers::is_record(param)
                    && !matches!(
                        param.name,
                        Param::ScheduleAgent | Param::ScheduleStatus | Param::ScheduleForceSend
                    )
            });
        }
    }
}

fn set_method(ical: &mut ICalendar, method: ICalendarMethod) {
    for component in ical
        .components
        .iter_mut()
        .filter(|c| c.component_type == Kind::VCalendar)
    {
        component.entries.retain(|entry| entry.name != Prop::Method);
        component.add_property(Prop::Method, ICalendarValue::Method(method.clone()));
    }
}

fn stamp(component: &mut ICalendarComponent) {
    component
        .entries
        .retain(|entry| entry.name != Prop::Dtstamp);
    component.add_dtstamp(PartialDateTime::from_utc_timestamp(store::now_unix()));
}

/// The event as its guests get it (`METHOD:REQUEST`): whole, or only the date
/// at `only`, which has an override. A date changed on its own spells out what
/// it takes from the series, and who answered what about it.
fn request_ics(ics: &str, only: Option<i64>) -> Result<String> {
    let mut ical = spelled_out(ics)?;
    if let Some(at) = only {
        let own = date_index(&ical, at)?;
        let event = ical.components[own].clone();
        ical = lone(&ical, event);
    }
    set_method(&mut ical, ICalendarMethod::Request);
    for component in ical.components.iter_mut().filter(|c| is_event(c)) {
        stamp(component);
    }
    Ok(ical.to_string())
}

fn date_index(ical: &ICalendar, at: i64) -> Result<usize> {
    ical.components
        .iter()
        .position(|component| {
            is_event(component)
                && component.is_recurrence_override()
                && recurrence_instant(ical, component) == Some(at)
        })
        .ok_or_else(|| anyhow!("this date is no longer in the series"))
}

/// A calendar of `event` alone, with the time zones it needs from `from`.
fn lone(from: &ICalendar, event: ICalendarComponent) -> ICalendar {
    let mut root = ICalendarComponent::new(Kind::VCalendar);
    root.add_property(
        Prop::Prodid,
        ICalendarValue::Text("-//Meron//Meron//EN".to_string()),
    );
    root.add_property(Prop::Version, ICalendarValue::Text("2.0".to_string()));
    root.component_ids = vec![1];
    let mut out = ICalendar {
        components: vec![root, event],
    };
    out.copy_timezones(from);
    out
}

/// `ics` without what is the user's own, each date changed on its own saying
/// all there is to say of it.
fn spelled_out(ics: &str) -> Result<ICalendar> {
    let mut ical =
        calendar::parse_ical(ics).ok_or_else(|| anyhow!("stored event is not iCalendar"))?;
    let dates: Vec<Option<i64>> = ical
        .components
        .iter()
        .map(|component| {
            (is_event(component) && component.is_recurrence_override())
                .then(|| recurrence_instant(&ical, component))
                .flatten()
        })
        .collect();
    let series = master_index(&ical)
        .map(|index| ical.components[index].entries.clone())
        .unwrap_or_default();
    for (component, date) in ical.components.iter_mut().zip(dates) {
        if let Some(at) = date {
            for name in [
                Prop::Summary,
                Prop::Description,
                Prop::Location,
                Prop::Organizer,
                Prop::Attendee,
            ] {
                if !component.has_property(&name) {
                    let inherited = series.iter().filter(|entry| entry.name == name).cloned();
                    component.entries.extend(inherited);
                }
            }
            answers::spell_out(&series, at, component);
        }
    }
    strip(&mut ical);
    Ok(ical)
}

/// What tells `guests` the event, or its date at `only` (which has an
/// override), is off for them (`METHOD:CANCEL`).
fn cancel_ics(ics: &str, only: Option<i64>, guests: &[Guest]) -> Result<String> {
    let ical = spelled_out(ics)?;
    let about = match only {
        Some(at) => date_index(&ical, at)?,
        None => master_index(&ical).ok_or_else(|| anyhow!("stored event has no series"))?,
    };
    let mut event = ICalendarComponent::new(Kind::VEvent);
    event.entries = ical.components[about]
        .entries
        .iter()
        .filter(|entry| {
            matches!(
                entry.name,
                Prop::Uid
                    | Prop::Dtstart
                    | Prop::Dtend
                    | Prop::Duration
                    | Prop::Summary
                    | Prop::Location
                    | Prop::Organizer
                    | Prop::Rrule
                    | Prop::RecurrenceId
            ) || (entry.name == Prop::Attendee
                && guests
                    .iter()
                    .any(|guest| guest.addr.eq_ignore_ascii_case(&addr_of(entry))))
        })
        .cloned()
        .collect();
    event.add_sequence(own_sequence(&ical.components[about]) + 1);
    event.add_property(
        Prop::Status,
        ICalendarValue::Status(ICalendarStatus::Cancelled),
    );
    stamp(&mut event);
    let mut out = lone(&ical, event);
    set_method(&mut out, ICalendarMethod::Cancel);
    Ok(out.to_string())
}

/// When the event is, for those whose mail shows no calendar part. In
/// English, as the rest of the message: it lands in the guests' mailboxes.
fn when(event: &CalendarEvent) -> String {
    use chrono::TimeZone as _;
    let day = |at: i64| {
        chrono::DateTime::from_timestamp(at, 0)
            .map(|time| time.format("%A, %-d %B %Y").to_string())
            .unwrap_or_default()
    };
    if event.all_day {
        let (first, last) = (day(event.start_at), day(event.end_at - super::DAY));
        return if first == last {
            first
        } else {
            format!("{first} – {last}")
        };
    }
    let tz = match event.tzid.parse::<calcard::common::timezone::Tz>() {
        Ok(tz) if !event.tzid.is_empty() => tz,
        _ => calendar::local_tz(),
    };
    let at = |at: i64, format: &str| {
        tz.timestamp_opt(at, 0)
            .single()
            .map(|time| time.naive_local().format(format).to_string())
            .unwrap_or_default()
    };
    const LONG: &str = "%A, %-d %B %Y, %H:%M";
    let start = at(event.start_at, LONG);
    let end = if at(event.start_at, "%F") == at(event.end_at, "%F") {
        at(event.end_at, "%H:%M")
    } else {
        at(event.end_at, LONG)
    };
    let zone = tz.name().map(|name| name.into_owned()).unwrap_or_default();
    format!("{start} – {end} ({zone})")
}

/// Put one message to `guests` in the outbox, due now. Returns its id.
fn queue(
    conn: &Connection,
    event: &CalendarEvent,
    guests: &[Guest],
    kind: Notice,
    ics: String,
) -> Result<String> {
    use base64::Engine as _;
    let Some(Sender::Mail { account, organizer }) = existing_sender(conn, event)? else {
        return Err(anyhow!("this event's guests are not mailed from here"));
    };
    let title = match event.title.trim() {
        "" => "(no title)",
        title => title,
    };
    let (prefix, method) = match kind {
        Notice::Invite => ("Invitation", "REQUEST"),
        Notice::Update | Notice::UpdateDate { .. } => ("Updated invitation", "REQUEST"),
        Notice::Cancel | Notice::CancelDate => ("Cancelled", "CANCEL"),
    };
    let who = match organizer.name.trim() {
        "" => organizer.addr.as_str(),
        name => name,
    };
    let mut body = match kind {
        Notice::Invite => format!("{who} invites you to: {title}\n"),
        Notice::Update => format!("{who} changed this event: {title}\n"),
        Notice::Cancel => format!("{who} cancelled this event: {title}\n"),
        Notice::UpdateDate { .. } => {
            format!("{who} changed one date of this repeating event: {title}\n")
        }
        Notice::CancelDate => {
            format!("{who} cancelled one date of this repeating event: {title}\n")
        }
    };
    body.push_str(&format!("\nWhen: {}\n", when(event)));
    if let Notice::UpdateDate { instead_of } = &kind
        && !instead_of.is_empty()
    {
        body.push_str(&format!("Instead of: {instead_of}\n"));
    }
    if event.recurring {
        body.push_str("This event repeats.\n");
    }
    if !event.location.trim().is_empty() {
        body.push_str(&format!("Where: {}\n", event.location.trim()));
    }
    if !matches!(kind, Notice::Cancel | Notice::CancelDate) && !event.notes.trim().is_empty() {
        body.push_str(&format!("\n{}\n", event.notes.trim()));
    }
    let to = guests
        .iter()
        .map(|guest| match guest.name.as_str() {
            "" => guest.addr.clone(),
            name => format!(
                "\"{}\" <{}>",
                name.replace('\\', "\\\\").replace('"', "\\\""),
                guest.addr
            ),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let subject = format!("{prefix}: {title}");
    let id = uuid::Uuid::new_v4().to_string();
    let payload = json!({
        "id": id,
        "account": account,
        "from": organizer.addr,
        "to": to,
        "subject": subject,
        "body": body,
        "message_id": crate::mail_model::allocate_message_id(&account, false),
        "draft_id": crate::mail_model::allocate_message_id(&account, true),
        "attachments": [{
            "filename": "invite.ics",
            "mime": format!("text/calendar; method={method}; charset=utf-8"),
            "alternative": true,
            "data": base64::engine::general_purpose::STANDARD.encode(ics),
        }],
    });
    conn.execute(
        "INSERT INTO scheduled_mail(id, send_at, account, recipients, subject, payload)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            id,
            store::now_unix(),
            account,
            to,
            subject,
            payload.to_string()
        ],
    )?;
    Ok(id)
}
