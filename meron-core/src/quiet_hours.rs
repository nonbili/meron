//! Quiet hours: daily windows during which new-mail notifications stay off.
//! Mail still syncs and the lists still refresh; only the OS notification is
//! held back. Deciding in the core keeps every client in agreement, the way
//! the per-account mute is resolved onto each `mail.newMessages` event.

use chrono::Timelike;
use serde_json::Value;

/// Settings row holding a list of ranges,
/// `[{"enabled": bool, "start": "HH:MM", "end": "HH:MM"}, ...]`, times in the
/// device's local zone. Each range switches off on its own, so the user can
/// keep one around without it applying. Local to the device: a phone and a
/// desktop are often quiet at different times.
pub const SETTING_KEY: &str = "quiet_hours";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QuietRange {
    /// Minutes after local midnight.
    pub start: u32,
    pub end: u32,
}

impl QuietRange {
    /// Reads one stored range; None when it is switched off or malformed.
    pub fn from_value(value: &Value) -> Option<Self> {
        if value.get("enabled").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        let start = parse_minutes(value.get("start")?.as_str()?)?;
        let end = parse_minutes(value.get("end")?.as_str()?)?;
        Some(Self { start, end })
    }

    /// Whether `minute` (after local midnight) falls in the range. A range
    /// whose start is later than its end runs past midnight (22:00–07:00);
    /// one that starts and ends at the same time is empty.
    pub fn contains(self, minute: u32) -> bool {
        if self.start <= self.end {
            self.start <= minute && minute < self.end
        } else {
            minute >= self.start || minute < self.end
        }
    }
}

/// Minutes after midnight for an exact "HH:MM", the only spelling the settings
/// screens show; anything else is skipped rather than applied unseen.
fn parse_minutes(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return None;
    }
    let digits = [bytes[0], bytes[1], bytes[3], bytes[4]];
    if !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let [h1, h2, m1, m2] = digits.map(|digit| u32::from(digit - b'0'));
    let (hours, minutes) = (h1 * 10 + h2, m1 * 10 + m2);
    (hours < 24 && minutes < 60).then(|| hours * 60 + minutes)
}

/// The ranges that are switched on; malformed entries are skipped.
pub fn enabled_ranges(value: &Value) -> Vec<QuietRange> {
    value
        .as_array()
        .map(|ranges| ranges.iter().filter_map(QuietRange::from_value).collect())
        .unwrap_or_default()
}

/// Whether new mail at `minute` (after local midnight) is held back.
pub fn active_at(conn: &rusqlite::Connection, minute: u32) -> bool {
    let Ok(stored) = crate::store::settings_get(conn, &[SETTING_KEY.to_string()]) else {
        return false;
    };
    stored.get(SETTING_KEY).is_some_and(|value| {
        enabled_ranges(value)
            .iter()
            .any(|range| range.contains(minute))
    })
}

/// Whether new-mail notifications are held back right now.
pub fn active(conn: &rusqlite::Connection) -> bool {
    active_at(conn, local_minute_now())
}

/// Minutes after local midnight now. A `TZ` override wins, as it does for
/// everything else the process prints; without one the device's named zone,
/// which chrono's own lookup misses on Android (its tzdata lives in an APEX)
/// and would read as UTC.
pub(crate) fn local_minute_now() -> u32 {
    let utc = chrono::Utc::now();
    let (hour, minute) = if std::env::var_os("TZ").is_some() {
        let now = utc.with_timezone(&chrono::Local);
        (now.hour(), now.minute())
    } else {
        let now = utc.with_timezone(&crate::calendar::local_tz());
        (now.hour(), now.minute())
    };
    hour * 60 + minute
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn range(start: &str, end: &str) -> QuietRange {
        QuietRange::from_value(&json!({"enabled": true, "start": start, "end": end})).unwrap()
    }

    #[test]
    fn off_or_malformed_ranges_are_skipped() {
        let value = json!([
            {"enabled": false, "start": "22:00", "end": "07:00"},
            {"start": "22:00", "end": "07:00"},
            {"enabled": true, "start": "24:00", "end": "07:00"},
            {"enabled": true, "start": "22:00"},
            {"enabled": true, "start": "7:00", "end": "08:00"},
            {"enabled": true, "start": " 07:00", "end": "08:00"},
            {"enabled": true, "start": "99999999999:00", "end": "08:00"},
            true,
            {"enabled": true, "start": "12:00", "end": "13:00"},
        ]);
        assert_eq!(enabled_ranges(&value), vec![range("12:00", "13:00")]);
        assert!(
            enabled_ranges(&json!({"enabled": true, "start": "22:00", "end": "07:00"})).is_empty()
        );
    }

    #[test]
    fn same_day_range_includes_start_and_excludes_end() {
        let quiet = range("13:00", "14:30");
        assert!(!quiet.contains(12 * 60 + 59));
        assert!(quiet.contains(13 * 60));
        assert!(quiet.contains(14 * 60 + 29));
        assert!(!quiet.contains(14 * 60 + 30));
    }

    #[test]
    fn overnight_range_wraps_past_midnight() {
        let quiet = range("22:00", "07:00");
        assert!(quiet.contains(23 * 60));
        assert!(quiet.contains(0));
        assert!(quiet.contains(6 * 60 + 59));
        assert!(!quiet.contains(7 * 60));
        assert!(!quiet.contains(12 * 60));
        assert!(!quiet.contains(21 * 60 + 59));
    }

    #[test]
    fn equal_start_and_end_is_empty() {
        let quiet = range("08:00", "08:00");
        assert!(!quiet.contains(8 * 60));
        assert!(!quiet.contains(20 * 60));
    }

    #[test]
    fn any_enabled_range_makes_it_quiet() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::store::run_migrations(&conn).unwrap();
        assert!(!active_at(&conn, 23 * 60));
        let ranges = json!([
            {"enabled": true, "start": "22:00", "end": "07:00"},
            {"enabled": true, "start": "12:00", "end": "13:00"},
            {"enabled": false, "start": "15:00", "end": "16:00"},
        ]);
        crate::store::setting_set(&conn, SETTING_KEY, &ranges).unwrap();
        assert!(active_at(&conn, 23 * 60));
        assert!(active_at(&conn, 12 * 60 + 30));
        // Switched off, but kept.
        assert!(!active_at(&conn, 15 * 60 + 30));
        assert!(!active_at(&conn, 9 * 60));
    }
}
