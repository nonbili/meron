//! Things every Meron app shows the same way: the project's links and the
//! colors offered wherever a color is picked. They live in constants.json
//! and reach the apps through the `app.constants` command, so no app keeps a
//! copy of its own.

pub mod oauth_clients;

use serde_json::Value;
use std::sync::OnceLock;

/// The contents of constants.json: `source_url`, `donate` (`id`, `url`) and
/// `colors` (`id`, `hex`). Each app labels an entry by its id.
pub fn constants() -> &'static Value {
    static CONSTANTS: OnceLock<Value> = OnceLock::new();
    CONSTANTS.get_or_init(|| {
        serde_json::from_str(include_str!("constants.json")).expect("constants.json is valid JSON")
    })
}

fn color_presets() -> impl Iterator<Item = &'static str> {
    constants()["colors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|color| color["hex"].as_str())
}

/// Lowercase `#rrggbb`, or None for anything else.
pub fn normalize_hex_color(value: &str) -> Option<String> {
    let value = value.trim();
    let digits = value.strip_prefix('#')?;
    (digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

/// The preset color for something without a color of its own, picked by its
/// id so it stays the same from one session and device to the next and
/// differs from its neighbours'.
pub fn default_color(id: &str) -> &'static str {
    let presets: Vec<_> = color_presets().collect();
    // A Java-style string hash over UTF-16 units, as the apps used to pick it,
    // so calendars keep the colors they had.
    let hash = id.encode_utf16().fold(0i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    });
    presets[(i64::from(hash).unsigned_abs() % presets.len() as u64) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_list_links_and_colors() {
        assert_eq!(
            constants()["source_url"],
            "https://github.com/nonbili/meron"
        );
        assert_eq!(constants()["donate"].as_array().unwrap().len(), 4);
        assert!(color_presets().all(|hex| normalize_hex_color(hex).as_deref() == Some(hex)));
    }

    #[test]
    fn default_colors_match_what_the_apps_picked() {
        assert_eq!(default_color("cal-1"), "#f59e0b");
        assert_eq!(
            default_color("https://dav.example.test/cal/work/"),
            "#ef4444"
        );
        assert_eq!(
            default_color("Ωmega-calendar-identifier-that-is-long-enough-to-overflow"),
            "#14b8a6"
        );
    }

    #[test]
    fn hex_colors_normalize() {
        assert_eq!(normalize_hex_color(" #0082C9 ").as_deref(), Some("#0082c9"));
        assert_eq!(normalize_hex_color("0082c9"), None);
        assert_eq!(normalize_hex_color("#08c"), None);
        assert_eq!(normalize_hex_color(""), None);
    }
}
