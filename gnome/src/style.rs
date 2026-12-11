//! The few style touches on top of libadwaita. Colors come only from
//! libadwaita's variables, so the desktop's accent, light/dark mode and high
//! contrast all carry through.

const CSS: &str = r#"
/* The icon strip on the left, as in Meron: Compose on top, then a round
   icon per mailbox with its unread count as a badge. */
.rail {
  background-color: var(--sidebar-bg-color);
}
.rail headerbar {
  background: none;
  box-shadow: none;
}
/* Kept narrow, about Meron's width: 40 px buttons with 8 px either side. */
.rail headerbar {
  padding-left: 0;
  padding-right: 0;
}
.compose,
.rail-button {
  min-width: 40px;
  min-height: 40px;
  padding: 0;
  border-radius: 12px;
  margin: 2px 8px 8px;
}
.rail-button {
  margin: 8px 8px 10px;
}
.rail-list {
  background: none;
  padding: 6px 6px;
}
.rail-list > row {
  border-radius: 12px;
  padding: 2px;
  margin: 0 0 4px;
}
/* The open view (mail, an account, the board or the calendar) is the one
   highlighted button in the strip. */
.rail-list > row:selected,
.rail-button:checked {
  color: var(--accent-fg-color);
  background-color: var(--accent-bg-color);
}
/* Its unread badge turns around so it still stands out. */
.rail-list > row:selected .rail-badge {
  color: var(--accent-bg-color);
  background-color: var(--accent-fg-color);
}
.rail-badge {
  font-size: 0.7em;
  font-weight: bold;
  color: var(--accent-fg-color);
  background-color: var(--accent-bg-color);
  border-radius: 999px;
  padding: 0 5px;
  min-width: 10px;
}

.mailbox-title {
  margin: 8px 8px 0;
}
/* Lined up with the text of the folder button it stands in for. */
.feeds-title {
  margin: 8px 8px 0;
  padding: 5px 10px;
}

/* Threads sit on the bright view surface, with roomy rounded rows. */
.thread-pane {
  background-color: var(--view-bg-color);
}
.thread-list {
  background: none;
  padding: 6px;
}
.thread-list > row {
  border-radius: 12px;
  padding: 10px 12px;
  margin-bottom: 2px;
}
.thread-list > row:selected {
  background-color: color-mix(in srgb, var(--accent-bg-color) 16%, transparent);
  color: inherit;
}

.unread {
  font-weight: bold;
}
.star {
  color: #e5a50a;
}
.count-badge {
  font-size: 0.8em;
  font-weight: bold;
  color: var(--accent-color);
  background-color: color-mix(in srgb, var(--accent-bg-color) 16%, transparent);
  border-radius: 999px;
  padding: 1px 7px;
}

/* The conversation: message cards on the window's softer background. */
.conversation {
  margin: 18px 12px 24px;
}
.message-card {
  padding: 18px 20px;
}
/* The tab that follows the selection in the list, as preview tabs are
   commonly shown. */
tabbar tab.preview label {
  font-style: italic;
}
/* libadwaita drops a lone tab's background, as its tab bar normally hides
   with a single tab. Ours always shows, so a lone tab keeps looking like
   one, the same as a selected tab among several. */
tabbar tabbox.single-tab tab:selected {
  background-color: color-mix(in srgb, currentColor 10%, transparent);
}
tabbar tabbox.single-tab tab:selected:hover {
  background-color: color-mix(in srgb, currentColor 13%, transparent);
}

/* A message being written fills its tab, as in Meron. */
.compose-form {
  margin: 12px;
}
.compose-body {
  background: none;
}

/* The kanban board: light columns on the bright view surface, threads as
   white cards inside them, as in Meron. */
.board {
  background-color: var(--view-bg-color);
}
.board-title {
  padding: 10px 16px 4px;
}
.board-tile {
  -gtk-icon-size: 20px;
  padding: 8px;
  border-radius: 10px;
  background-color: var(--window-bg-color);
}
.board-columns {
  padding: 10px 16px 16px;
}
.kanban-column {
  background-color: var(--window-bg-color);
  border-radius: 16px;
}
.kanban-head {
  padding: 10px 10px 6px 14px;
}
.kanban-list {
  background: none;
  padding: 4px 8px 8px;
}
.kanban-list > row {
  background-color: var(--card-bg-color);
  box-shadow: 0 0 0 1px var(--card-shade-color), 0 1px 3px var(--card-shade-color);
  border-radius: 12px;
  padding: 10px 12px;
  margin-bottom: 8px;
}
.kanban-list > row:selected {
  background-color: color-mix(in srgb, var(--accent-bg-color) 16%, var(--card-bg-color));
  color: inherit;
}
.menu-stepper {
  padding: 0 0 0 34px;
  min-width: 260px;
}
.filter-on {
  color: var(--accent-color);
  background-color: color-mix(in srgb, var(--accent-bg-color) 16%, transparent);
}
/* The search field leaves room at its end for the options icon over it. */
entry.with-options {
  padding-right: 30px;
}
.search-options-button {
  margin-right: 2px;
  min-width: 26px;
  min-height: 26px;
  padding: 0;
}
.search-options {
  margin: 6px;
  min-width: 380px;
}
/* A column being dragged, and where it will land. */
.kanban-column.dragging {
  opacity: 0.4;
}
.kanban-column.drop-before {
  box-shadow: inset 3px 0 0 var(--accent-bg-color);
}
.kanban-column.drop-after {
  box-shadow: inset -3px 0 0 var(--accent-bg-color);
}
.kanban-add {
  min-width: 56px;
  border-radius: 16px;
  border: 2px dashed color-mix(in srgb, currentColor 15%, transparent);
}

.sender {
  color: var(--accent-color);
  font-weight: bold;
}

/* The side panel: Contacts, the calendar or Tasks, as in Meron. */
.panel-title {
  margin-left: 6px;
}
.panel-search {
  margin: 6px 12px;
}
.mini-calendar {
  margin: 6px 12px 12px;
}
.agenda {
  padding-bottom: 12px;
}
.agenda-day {
  padding: 12px 16px 4px;
}
.agenda-row {
  padding: 4px 16px;
}
.task-list {
  background: none;
  padding: 0 6px;
}
.task-list > row {
  border-radius: 10px;
  padding: 6px 8px;
}
.task-done label {
  text-decoration: line-through;
  opacity: 0.6;
}
.task-done-section {
  margin: 12px 14px;
}

/* The full calendar: a month grid on the bright view surface. */
.month {
  background-color: var(--view-bg-color);
}
.month-weekdays > label {
  padding: 6px 8px;
}
.month-grid {
  border-top: 1px solid var(--border-color);
}
.month-cell {
  border-right: 1px solid var(--border-color);
  border-bottom: 1px solid var(--border-color);
  padding: 4px 6px;
}
.month-other {
  opacity: 0.45;
}
.month-day {
  font-weight: bold;
  padding: 1px 7px;
  border-radius: 999px;
}
.month-day.today {
  color: var(--accent-fg-color);
  background-color: var(--accent-bg-color);
}
.event-chip {
  font-size: 0.85em;
  padding: 1px 6px;
  border-radius: 6px;
  background-color: color-mix(in srgb, var(--accent-bg-color) 18%, transparent);
}
.event-chip.task-chip {
  background: none;
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent-bg-color) 40%, transparent);
}

/* A mail conversation, as in Meron: chat bubbles, the other side on the
   left and yours on the right, and the quick reply below. */
.conversation-head {
  margin-bottom: 4px;
}
.day-separator {
  margin: 10px 0 2px;
}
.bubble {
  padding: 8px 14px 10px;
  border-radius: 18px;
  min-width: 160px;
}
.bubble-in {
  background-color: var(--card-bg-color);
  box-shadow: 0 0 0 1px var(--card-shade-color), 0 1px 3px var(--card-shade-color);
  border-bottom-left-radius: 6px;
}
.bubble-out {
  background-color: color-mix(in srgb, var(--accent-bg-color) 24%, var(--card-bg-color));
  border-bottom-right-radius: 6px;
}
.bubble-draft {
  border: 1px dashed var(--accent-color);
  border-bottom-right-radius: 6px;
}
.quick-reply-row {
  margin: 0 12px 14px;
}
.quick-reply {
  background-color: var(--card-bg-color);
  box-shadow: 0 0 0 1px var(--card-shade-color), 0 2px 6px var(--card-shade-color);
  border-radius: 22px;
  padding: 4px;
}
.quick-reply textview,
.quick-reply textview text {
  background: none;
}

/* Files going out with a message, each a chip to take out again. */
.attaching {
  margin: 0 4px;
}
.quick-reply .attaching {
  margin: 4px 6px 0;
}
.attachment-chip {
  background-color: color-mix(in srgb, currentColor 7%, transparent);
  border-radius: 999px;
  padding: 2px 2px 2px 10px;
}
.attachment-chip button {
  min-width: 24px;
  min-height: 24px;
  padding: 0;
}
"#;

pub fn load() {
    // The app's own icons, such as the search options' sliders, which
    // GNOME's icon theme has no match for, and Meron's app icon, which the
    // app uses straight from the repository as it isn't installed.
    if let Some(display) = gtk::gdk::Display::default() {
        let theme = gtk::IconTheme::for_display(&display);
        theme.add_search_path(concat!(env!("CARGO_MANIFEST_DIR"), "/data/icons"));
        theme.add_search_path(concat!(env!("CARGO_MANIFEST_DIR"), "/../metadata/flatpak"));
    }
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}
