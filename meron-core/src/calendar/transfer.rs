//! File-based iCalendar transfer. Each stored object contains one UID and its
//! recurrence overrides, even when the input file contains many series.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Result, anyhow, bail, ensure};
use calcard::icalendar::{
    ICalendar, ICalendarComponentType as Kind, ICalendarEntry, ICalendarParameterName,
    ICalendarParameterValue, ICalendarProperty as Prop, ICalendarStatus, ICalendarValue,
    timezone::TzResolver,
};
use rusqlite::Connection;
use serde::Serialize;

use crate::{
    caldav::ics,
    store::{self, CalendarEvent},
};

use super::{parse_ical, text_of};

pub const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;

/// A published calendar once each event is an object with its own time zones.
const MAX_PUBLISHED_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Default, Serialize)]
pub struct ImportSummary {
    pub imported: usize,
    pub duplicates: usize,
    pub skipped: usize,
}

/// A whole iCalendar file. One cut short, or that is something else (a sign-in
/// page), is refused.
fn parse_file(input: &str) -> Result<ICalendar> {
    let input = input.trim_start_matches('\u{feff}').trim();
    ensure!(
        input
            .lines()
            .next()
            .is_some_and(|line| line.trim().eq_ignore_ascii_case("BEGIN:VCALENDAR"))
            && input
                .lines()
                .last()
                .is_some_and(|line| line.trim().eq_ignore_ascii_case("END:VCALENDAR")),
        "Expected an iCalendar file"
    );
    parse_ical(input).ok_or_else(|| anyhow!("Invalid iCalendar file"))
}

/// The calendar's time zone definitions, by TZID.
fn zones_of(calendar: &ICalendar) -> HashMap<String, u32> {
    calendar.components[0]
        .component_ids
        .iter()
        .map(|&id| (&calendar.components[id as usize], id))
        .filter(|(component, _)| component.component_type == Kind::VTimezone)
        .map(|(component, id)| (text_of(component, Prop::Tzid), id))
        .collect()
}

/// These components as a calendar object of their own, with the time zones
/// they name. `None` when a zone cannot be told.
fn object_of(
    calendar: &ICalendar,
    ids: &[u32],
    zones: &HashMap<String, u32>,
    resolver: &TzResolver<&str>,
) -> Option<String> {
    let mut object = empty_calendar();
    for &id in ids {
        append_component(&mut object, calendar, id);
    }
    let used_zones = object
        .components
        .iter()
        .flat_map(|component| component.entries.iter().filter_map(|entry| entry.tz_id()))
        .collect::<std::collections::BTreeSet<_>>();
    if used_zones.iter().any(|id| resolver.resolve(id).is_none()) {
        return None;
    }
    let zone_ids: Vec<_> = used_zones
        .iter()
        .filter_map(|id| zones.get(*id).copied())
        .collect();
    for id in zone_ids {
        append_component(&mut object, calendar, id);
    }
    Some(object.to_string())
}

/// A calendar published at an address, taken apart.
#[derive(Debug, Default)]
pub(crate) struct Published {
    /// What it calls itself (`X-WR-CALNAME` or `NAME`), or empty.
    pub name: String,
    /// The colour it asks for, as written, or empty.
    pub color: String,
    /// Each event or series as an object of its own, under a key that stays
    /// the same from one reading to the next.
    pub objects: BTreeMap<String, String>,
}

/// Take a published calendar apart. More forgiving than [`import`]: UIDs used
/// twice and changed dates without their series are common in what sites
/// publish, and each such event is kept on its own. So are several calendars
/// in one file, and time zones no one can tell.
pub(crate) fn published(input: &str) -> Result<Published> {
    let mut calendar = parse_file(input)?;
    settle_zones(&mut calendar);
    let mut parser = calcard::Parser::new(input.trim_start_matches('\u{feff}'));
    let _first = parser.entry();
    loop {
        match parser.entry() {
            calcard::Entry::ICalendar(mut next) => {
                settle_zones(&mut next);
                for &id in &next.components[0].component_ids {
                    append_component(&mut calendar, &next, id);
                }
            }
            calcard::Entry::Eof => break,
            _ => {}
        }
    }
    drop_inline_files(&mut calendar);
    let root = &calendar.components[0];
    let property = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| {
                root.entries
                    .iter()
                    .find(|entry| entry.name.as_str().eq_ignore_ascii_case(name))
                    .and_then(|entry| entry.values.first()?.as_text())
                    .map(|text| text.trim().to_string())
                    .filter(|text| !text.is_empty())
            })
            .unwrap_or_default()
    };
    let mut out = Published {
        name: property(&["X-WR-CALNAME", "NAME"]),
        color: property(&["X-APPLE-CALENDAR-COLOR", "COLOR"]),
        ..Default::default()
    };
    let zones = zones_of(&calendar);
    let resolver = calendar.build_tz_resolver();
    let mut groups = BTreeMap::<String, Vec<u32>>::new();
    for &id in &root.component_ids {
        let component = &calendar.components[id as usize];
        if component.component_type == Kind::VEvent {
            groups
                .entry(text_of(component, Prop::Uid))
                .or_default()
                .push(id);
        }
    }
    let mut bytes = 0;
    for (uid, ids) in groups {
        // The same event given twice, as when calendars are joined, is one.
        let mut seen = HashSet::new();
        let several = ids.len() > 1;
        let (overrides, masters): (Vec<u32>, Vec<u32>) = ids
            .into_iter()
            .filter(|&id| {
                !several
                    || object_of(&calendar, &[id], &zones, &resolver)
                        .is_none_or(|object| seen.insert(fingerprint(&object)))
            })
            .partition(|&id| calendar.components[id as usize].is_recurrence_override());
        // Changed dates belong to a series; without one each stands alone, as
        // do several events claiming the UID.
        let series = if uid.is_empty() {
            None
        } else if masters.len() == 1 {
            Some(0)
        } else {
            masters.iter().rposition(|&id| {
                calendar.components[id as usize]
                    .property(&Prop::Rrule)
                    .is_some()
            })
        };
        let mut parts: Vec<Vec<u32>> = masters.into_iter().map(|id| vec![id]).collect();
        match series {
            Some(series) => parts[series].extend(overrides),
            None => parts.extend(overrides.into_iter().map(|id| vec![id])),
        }
        // The earliest event of a UID goes by it alone, so another added
        // later leaves it as it was.
        let own = |part: &[u32]| {
            let first = &calendar.components[part[0] as usize];
            let start = first
                .property(&Prop::Dtstart)
                .and_then(|entry| entry.values.first()?.as_partial_date_time())
                .cloned();
            (first.is_recurrence_override(), start)
        };
        parts.sort_by_cached_key(|part| own(part));
        for (at, part) in parts.into_iter().enumerate() {
            let first = &calendar.components[part[0] as usize];
            if first.status() == Some(&ICalendarStatus::Cancelled) {
                continue;
            }
            let Some(object) = object_of(&calendar, &part, &zones, &resolver) else {
                continue;
            };
            bytes += object.len();
            ensure!(
                bytes <= MAX_PUBLISHED_BYTES,
                "The calendar is too large to subscribe to"
            );
            let mut key = uid.clone();
            if at > 0 || uid.is_empty() || first.is_recurrence_override() {
                key = format!("{uid}#{}", occasion(&object));
                let same = (2..).map(|n| format!("{key}#{n}"));
                key = std::iter::once(key.clone())
                    .chain(same)
                    .find(|key| !out.objects.contains_key(key))
                    .unwrap_or(key);
            }
            out.objects.insert(key, object);
        }
    }
    Ok(out)
}

/// What tells an event from others when its UID does not: when it is and what
/// it is called. Its other details can change without it becoming another.
fn occasion(object: &str) -> String {
    let told: Vec<&str> = object
        .lines()
        .skip_while(|line| *line != "BEGIN:VEVENT")
        .take_while(|line| *line != "END:VEVENT")
        .filter(|line| {
            ["DTSTART", "RECURRENCE-ID", "SUMMARY"]
                .iter()
                .any(|name| line.starts_with(name))
        })
        .collect();
    fingerprint(&told.join("\n"))
}

/// Leave out files carried inside events, which are not shown and can make an
/// event too large to read. Links to files stay.
fn drop_inline_files(calendar: &mut ICalendar) {
    for component in &mut calendar.components {
        component.entries.retain(|entry| {
            entry.name != Prop::Attach
                || !entry.values.iter().any(|value| match value {
                    ICalendarValue::Binary(_) => true,
                    ICalendarValue::Uri(uri) => {
                        !matches!(uri, calcard::icalendar::Uri::Location(_))
                    }
                    _ => false,
                })
        });
    }
}

/// Give times in a zone whose name says nothing a zone that can be told: the
/// one its definition describes, else the calendar's own (`X-WR-TIMEZONE`),
/// else this device's, which is better than not showing them.
fn settle_zones(calendar: &mut ICalendar) {
    let resolver = calendar.build_tz_resolver();
    let own = calendar.components[0]
        .entries
        .iter()
        .find(|entry| entry.name.as_str().eq_ignore_ascii_case("X-WR-TIMEZONE"))
        .and_then(|entry| entry.values.first()?.as_text())
        .map(|name| name.trim().to_string())
        .filter(|name| resolver.resolve(name).is_some());
    let defined = zones_of(calendar);
    let settled: HashMap<String, Option<String>> = calendar
        .components
        .iter()
        .flat_map(|component| component.entries.iter().filter_map(|entry| entry.tz_id()))
        .collect::<HashSet<_>>()
        .into_iter()
        .filter(|name| resolver.resolve(name).is_none())
        .map(|name| {
            let zone = defined
                .get(name)
                .and_then(|&zone| described_zone(calendar, zone))
                .or_else(|| own.clone());
            (name.to_string(), zone)
        })
        .collect();
    drop(resolver);
    for entry in calendar
        .components
        .iter_mut()
        .flat_map(|component| &mut component.entries)
    {
        let Some(zone) = entry.tz_id().and_then(|name| settled.get(name)) else {
            continue;
        };
        entry
            .params
            .retain(|param| param.name != ICalendarParameterName::Tzid || zone.is_some());
        for param in &mut entry.params {
            if let Some(zone) = zone
                && param.name == ICalendarParameterName::Tzid
            {
                param.value = ICalendarParameterValue::Text(zone.clone());
            }
        }
    }
}

/// A known zone keeping the time a VTIMEZONE's latest rules describe: the same
/// offsets, with daylight saving over the same months.
fn described_zone(calendar: &ICalendar, zone: u32) -> Option<String> {
    use chrono::{Datelike as _, Offset as _, TimeZone as _};
    let year = chrono::Utc::now().year();
    // The latest rule of a kind: its offset in seconds, the month it starts in
    // and whether it still comes round each year.
    let latest = |kind: Kind| {
        calendar.components[zone as usize]
            .component_ids
            .iter()
            .map(|&id| &calendar.components[id as usize])
            .filter(|rule| rule.component_type == kind)
            .filter_map(|rule| {
                let time = |prop| rule.property(&prop)?.values.first()?.as_partial_date_time();
                let onset = time(Prop::Dtstart)?;
                let to = time(Prop::Tzoffsetto)?;
                let offset =
                    i32::from(to.tz_hour?) * 3600 + i32::from(to.tz_minute.unwrap_or(0)) * 60;
                let offset = if to.tz_minus { -offset } else { offset };
                let since = onset.year?;
                let recurs =
                    rule.property(&Prop::Rrule)
                        .and_then(|entry| match entry.values.first()? {
                            ICalendarValue::RecurrenceRule(recurs) => Some(recurs),
                            _ => None,
                        });
                // Exchange dates every rule 1 January 1601 and gives the month
                // here only.
                let month = recurs
                    .and_then(|recurs| recurs.bymonth.first())
                    .map_or(onset.month?, |month| month.month());
                // Without a rule the onsets are listed one by one, year by year.
                let last = match recurs {
                    Some(recurs) => recurs
                        .until
                        .as_ref()
                        .map_or(Some(year), |until| until.year.map(i32::from))?,
                    None => {
                        let listed = rule
                            .properties(&Prop::Rdate)
                            .flat_map(|entry| &entry.values)
                            .filter_map(|value| value.as_partial_date_time()?.year);
                        i32::from(listed.max().unwrap_or(since).max(since)) + 1
                    }
                };
                Some((since, u32::from(month), offset, last >= year))
            })
            .max()
            .map(|(_, month, offset, current)| (month, offset, current))
    };
    let standard = latest(Kind::Standard).or_else(|| latest(Kind::Daylight))?;
    let daylight = latest(Kind::Daylight).filter(|daylight| daylight.2 && daylight.1 != standard.1);
    // Offsets on the first of each month, before any change made in it.
    let expected = |month: u32| match daylight {
        Some((from, offset, _)) => {
            let saving = if from < standard.0 {
                from < month && month <= standard.0
            } else {
                month > from || month <= standard.0
            };
            if saving { offset } else { standard.1 }
        }
        None => standard.1,
    };
    let keeps = |tz: &chrono_tz::Tz| {
        (1..=12).all(|month| {
            chrono::NaiveDate::from_ymd_opt(year, month, 1)
                .and_then(|day| day.and_hms_opt(0, 0, 0))
                .and_then(|time| tz.from_local_datetime(&time).earliest())
                .is_some_and(|time| time.offset().fix().local_minus_utc() == expected(month))
        })
    };
    // A fixed offset is best said as one: places on it now may not always
    // have been.
    let fixed = || {
        chrono_tz::TZ_VARIANTS
            .iter()
            .filter(|tz| daylight.is_none() && tz.name().starts_with("Etc/"))
    };
    fixed()
        .chain(chrono_tz::TZ_VARIANTS.iter())
        .find(|tz| keeps(tz))
        .map(|tz| tz.name().to_string())
}

/// A calendar object's content without when it was written out, which many
/// publishers set to the time of the request.
pub(crate) fn fingerprint(object: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for line in object.lines().filter(|line| !line.starts_with("DTSTAMP")) {
        hash.update(line.as_bytes());
        hash.update(b"\n");
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Take out the note that this app mails an event's guests, and how it keeps
/// their answers: a copy of the event in a file, or from one, must not mail
/// them too.
fn forget_sender(calendar: &mut ICalendar) {
    for component in &mut calendar.components {
        component.entries.retain(
            |entry| !matches!(&entry.name, Prop::Other(name) if name == super::events::MAILED_HERE),
        );
        for entry in &mut component.entries {
            entry
                .params
                .retain(|param| !super::events::answers::is_record(param));
        }
    }
}

/// Bring a file's events into the synced calendar `into`, or this device's
/// when empty. Those it already has are left alone. In a synced calendar they
/// go without their guests: the server would mail every one an invitation.
pub fn import(
    conn: &mut Connection,
    input: &str,
    into: &str,
    preview: bool,
) -> Result<ImportSummary> {
    ensure!(input.len() <= MAX_FILE_BYTES, "Calendar file exceeds 8 MiB");
    let mut calendar = parse_file(input)?;
    forget_sender(&mut calendar);
    if !into.is_empty() {
        for component in &mut calendar.components {
            if component.component_type == Kind::VEvent {
                component
                    .entries
                    .retain(|entry| !matches!(entry.name, Prop::Attendee | Prop::Organizer));
            }
        }
    }

    let tx = conn.transaction_with_behavior(if preview {
        rusqlite::TransactionBehavior::Deferred
    } else {
        rusqlite::TransactionBehavior::Immediate
    })?;
    let destination = match into {
        "" => None,
        id => Some(super::events::writable_calendar(&tx, id)?),
    };
    let known: HashSet<_> = store::all_events(&tx)?
        .iter()
        .filter(|event| event.calendar == into)
        .map(event_uid)
        .collect();
    let mut summary = ImportSummary::default();
    let mut groups = BTreeMap::<String, Vec<u32>>::new();
    let zones = zones_of(&calendar);
    for &id in &calendar.components[0].component_ids {
        let component = &calendar.components[id as usize];
        match component.component_type {
            Kind::VEvent => {
                let uid = text_of(component, Prop::Uid);
                if uid.is_empty() {
                    summary.skipped += 1;
                } else {
                    groups.entry(uid).or_default().push(id);
                }
            }
            Kind::VTimezone => {}
            _ => summary.skipped += 1,
        }
    }
    let method = text_of(&calendar.components[0], Prop::Method).to_ascii_uppercase();
    let resolver = calendar.build_tz_resolver();
    let mut stored_bytes = 0;
    for (uid, ids) in groups {
        let mut masters = ids
            .iter()
            .filter(|&&id| !calendar.components[id as usize].is_recurrence_override());
        let master = masters.next().copied();
        let primary = &calendar.components[master.unwrap_or(ids[0]) as usize];
        if !matches!(method.as_str(), "" | "PUBLISH" | "REQUEST")
            || primary.status() == Some(&ICalendarStatus::Cancelled)
            || masters.next().is_some()
            || (master.is_none() && ids.len() > 1)
        {
            summary.skipped += 1;
            continue;
        }
        let held = match &destination {
            Some(calendar) => crate::caldav::has_object(&tx, calendar, &uid)?,
            None => false,
        };
        if held || known.contains(&uid) {
            summary.duplicates += 1;
            continue;
        }

        let Some(mut event) = object_of(&calendar, &ids, &zones, &resolver)
            .and_then(|object| ics::event_from_ics(&object))
        else {
            summary.skipped += 1;
            continue;
        };
        // Shared timezone definitions can make the stored series larger than
        // the original combined calendar.
        stored_bytes += event.ics.len();
        ensure!(
            stored_bytes <= 4 * MAX_FILE_BYTES,
            "Calendar expands beyond the import size limit"
        );
        if !preview {
            event.id = crate::tasks::new_id("event");
            if let Some(calendar) = &destination {
                event.calendar = calendar.id.clone();
                crate::caldav::requeue_restored_event(&tx, calendar, &mut event)?;
            }
            store::save_event(&tx, &event)?;
        }
        summary.imported += 1;
    }
    tx.commit()?;
    Ok(summary)
}

pub fn export(conn: &Connection, event_id: Option<&str>, calendar_id: &str) -> Result<String> {
    let events = if let Some(id) = event_id {
        vec![store::event(conn, id)?.ok_or_else(|| anyhow!("Event no longer exists"))?]
    } else {
        store::all_events(conn)?
            .into_iter()
            .filter(|event| event.calendar == calendar_id)
            .collect()
    };
    if events.is_empty() {
        bail!("This calendar has no events to export");
    }
    let mut output = empty_calendar();
    let mut zone_names = HashMap::<_, String>::new();
    let mut used_names = HashSet::new();
    for event in events {
        let raw = if event.ics.is_empty() {
            ics::new_ics(&event, &event_uid(&event))
        } else {
            event.ics
        };
        let mut source =
            parse_ical(&raw).ok_or_else(|| anyhow!("Unable to export a stored event"))?;
        forget_sender(&mut source);
        let children = source.components[0].component_ids.clone();
        for &id in &children {
            if source.components[id as usize].component_type != Kind::VTimezone {
                continue;
            }
            let name = text_of(&source.components[id as usize], Prop::Tzid);
            if name.is_empty() {
                continue;
            }
            let mut zone = empty_calendar();
            append_component(&mut zone, &source, id);
            let key = (name.clone(), zone.to_string());
            if let Some(existing) = zone_names.get(&key) {
                rename_zone(&mut source, id, &name, existing);
                continue;
            }
            let mut exported_name = name.clone();
            // Independently stored events may have different definitions for
            // the same TZID. Give each definition a distinct name in the file.
            if !used_names.insert(exported_name.clone()) {
                let mut suffix = used_names.len();
                loop {
                    exported_name = format!("Meron/Timezone-{suffix}");
                    if used_names.insert(exported_name.clone()) {
                        break;
                    }
                    suffix += 1;
                }
                rename_zone(&mut source, id, &name, &exported_name);
            }
            append_component(&mut output, &source, id);
            zone_names.insert(key, exported_name);
        }
        for id in children {
            if source.components[id as usize].component_type == Kind::VEvent {
                append_component(&mut output, &source, id);
            }
        }
    }
    Ok(output.to_string())
}

fn event_uid(event: &CalendarEvent) -> String {
    // The local row ID survives edits, undo and backup restores.
    ics::uid_of(&event.ics).unwrap_or_else(|| format!("{}@meron", event.id))
}

fn empty_calendar() -> ICalendar {
    parse_ical("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Meron//Meron//EN\r\nEND:VCALENDAR\r\n")
        .expect("valid calendar template")
}

/// Copy a component and its descendants, remapping the flat tree's indices.
fn append_component(target: &mut ICalendar, source: &ICalendar, root: u32) {
    let mut pending = vec![(0, root)];
    while let Some((parent, index)) = pending.pop() {
        let id = target.components.len() as u32;
        let mut component = source.components[index as usize].clone();
        pending.extend(
            component
                .component_ids
                .drain(..)
                .rev()
                .map(|child| (id as usize, child)),
        );
        target.components[parent].component_ids.push(id);
        target.components.push(component);
    }
}

fn rename_zone(calendar: &mut ICalendar, zone: u32, name: &str, new: &str) {
    if name == new {
        return;
    }
    let component = &mut calendar.components[zone as usize];
    // Keep the IANA association for clients (including Meron) that use it to
    // resolve dates while other clients can use the copied observances.
    if let Ok(tz) = name.parse::<calcard::common::timezone::Tz>() {
        let location = Prop::Other("X-LIC-LOCATION".into());
        component.entries.retain(|entry| entry.name != location);
        component.entries.push(ICalendarEntry {
            name: location,
            params: vec![],
            values: vec![ICalendarValue::Text(
                tz.name()
                    .map_or_else(|| name.to_string(), |name| name.into_owned()),
            )],
        });
    }
    for entry in &mut component.entries {
        if entry.name == Prop::Tzid {
            entry.values = vec![ICalendarValue::Text(new.to_string())];
        }
    }
    for entry in calendar
        .components
        .iter_mut()
        .flat_map(|component| &mut component.entries)
    {
        for param in &mut entry.params {
            if param.name == ICalendarParameterName::Tzid && param.value.as_text() == Some(name) {
                param.value = ICalendarParameterValue::Text(new.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};

    use super::*;
    use crate::calendar::events::{CUSTOM_REPEAT, EventInput, events_payload, update_event};

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        conn
    }

    fn at(value: &str) -> i64 {
        value.parse::<DateTime<Utc>>().unwrap().timestamp()
    }

    const CALENDAR: &str = "BEGIN:VCALENDAR\r
VERSION:2.0\r
PRODID:-//Fictional Calendar//EN\r
METHOD:REQUEST\r
BEGIN:VTIMEZONE\r
TZID:Europe/Berlin\r
BEGIN:STANDARD\r
DTSTART:19701025T030000\r
TZOFFSETFROM:+0200\r
TZOFFSETTO:+0100\r
RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r
END:STANDARD\r
BEGIN:DAYLIGHT\r
DTSTART:19700329T020000\r
TZOFFSETFROM:+0100\r
TZOFFSETTO:+0200\r
RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r
END:DAYLIGHT\r
END:VTIMEZONE\r
BEGIN:VEVENT\r
UID:weekly@example.test\r
DTSTAMP:20260301T000000Z\r
DTSTART;TZID=Europe/Berlin:20260323T090000\r
DTEND;TZID=Europe/Berlin:20260323T100000\r
RRULE:FREQ=WEEKLY;COUNT=4\r
EXDATE;TZID=Europe/Berlin:20260406T090000\r
SUMMARY:Studio review\r
ORGANIZER:mailto:organizer@example.test\r
ATTENDEE:mailto:guest@example.test\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:festival@example.test\r
DTSTAMP:20260301T000000Z\r
DTSTART;VALUE=DATE:20260325\r
DTEND;VALUE=DATE:20260327\r
SUMMARY:Festival\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:weekly@example.test\r
DTSTAMP:20260301T000000Z\r
RECURRENCE-ID;TZID=Europe/Berlin:20260413T090000\r
DTSTART;TZID=Europe/Berlin:20260413T110000\r
DTEND;TZID=Europe/Berlin:20260413T120000\r
SUMMARY:Moved review\r
END:VEVENT\r
BEGIN:VTODO\r
UID:todo@example.test\r
SUMMARY:Pick up supplies\r
END:VTODO\r
END:VCALENDAR\r
";

    #[test]
    fn previews_imports_edits_and_round_trips_a_calendar() {
        let mut conn = db();
        let preview = import(&mut conn, CALENDAR, "", true).unwrap();
        assert_eq!((preview.imported, preview.skipped), (2, 1));
        assert!(store::all_events(&conn).unwrap().is_empty());

        assert_eq!(import(&mut conn, CALENDAR, "", false).unwrap().imported, 2);
        let again = import(&mut conn, CALENDAR, "", false).unwrap();
        assert_eq!((again.imported, again.duplicates, again.skipped), (0, 2, 1));

        let stored = store::all_events(&conn).unwrap();
        let series = &stored[0];
        // Its skipped and moved dates stay beside a rule the editor can say.
        assert!(series.recurring && !series.rrule.is_empty());
        assert!(series.invite_uid.is_empty() && series.response.is_empty());
        assert!(series.calendar.is_empty());
        update_event(
            &conn,
            &series.id,
            &EventInput {
                title: "Weekly review".into(),
                start: series.start_at,
                end: series.end_at,
                repeat: series.rrule.clone(),
                ..Default::default()
            },
        )
        .unwrap();

        let single = export(&conn, Some(&series.id), "").unwrap();
        assert_eq!(single.matches("BEGIN:VEVENT").count(), 2);
        assert!(single.contains("RECURRENCE-ID") && single.contains("EXDATE"));
        assert!(!single.contains("METHOD") && !single.contains("Festival"));
        assert!(single.contains("ORGANIZER:mailto:organizer@example.test"));
        let full = export(&conn, None, "").unwrap();
        assert_eq!(full.matches("BEGIN:VCALENDAR").count(), 1);
        assert_eq!(full.matches("BEGIN:VEVENT").count(), 3);
        assert_eq!(full.matches("BEGIN:VTIMEZONE").count(), 1);

        let mut restored = db();
        assert_eq!(import(&mut restored, &full, "", false).unwrap().imported, 2);
        let result = events_payload(
            &restored,
            at("2026-03-22T00:00:00Z"),
            at("2026-04-15T00:00:00Z"),
            false,
        )
        .unwrap();
        let occurrences = result["events"].as_array().unwrap();
        let entries: Vec<_> = occurrences
            .iter()
            .map(|item| {
                (
                    item["title"].as_str().unwrap(),
                    item["start"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            entries,
            [
                ("Weekly review", at("2026-03-23T08:00:00Z")),
                ("Festival", at("2026-03-25T00:00:00Z")),
                ("Weekly review", at("2026-03-30T07:00:00Z")),
                ("Moved review", at("2026-04-13T09:00:00Z")),
            ]
        );
        assert_eq!(occurrences[1]["all_day"], true);
        assert_eq!(occurrences[1]["end"], at("2026-03-27T00:00:00Z"));
    }

    #[test]
    fn imports_into_a_synced_calendar_without_inviting_anyone() {
        let mut conn = db();
        let calendar = crate::caldav::store::reconcile_calendars(
            &conn,
            "dav-1",
            &[crate::caldav::Calendar {
                url: "https://dav.example.com/cal/".into(),
                name: "Work".into(),
                ..Default::default()
            }],
        )
        .unwrap()
        .remove(0);
        let file = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:plan@example.test\r\nDTSTART:20260310T090000Z\r\nDTEND:20260310T100000Z\r\nSUMMARY:Plan\r\nORGANIZER:mailto:sam@example.test\r\nATTENDEE:mailto:alex@example.test\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        // One on this device is no duplicate there.
        assert_eq!(import(&mut conn, file, "", false).unwrap().imported, 1);
        assert_eq!(
            import(&mut conn, file, &calendar.id, true)
                .unwrap()
                .imported,
            1
        );
        assert_eq!(
            import(&mut conn, file, &calendar.id, false)
                .unwrap()
                .imported,
            1
        );
        assert_eq!(
            import(&mut conn, file, &calendar.id, false)
                .unwrap()
                .duplicates,
            1
        );

        let pending = crate::caldav::store::pending(&conn, &calendar.id).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].state, crate::caldav::store::CREATED);
        let event = store::event(&conn, &pending[0].local_id).unwrap().unwrap();
        assert_eq!(event.calendar, calendar.id);
        assert!(event.ics.contains("UID:plan@example.test"));
        assert!(!event.ics.contains("ORGANIZER") && !event.ics.contains("ATTENDEE"));

        conn.execute("UPDATE dav_calendars SET read_only = 1", [])
            .unwrap();
        assert!(import(&mut conn, file, &calendar.id, true).is_err());
    }

    #[test]
    fn gives_native_events_stable_uids_and_skips_them_on_reimport() {
        let mut conn = db();
        let mut event = CalendarEvent {
            id: "event-native".into(),
            title: "Sketch; \u{1f3a8}, revise".into(),
            start_at: at("2026-03-23T08:00:00Z"),
            end_at: at("2026-03-23T09:00:00Z"),
            ..Default::default()
        };
        store::save_event(&conn, &event).unwrap();
        let first = export(&conn, Some(&event.id), "").unwrap();
        assert_eq!(ics::event_from_ics(&first).unwrap().title, event.title);
        event.title = "Sketch again".into();
        store::save_event(&conn, &event).unwrap();
        let second = export(&conn, Some(&event.id), "").unwrap();
        assert_eq!(ics::uid_of(&first), ics::uid_of(&second));
        assert_eq!(import(&mut conn, &first, "", false).unwrap().duplicates, 1);
        assert_eq!(store::all_events(&conn).unwrap()[0].title, event.title);
    }

    #[test]
    fn ignores_scheduling_cancellations_and_unrecognized_timezones() {
        let mut conn = db();
        let cancelled = CALENDAR.replace("METHOD:REQUEST", "METHOD:CANCEL");
        assert_eq!(import(&mut conn, &cancelled, "", false).unwrap().skipped, 3);
        let unknown = CALENDAR.replace("Europe/Berlin", "Fictional/Timezone");
        let summary = import(&mut conn, &unknown, "", false).unwrap();
        assert_eq!((summary.imported, summary.skipped), (1, 2));
    }

    #[test]
    fn shows_an_early_override_and_rdate_without_moving_the_series_start() {
        let file = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:series\r\n\
            DTSTART:20260406T090000Z\r\nDTEND:20260406T100000Z\r\nRRULE:FREQ=WEEKLY;COUNT=3\r\n\
            RDATE;VALUE=PERIOD:20260329T090000Z/PT1H\r\nSUMMARY:Review\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:series\r\nRECURRENCE-ID:20260406T090000Z\r\n\
            DTSTART:20260330T090000Z\r\nDTEND:20260330T100000Z\r\n\
            SUMMARY:Moved review\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let mut conn = db();
        assert_eq!(import(&mut conn, file, "", false).unwrap().imported, 1);
        let series = &store::all_events(&conn).unwrap()[0];
        assert_eq!(series.start_at, at("2026-04-06T09:00:00Z"));
        update_event(
            &conn,
            &series.id,
            &EventInput {
                title: "Renamed review".into(),
                start: series.start_at,
                end: series.end_at,
                repeat: CUSTOM_REPEAT.into(),
                ..Default::default()
            },
        )
        .unwrap();
        let march = events_payload(
            &conn,
            at("2026-03-01T00:00:00Z"),
            at("2026-04-01T00:00:00Z"),
            false,
        )
        .unwrap();
        let occurrences = march["events"].as_array().unwrap();
        assert_eq!(occurrences.len(), 2);
        assert_eq!(occurrences[0]["start"], at("2026-03-29T09:00:00Z"));
        assert_eq!(occurrences[1]["start"], at("2026-03-30T09:00:00Z"));
        assert_eq!(occurrences[1]["title"], "Moved review");
        assert_eq!(occurrences[1]["series_date"], "2026-04-06");
    }

    #[test]
    fn expands_this_and_future_overrides_without_rewriting_file_revisions() {
        let file = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:series\r\n\
            SEQUENCE:0\r\nDTSTART:20261008T170000Z\r\nDTEND:20261008T180000Z\r\n\
            RRULE:FREQ=DAILY;COUNT=3\r\nSUMMARY:Review\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:series\r\n\
            RECURRENCE-ID;RANGE=THISANDFUTURE:20261009T170000Z\r\nSEQUENCE:1\r\n\
            DTSTART:20261009T190000Z\r\nDTEND:20261009T200000Z\r\nSUMMARY:Review\r\n\
            END:VEVENT\r\nEND:VCALENDAR\r\n";
        let mut conn = db();
        assert_eq!(import(&mut conn, file, "", false).unwrap().imported, 1);
        let result = events_payload(
            &conn,
            at("2026-10-08T00:00:00Z"),
            at("2026-10-11T00:00:00Z"),
            false,
        )
        .unwrap();
        let occurrences = result["events"].as_array().unwrap();
        assert_eq!(occurrences.len(), 3);
        assert_eq!(occurrences[0]["start"], at("2026-10-08T17:00:00Z"));
        assert_eq!(occurrences[1]["start"], at("2026-10-09T19:00:00Z"));
        assert_eq!(occurrences[2]["start"], at("2026-10-10T19:00:00Z"));
        let output = export(&conn, None, "").unwrap();
        assert!(output.contains("SEQUENCE:0") && output.contains("SEQUENCE:1"));
    }

    #[test]
    fn an_aliased_timezone_keeps_the_last_day_of_a_series() {
        let conn = db();
        for (id, start, rule) in [
            ("weekly", "2026-03-23T08:00:00Z", "weekly"),
            ("daily", "2028-06-25T21:00:00Z", "FREQ=DAILY;UNTIL=20280630"),
        ] {
            let start_at = at(start);
            store::save_event(
                &conn,
                &CalendarEvent {
                    id: id.into(),
                    title: id.into(),
                    start_at,
                    end_at: start_at + 3600,
                    recurring: true,
                    rrule: rule.into(),
                    tzid: "Europe/Berlin".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }

        let output = export(&conn, None, "").unwrap();
        assert!(output.contains("DTSTART;TZID=Meron/Timezone-"));
        let mut restored = db();
        assert_eq!(
            import(&mut restored, &output, "", false).unwrap().imported,
            2
        );
        let result = events_payload(
            &restored,
            at("2028-06-25T00:00:00Z"),
            at("2028-07-02T00:00:00Z"),
            false,
        )
        .unwrap();
        let starts: Vec<_> = result["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["title"] == "daily")
            .map(|item| item["start"].as_i64().unwrap())
            .collect();
        assert_eq!(starts.len(), 6);
        assert_eq!(starts[5], at("2028-06-30T21:00:00Z"));
    }

    #[test]
    fn exports_different_definitions_for_the_same_timezone() {
        let conn = db();
        for (id, date) in [
            ("first", "2026-03-23T08:00:00Z"),
            ("second", "2028-03-23T08:00:00Z"),
        ] {
            let start_at = at(date);
            store::save_event(
                &conn,
                &CalendarEvent {
                    id: id.into(),
                    title: id.into(),
                    start_at,
                    end_at: start_at + 3600,
                    recurring: true,
                    rrule: "weekly".into(),
                    tzid: "Europe/Berlin".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let output = export(&conn, None, "").unwrap();
        assert_eq!(output.matches("BEGIN:VTIMEZONE").count(), 2);
        let mut restored = db();
        assert_eq!(
            import(&mut restored, &output, "", false).unwrap().imported,
            2
        );
        let saved = store::all_events(&restored).unwrap();
        assert_eq!(saved[0].start_at, at("2026-03-23T08:00:00Z"));
        let second = &saved[1];
        assert_eq!(second.start_at, at("2028-03-23T08:00:00Z"));
        assert_eq!(second.tzid, "Europe/Berlin");
        assert_eq!(second.rrule, "weekly");

        update_event(
            &restored,
            &second.id,
            &EventInput {
                title: second.title.clone(),
                start: second.start_at + 3600,
                end: second.end_at + 3600,
                repeat: second.rrule.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        let result = events_payload(
            &restored,
            at("2028-03-30T00:00:00Z"),
            at("2028-03-31T00:00:00Z"),
            false,
        )
        .unwrap();
        let occurrence = result["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == second.id)
            .unwrap();
        assert_eq!(occurrence["start"], at("2028-03-30T08:00:00Z"));
    }
}
