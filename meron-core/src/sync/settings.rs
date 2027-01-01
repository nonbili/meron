//! Settings labels for record selection. Capture records all settings writes.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettingLabel {
    Synced,
    Appearance,
    Local,
}

const SYNCED_SETTINGS: &[&str] = &[
    "auto_add_invites",
    "calendar_enabled",
    "compose_format",
    "custom_views",
    "default_reply",
    "detect_one_time_codes",
    "encrypt_when_possible",
    "forwarding_device",
    "kanban_boards",
    "language",
    "mark_as_read_after",
    "mobile.app.app_language_v1",
    "mobile.app.calendar_enabled_v1",
    "mobile.app.mail_translation_target_v1",
    "mobile.app.mark_as_read_after_v1",
    "mobile.app.quote_replies_v1",
    "mobile.app.swipe_end_to_start_v1",
    "mobile.app.swipe_message_to_reply_v1",
    "mobile.app.swipe_start_to_end_v1",
    "mobile.app.tasks_enabled_v1",
    "mobile.kanban.kanban_boards_v1",
    "openpgp_key_sources",
    "pinned_contacts",
    "quote_replies",
    "reminder_all_day_days",
    "reminder_lead_minutes",
    "remote_image_senders",
    "rules",
    "signature",
    "tasks_enabled",
    "translation_target",
];

const APPEARANCE_SETTINGS: &[&str] = &[
    "auto_fit_messages",
    "calendar_week_numbers",
    "chat_full_messages",
    "chat_scroll_long_messages",
    "conversation_footer",
    "conversation_footer_actions",
    "conversation_layout",
    "conversation_toolbar",
    "custom_themes",
    "dark_message_bodies",
    "dark_theme_id",
    "date_format",
    "first_day_of_week",
    "font_family",
    "font_scale",
    "light_theme_id",
    "message_font_family",
    "message_font_scale",
    "mobile.app.app_font_scale_v1",
    "mobile.app.appearance_mode_v1",
    "mobile.app.auto_fit_messages_v1",
    "mobile.app.calendar_week_numbers_v1",
    "mobile.app.chat_full_messages_v1",
    "mobile.app.chat_scroll_long_messages_v1",
    "mobile.app.conversation_footer_v1",
    "mobile.app.conversation_layout_v1",
    "mobile.app.conversation_toolbar_v1",
    "mobile.app.custom_themes_v1",
    "mobile.app.dark_mail_bodies_v1",
    "mobile.app.dark_theme_v1",
    "mobile.app.light_theme_v1",
    "mobile.app.message_font_scale_v1",
    "mobile.app.scroll_long_html_messages_v1",
    "mobile.app.show_sender_images_v1",
    "mobile.app.show_thread_avatars_v1",
    "mobile.app.theme_follow_system_v1",
    "mobile.app.thread_preview_line_v1",
    "show_real_avatars",
    "show_thread_avatars",
    "theme_follow_system",
    "theme_id",
    "thread_preview_line",
    "time_format",
];

const LOCAL_SETTINGS: &[&str] = &[
    "auto_update_check",
    "close_to_tray",
    "contacts_book",
    "contacts_sort",
    "conversation_tabs",
    // A calendar's id is this device's own.
    "default_calendar",
    "dismissed_update_version",
    "hidden_sidenav_accounts",
    "sidenav_account_order",
    "invite_calendar",
    "kanban_column_width",
    "kanban_lock_scroll",
    "kanban_minimized_columns",
    "kanban_pane_width",
    // Another device may have no synced calendar to use instead.
    "local_calendar_enabled",
    "mobile.app.background_sync_enabled_v1",
    "mobile.app.hidden_calendars_v1",
    "mobile.app.hidden_navigation_accounts_v1",
    "mobile.app.kanban_column_width_v1",
    "mobile.app.last_calendar_v1",
    "mobile.app.live_mail_push_v1",
    "mobile.app.mail_search_scope_v1",
    // Meronpan may be installed on only some devices.
    "mobile.app.mail_translation_engine_v1",
    "mobile.app.notification_actions_v1",
    "mobile.app.notification_banner_dismissed_v1",
    "mobile.app.poll_interval_minutes_v1",
    "mobile.app.pull_up_to_close_v1",
    "mobile.app.send_shortcut_v1",
    "mobile.app.show_unified_inbox_v1",
    "mobile.app.show_unread_badges_v1",
    "mobile.app.startup_target_v1",
    "mobile.app.suggest_contacts_from_v1",
    // The system grants contacts access per device.
    "mobile.app.suggest_device_contacts_v1",
    "mobile.kanban.active_kanban_board_id_v1",
    "mobile.kanban.kanban_search_folder_scope_v1",
    "openpgp_refetch_encrypted_cached_without_openpgp",
    "openpgp_reparse_key_attachments",
    "openpgp_reparse_signer_mismatches",
    // Network environments differ between devices.
    "proxy",
    // Phone and desktop are often quiet at different times.
    "quiet_hours",
    "send_shortcut",
    "session_account",
    "session_attachments_only",
    "session_calendar_hidden",
    "session_calendar_last",
    "session_calendar_panel",
    "session_calendar_view",
    "session_filter_mode",
    "session_folder",
    "session_kanban_attachments_only",
    "session_kanban_board",
    "session_kanban_column_attachments_only",
    "session_kanban_column_filters",
    "session_kanban_filter",
    "session_kanban_pane_column",
    "session_kanban_pane_thread",
    "session_kanban_search_folder_scope",
    "session_search_scope",
    "session_task_list",
    "session_tasks_panel",
    "shortcut_overrides",
    "show_all_chats_in_sidenav",
    "show_calendar_in_sidenav",
    "show_taskbar_unread_badge",
    "show_unified_inbox_in_sidenav",
    "show_unread_account_badge",
    "spell_check",
    "suggest_contacts_from",
    "sync_scope",
    "thread_list_width",
    "translation_backend",
    "translation_opted_in_backends",
    "update_channel",
];

const SYNCED_PREFIXES: &[&str] = &["contact_note:", crate::store::MUTED_THREAD_PREFIX];

/// Unknown settings are device-local.
pub fn setting_label(key: &str) -> SettingLabel {
    explicit_setting_label(key).unwrap_or(SettingLabel::Local)
}

pub(super) fn explicit_setting_label(key: &str) -> Option<SettingLabel> {
    [
        (SYNCED_SETTINGS, SettingLabel::Synced),
        (APPEARANCE_SETTINGS, SettingLabel::Appearance),
        (LOCAL_SETTINGS, SettingLabel::Local),
    ]
    .into_iter()
    .find_map(|(keys, label)| keys.contains(&key).then_some(label))
    .or_else(|| {
        SYNCED_PREFIXES
            .iter()
            .any(|prefix| key.starts_with(prefix))
            .then_some(SettingLabel::Synced)
    })
}

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Desktop,
    Mobile,
}

#[derive(Clone, Copy)]
enum Format {
    Same,
    JsonString,
    Toolbar,
    Language,
    Themes,
}

use Format::*;

const PAIRS: &[(&str, &str, Format)] = &[
    ("tasks_enabled", "mobile.app.tasks_enabled_v1", Same),
    ("calendar_enabled", "mobile.app.calendar_enabled_v1", Same),
    (
        "calendar_week_numbers",
        "mobile.app.calendar_week_numbers_v1",
        Same,
    ),
    (
        "mark_as_read_after",
        "mobile.app.mark_as_read_after_v1",
        Same,
    ),
    ("quote_replies", "mobile.app.quote_replies_v1", Same),
    ("language", "mobile.app.app_language_v1", Language),
    (
        "kanban_boards",
        "mobile.kanban.kanban_boards_v1",
        JsonString,
    ),
    ("theme_id", "mobile.app.appearance_mode_v1", Same),
    ("light_theme_id", "mobile.app.light_theme_v1", Same),
    ("dark_theme_id", "mobile.app.dark_theme_v1", Same),
    (
        "theme_follow_system",
        "mobile.app.theme_follow_system_v1",
        Same,
    ),
    ("custom_themes", "mobile.app.custom_themes_v1", Themes),
    (
        "message_font_scale",
        "mobile.app.message_font_scale_v1",
        Same,
    ),
    (
        "conversation_layout",
        "mobile.app.conversation_layout_v1",
        Same,
    ),
    (
        "conversation_footer",
        "mobile.app.conversation_footer_v1",
        Same,
    ),
    (
        "conversation_toolbar",
        "mobile.app.conversation_toolbar_v1",
        Toolbar,
    ),
    (
        "chat_full_messages",
        "mobile.app.chat_full_messages_v1",
        Same,
    ),
    (
        "chat_scroll_long_messages",
        "mobile.app.chat_scroll_long_messages_v1",
        Same,
    ),
    ("auto_fit_messages", "mobile.app.auto_fit_messages_v1", Same),
    (
        "dark_message_bodies",
        "mobile.app.dark_mail_bodies_v1",
        Same,
    ),
    (
        "show_real_avatars",
        "mobile.app.show_sender_images_v1",
        Same,
    ),
    (
        "show_thread_avatars",
        "mobile.app.show_thread_avatars_v1",
        Same,
    ),
    (
        "thread_preview_line",
        "mobile.app.thread_preview_line_v1",
        Same,
    ),
];

/// The row for the same setting in the other app's spelling, `value`
/// converted to it, where `key` is one half of a desktop and mobile pair: a
/// store both apps read (a server's) keeps the two in step.
///
/// A list of boards or themes must be one, and each item keeps the fields
/// only the other app has (desktop's unread badge on a board, say) from
/// `existing`, the other app's row as it is, by the item's id.
pub fn paired_setting(
    key: &str,
    value: Value,
    existing: Option<&Value>,
) -> Option<(&'static str, Value)> {
    let &(desktop, mobile, format) = PAIRS.iter().find(|(d, m, _)| key == *d || key == *m)?;
    let (from, to) = if key == desktop {
        (Platform::Desktop, Platform::Mobile)
    } else {
        (Platform::Mobile, Platform::Desktop)
    };
    let items = list_len(&value);
    let (_, wire) = encode(from, key, value)?;
    if matches!(format, JsonString | Themes) {
        // A list of boards or themes, each one whole: none dropped on the way.
        let mut ids = std::collections::HashSet::new();
        let whole = wire.as_array()?.iter().all(|item| {
            item["id"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && ids.insert(id))
        });
        if !whole || list_len(&wire) != items {
            return None;
        }
    }
    let (_, mut value) = decode(to, desktop, wire)?;
    if matches!(format, JsonString | Themes) && list_len(&value) != items {
        return None;
    }
    match (format, existing) {
        (JsonString, Some(existing)) => value = keep_fields(value, existing, from)?,
        // With none stored, the other app shows its default: its own
        // actions there stay pinned too.
        (Toolbar, existing) => {
            let default = default_toolbar(to);
            value = keep_actions(value, existing.unwrap_or(&default), from)?;
        }
        _ => {}
    }
    Some((if key == desktop { mobile } else { desktop }, value))
}

/// How many items a list holds, or one held as a JSON string (mobile's).
fn list_len(value: &Value) -> Option<usize> {
    match value {
        Value::Array(items) => Some(items.len()),
        Value::String(raw) if raw.is_empty() => Some(0),
        Value::String(raw) => serde_json::from_str::<Value>(raw)
            .ok()?
            .as_array()
            .map(Vec::len),
        _ => None,
    }
}

/// The conversation toolbar actions each app offers.
fn toolbar_actions(platform: Platform) -> &'static [&'static str] {
    match platform {
        Platform::Desktop => &[
            "archive",
            "spam",
            "delete",
            "unread",
            "tasks",
            "star",
            "print",
            "saveEml",
            "openInNewWindow",
            "mute",
        ],
        Platform::Mobile => &[
            "archive", "spam", "delete", "tags", "tasks", "star", "search", "moveTo", "copyTo",
            "print", "mute",
        ],
    }
}

/// The toolbar each app shows while none is stored, in its own spelling.
fn default_toolbar(platform: Platform) -> Value {
    match platform {
        Platform::Desktop => json!(["archive", "delete", "tasks", "star"]),
        Platform::Mobile => json!("tags,tasks,star"),
    }
}

/// `actions`, as pinned from `writer` and converted for the other app (a
/// list, or for mobile one comma-separated string), followed by the ones
/// `existing` pins that `writer` doesn't offer, which it can't have unpinned.
fn keep_actions(actions: Value, existing: &Value, writer: Platform) -> Option<Value> {
    let ids = |value: &Value| -> Vec<String> {
        match value {
            Value::String(raw) => raw
                .split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(String::from)
                .collect(),
            Value::Array(items) => items
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect(),
            _ => Vec::new(),
        }
    };
    let offers = toolbar_actions(writer);
    let mut pinned = ids(&actions);
    for id in ids(existing) {
        if !offers.contains(&id.as_str()) && !pinned.contains(&id) {
            pinned.push(id);
        }
    }
    Some(match actions {
        Value::String(_) => json!(pinned.join(",")),
        _ => json!(pinned),
    })
}

/// The board fields each app holds: the others, another app's, a write
/// from it leaves as they were. One it holds and leaves out is cleared.
fn board_fields(platform: Platform) -> &'static [&'static str] {
    const MOBILE: &[&str] = &["id", "name", "columns", "avatarUrl", "wallpaper"];
    const DESKTOP: &[&str] = &[
        "id",
        "name",
        "columns",
        "avatarUrl",
        "wallpaper",
        "showUnreadBadge",
    ];
    match platform {
        Platform::Desktop => DESKTOP,
        Platform::Mobile => MOBILE,
    }
}

/// `items`, as written from `writer` and converted for the other app (a
/// list, or for mobile the list as a JSON string), each taking the fields
/// `writer` doesn't hold from the item of `existing` with its id.
fn keep_fields(items: Value, existing: &Value, writer: Platform) -> Option<Value> {
    let as_string = writer == Platform::Desktop;
    let holds = board_fields(writer);
    let parse = |value: &Value| match value {
        Value::String(raw) => serde_json::from_str::<Value>(raw).ok(),
        other => Some(other.clone()),
    };
    let mut items = parse(&items)?;
    let existing = parse(existing).unwrap_or(Value::Null);
    let by_id: std::collections::HashMap<&str, &serde_json::Map<String, Value>> = existing
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| Some((item["id"].as_str()?, item.as_object()?)))
        .collect();
    for item in items.as_array_mut()? {
        let Some(item) = item.as_object_mut() else {
            continue;
        };
        let Some(old) = item
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| by_id.get(id))
        else {
            continue;
        };
        for (field, value) in old.iter() {
            if !holds.contains(&field.as_str()) {
                item.entry(field.clone()).or_insert_with(|| value.clone());
            }
        }
    }
    Some(if as_string {
        json!(items.to_string())
    } else {
        items
    })
}

/// For every desktop and mobile pair with one half stored and not the
/// other, store the other, converted: a store both apps read (a server's)
/// then answers both alike, to them and to the core's own checks (whether
/// Tasks syncs, say), whichever app set it before the two were paired.
/// Only the pairs with a half in `keys`, where given.
pub fn fill_paired_settings(
    conn: &rusqlite::Connection,
    keys: Option<&[String]>,
) -> anyhow::Result<()> {
    let asked = |key: &str| keys.is_none_or(|keys| keys.iter().any(|k| k == key));
    for &(desktop, mobile, _) in PAIRS {
        if !asked(desktop) && !asked(mobile) {
            continue;
        }
        let found = crate::store::settings_get(conn, &[desktop.to_string(), mobile.to_string()])?;
        let (from, to) = match (found.get(desktop), found.get(mobile)) {
            (Some(_), None) => (desktop, mobile),
            (None, Some(_)) => (mobile, desktop),
            _ => continue,
        };
        if let Some((_, value)) = paired_setting(from, found[from].clone(), None) {
            crate::store::setting_set(conn, to, &value)?;
        }
    }
    Ok(())
}

/// The other half of the desktop and mobile pair `key` is one half of.
pub fn paired_key(key: &str) -> Option<&'static str> {
    PAIRS.iter().find_map(|&(desktop, mobile, _)| {
        (key == desktop)
            .then_some(mobile)
            .or((key == mobile).then_some(desktop))
    })
}

/// Settings whose value names accounts, which each device may know by another id.
pub(super) fn names_accounts(id: &str) -> bool {
    matches!(id, "kanban_boards" | "custom_views")
}

fn shared(key: &str) -> bool {
    matches!(
        key,
        "auto_add_invites"
            | "custom_views"
            | "detect_one_time_codes"
            | "forwarding_device"
            | "openpgp_key_sources"
            | "pinned_contacts"
            | "reminder_all_day_days"
            | "reminder_lead_minutes"
            | "remote_image_senders"
            | "signature"
    ) || SYNCED_PREFIXES.iter().any(|prefix| key.starts_with(prefix))
}

fn mobile_only(key: &str) -> bool {
    key.starts_with("mobile.")
}

/// The canonical key is the desktop spelling for a mapped pair.
pub(super) fn encode(platform: Platform, key: &str, value: Value) -> Option<(&str, Value)> {
    if setting_label(key) == SettingLabel::Local || key == "rules" {
        return None;
    }
    if let Some(&(desktop, mobile, format)) = PAIRS.iter().find(|(d, m, _)| key == *d || key == *m)
    {
        return match (platform, key) {
            (Platform::Desktop, _) if key == desktop => {
                Some((desktop, to_wire(format, value, false)?))
            }
            (Platform::Mobile, _) if key == mobile => {
                Some((desktop, to_wire(format, value, true)?))
            }
            _ => None,
        };
    }
    local_key(platform, key).map(|key| (key, value))
}

pub(super) fn local_key(platform: Platform, id: &str) -> Option<&str> {
    if setting_label(id) == SettingLabel::Local || id == "rules" {
        return None;
    }
    if let Some(&(desktop, mobile, _)) = PAIRS.iter().find(|(d, _, _)| id == *d) {
        return Some(if platform == Platform::Desktop {
            desktop
        } else {
            mobile
        });
    }
    if PAIRS.iter().any(|(_, mobile, _)| id == *mobile) {
        return None;
    }
    (shared(id) || mobile_only(id) == (platform == Platform::Mobile)).then_some(id)
}

pub(super) fn decode(platform: Platform, id: &str, value: Value) -> Option<(&str, Value)> {
    let key = local_key(platform, id)?;
    let format = PAIRS
        .iter()
        .find(|(d, _, _)| *d == id)
        .map_or(Same, |p| p.2);
    let value = match (platform, format) {
        (Platform::Mobile, JsonString | Themes) => json!(value.to_string()),
        (Platform::Mobile, Toolbar) => json!(
            value
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(",")
        ),
        (Platform::Mobile, Language) => json!(value.as_str().unwrap_or_default()),
        (Platform::Desktop, Language) => match value.as_str() {
            Some("zh-Hans") => json!("zh_Hans"),
            Some("zh-Hant") => json!("zh_Hant"),
            _ => value,
        },
        (Platform::Desktop, Themes) => themes(value, false)?,
        _ => value,
    };
    Some((key, value))
}

fn to_wire(format: Format, value: Value, mobile: bool) -> Option<Value> {
    Some(match (mobile, format) {
        (true, JsonString | Themes) => {
            let raw = value.as_str()?;
            if raw.is_empty() {
                json!([])
            } else {
                serde_json::from_str(raw).ok()?
            }
        }
        (true, Toolbar) => json!(
            value
                .as_str()?
                .split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .collect::<Vec<_>>()
        ),
        (_, Language) => match value.as_str() {
            Some("zh_Hans") => json!("zh-Hans"),
            Some("zh_Hant") => json!("zh-Hant"),
            Some("") => Value::Null,
            _ => value,
        },
        (false, Themes) => themes(value, true)?,
        _ => value,
    })
}

fn themes(value: Value, to_wire: bool) -> Option<Value> {
    const FIELDS: [&str; 6] = [
        "appearance",
        "bgApp",
        "surface",
        "sideNav",
        "accent",
        "text",
    ];
    let themes = value
        .as_array()?
        .iter()
        .filter_map(|theme| {
            let source = if to_wire {
                // Desktop keeps any CSS color its editor reads; mobile, hex.
                json!(
                    FIELDS
                        .iter()
                        .map(|key| {
                            let value = theme["source"][*key].as_str()?;
                            if *key == "appearance" {
                                Some(value.to_string())
                            } else {
                                css_to_hex(value)
                            }
                        })
                        .collect::<Option<Vec<_>>>()?
                        .join(",")
                )
            } else {
                let colors: Vec<_> = theme["source"].as_str()?.split(',').collect();
                if colors.len() != FIELDS.len() {
                    return None;
                }
                json!(
                    FIELDS
                        .into_iter()
                        .zip(colors)
                        .collect::<std::collections::BTreeMap<_, _>>()
                )
            };
            Some(json!({"id": theme["id"], "name": theme["name"], "source": source}))
        })
        .collect::<Vec<_>>();
    Some(json!(themes))
}

/// A CSS color as desktop's `toHex` writes it: "#rrggbb", or "#rrggbbaa"
/// when translucent. Reads what desktop's `parseColor` does: hex of 3, 4, 6
/// or 8 digits, and `rgb()`/`rgba()`/`hsl()`/`hsla()` in either grammar.
fn css_to_hex(input: &str) -> Option<String> {
    let (r, g, b, a) = parse_css_color(input.trim())?;
    let to2 = |n: f64| format!("{:02x}", n.round().clamp(0.0, 255.0) as u8);
    let alpha = if a >= 1.0 {
        String::new()
    } else {
        to2(a.clamp(0.0, 1.0) * 255.0)
    };
    Some(format!("#{}{}{}{alpha}", to2(r), to2(g), to2(b)))
}

/// Red, green and blue in 0..=255 and alpha in 0..=1.
fn parse_css_color(text: &str) -> Option<(f64, f64, f64, f64)> {
    if let Some(hex) = text.strip_prefix('#') {
        if !matches!(hex.len(), 3 | 4 | 6 | 8) || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let full: String = if hex.len() <= 4 {
            hex.chars().flat_map(|c| [c, c]).collect()
        } else {
            hex.to_string()
        };
        let channel = |i: usize| {
            u8::from_str_radix(&full[i * 2..i * 2 + 2], 16)
                .ok()
                .map(f64::from)
        };
        let a = if full.len() == 8 {
            channel(3)? / 255.0
        } else {
            1.0
        };
        return Some((channel(0)?, channel(1)?, channel(2)?, a));
    }
    let open = text.find('(')?;
    let name = text[..open].to_ascii_lowercase();
    let args = text[open + 1..].strip_suffix(')')?;
    if args.contains(['(', ')']) {
        return None;
    }
    let hsl = match name.as_str() {
        "rgb" | "rgba" => false,
        "hsl" | "hsla" => true,
        _ => return None,
    };
    // Commas between all four, or spaces between the three and a `/`
    // before the alpha.
    let parts: Vec<&str> = if args.contains(',') {
        args.split(',').map(str::trim).collect()
    } else {
        let (channels, alpha) = match args.split_once('/') {
            Some((channels, alpha)) => (channels, Some(alpha.trim())),
            None => (args, None),
        };
        let mut parts: Vec<&str> = channels.split_whitespace().collect();
        if parts.len() != 3 {
            return None;
        }
        parts.extend(alpha);
        parts
    };
    if !(3..=4).contains(&parts.len()) || parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    let alpha = match parts.get(3) {
        Some(alpha) => number_or_percent(alpha, 1.0)?.clamp(0.0, 1.0),
        None => 1.0,
    };
    if hsl {
        let hue = degrees(parts[0])?;
        let percent = |part: &str| {
            part.strip_suffix('%')
                .and_then(number)
                .map(|n| (n / 100.0).clamp(0.0, 1.0))
        };
        let (s, l) = (percent(parts[1])?, percent(parts[2])?);
        let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let sector = hue.rem_euclid(360.0) / 60.0;
        let x = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
        let (r, g, b) = match sector.floor() as u8 % 6 {
            0 => (chroma, x, 0.0),
            1 => (x, chroma, 0.0),
            2 => (0.0, chroma, x),
            3 => (0.0, x, chroma),
            4 => (x, 0.0, chroma),
            _ => (chroma, 0.0, x),
        };
        let m = l - chroma / 2.0;
        let to255 = |n: f64| ((n + m) * 255.0).clamp(0.0, 255.0);
        return Some((to255(r), to255(g), to255(b), alpha));
    }
    let channel = |part: &str| number_or_percent(part, 255.0).map(|n| n.clamp(0.0, 255.0));
    Some((
        channel(parts[0])?,
        channel(parts[1])?,
        channel(parts[2])?,
        alpha,
    ))
}

/// A plain number, nothing after it: `12px` is no channel.
fn number(text: &str) -> Option<f64> {
    let text = text.trim();
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let valid = !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.matches('.').count() <= 1
        && digits != ".";
    valid.then(|| text.parse().ok()).flatten()
}

/// A number, or a percentage of `full`.
fn number_or_percent(text: &str, full: f64) -> Option<f64> {
    match text.trim().strip_suffix('%') {
        Some(percent) => number(percent).map(|n| n / 100.0 * full),
        None => number(text),
    }
}

/// An angle in degrees, bare or in any CSS angle unit.
fn degrees(text: &str) -> Option<f64> {
    let lower = text.trim().to_ascii_lowercase();
    for (unit, scale) in [
        ("deg", 1.0),
        ("grad", 0.9),
        ("rad", 180.0 / std::f64::consts::PI),
        ("turn", 360.0),
    ] {
        if let Some(n) = lower.strip_suffix(unit) {
            // "grad" also ends in "rad": the longer unit is tried first.
            return number(n).map(|n| n * scale);
        }
    }
    number(&lower)
}

#[cfg(test)]
mod color_tests {
    use super::css_to_hex;

    /// As desktop's `toHex` writes them, for mobile's hex-only themes.
    #[test]
    fn css_colors_become_hex() {
        for (css, hex) in [
            ("#0e7a58", Some("#0e7a58")),
            ("#ABC", Some("#aabbcc")),
            ("#11223380", Some("#11223380")),
            ("rgb(10, 20, 30)", Some("#0a141e")),
            ("rgba(10, 20, 30, 0.5)", Some("#0a141e80")),
            ("rgb(100% 0% 50% / 50%)", Some("#ff008080")),
            ("hsl(120, 100%, 25%)", Some("#008000")),
            ("hsl(0.5turn 50% 50%)", Some("#40bfbf")),
            ("hsl(200grad 50% 50%)", Some("#40bfbf")),
            ("rgb(12px, 0, 0)", None),
            ("rgb(255 0 / 0.5)", None),
            ("rgb(255 0 0 0.5)", None),
            ("red", None),
            ("url(x)", None),
        ] {
            assert_eq!(css_to_hex(css).as_deref(), hex, "{css}");
        }
    }
}
