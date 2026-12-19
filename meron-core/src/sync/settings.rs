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
    "custom_views",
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
    "conversation_layout",
    "conversation_toolbar",
    "custom_themes",
    "dark_message_bodies",
    "dark_theme_id",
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
];

const LOCAL_SETTINGS: &[&str] = &[
    "auto_update_check",
    "close_to_tray",
    "contacts_book",
    "contacts_sort",
    "conversation_tabs",
    "dismissed_update_version",
    "hidden_sidenav_accounts",
    "invite_calendar",
    "kanban_column_width",
    "kanban_lock_scroll",
    "kanban_minimized_columns",
    "kanban_pane_width",
    "mobile.app.background_sync_enabled_v1",
    "mobile.app.hidden_calendars_v1",
    "mobile.app.hidden_navigation_accounts_v1",
    "mobile.app.kanban_column_width_v1",
    "mobile.app.live_mail_push_v1",
    "mobile.app.mail_search_scope_v1",
    "mobile.app.notification_actions_v1",
    "mobile.app.notification_banner_dismissed_v1",
    "mobile.app.poll_interval_minutes_v1",
    "mobile.app.pull_up_to_close_v1",
    "mobile.app.send_shortcut_v1",
    "mobile.app.show_unified_inbox_v1",
    "mobile.app.show_unread_badges_v1",
    "mobile.app.suggest_contacts_from_v1",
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

const SYNCED_PREFIXES: &[&str] = &["contact_note:"];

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
    ) || key.starts_with("contact_note:")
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
                json!(
                    FIELDS
                        .iter()
                        .map(|key| theme["source"][*key].as_str())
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
