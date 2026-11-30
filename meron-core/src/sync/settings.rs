//! Settings labels for record selection. Capture records all settings writes.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettingLabel {
    Synced,
    Appearance,
    Local,
}

const SYNCED_SETTINGS: &[&str] = &[
    "calendar_enabled",
    "detect_one_time_codes",
    "encrypt_when_possible",
    "forwarding_device",
    "kanban_boards",
    "language",
    "mobile.app.app_language_v1",
    "mobile.app.calendar_enabled_v1",
    "mobile.app.mail_translation_target_v1",
    "mobile.app.quote_replies_v1",
    "mobile.app.tasks_enabled_v1",
    "mobile.kanban.kanban_boards_v1",
    "openpgp_key_sources",
    "pinned_contacts",
    "proxy",
    "quote_replies",
    "reminder_all_day_days",
    "reminder_lead_minutes",
    "remote_image_senders",
    "rules",
    "signature",
    "tasks_enabled",
];

const APPEARANCE_SETTINGS: &[&str] = &[
    "auto_fit_messages",
    "chat_full_messages",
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
    "mobile.app.appearance_mode_v1",
    "mobile.app.auto_fit_messages_v1",
    "mobile.app.chat_full_messages_v1",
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
    "mobile.app.notification_actions_v1",
    "mobile.app.notification_banner_dismissed_v1",
    "mobile.app.poll_interval_minutes_v1",
    "mobile.app.pull_up_to_close_v1",
    "mobile.app.send_shortcut_v1",
    "mobile.app.show_unified_inbox_v1",
    "mobile.app.show_unread_badges_v1",
    "mobile.kanban.active_kanban_board_id_v1",
    "openpgp_refetch_encrypted_cached_without_openpgp",
    "openpgp_reparse_key_attachments",
    "openpgp_reparse_signer_mismatches",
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
    "session_task_list",
    "session_tasks_panel",
    "shortcut_overrides",
    "show_calendar_in_sidenav",
    "show_taskbar_unread_badge",
    "show_unified_inbox_in_sidenav",
    "show_unread_account_badge",
    "spell_check",
    "sync_scope",
    "thread_list_width",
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
