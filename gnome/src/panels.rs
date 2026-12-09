//! The side panel on the right, as in Meron: Contacts, the calendar or Tasks,
//! shown and hidden with the buttons at the top right. And the full calendar,
//! opened from the strip's calendar button, which can go back to the panel.

use super::{Window, label, scrolled, str_of};
use adw::prelude::*;
use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};
use gtk::{gio, glib};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// As wide as Meron's side panel.
pub const PANEL_WIDTH: f64 = 340.0;

/// How many days the calendar panel lists from the day picked, as in Meron.
const AGENDA_DAYS: i64 = 7;

/// Events a day cell of the full calendar shows before "+N more".
const CELL_EVENTS: usize = 3;

pub struct Panels {
    pub stack: gtk::Stack,
    contacts_search: gtk::SearchEntry,
    contacts_list: gtk::ListBox,
    contacts: RefCell<Vec<Value>>,
    mini: gtk::Calendar,
    agenda: gtk::Box,
    tasks_title: gtk::Label,
    tasks_entry: gtk::Entry,
    tasks_list: gtk::ListBox,
    done_list: gtk::ListBox,
    done_expander: gtk::Expander,
    list_id: RefCell<String>,

    /// The full calendar: a month at a time.
    pub full: adw::ToolbarView,
    pub full_header: adw::HeaderBar,
    full_title: adw::WindowTitle,
    today: gtk::Button,
    previous: gtk::Button,
    next: gtk::Button,
    grid: gtk::Grid,
    pub full_actions: gtk::Box,
    /// The first day of the month the full calendar shows.
    month: Cell<NaiveDate>,
}

impl Panels {
    pub fn new() -> Panels {
        // Contacts: a search over everyone Meron knows, from address books
        // and from mail.
        let contacts_search = gtk::SearchEntry::builder()
            .placeholder_text("Search contacts")
            .build();
        contacts_search.add_css_class("panel-search");
        let contacts_list = gtk::ListBox::new();
        contacts_list.add_css_class("navigation-sidebar");
        let contacts_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        contacts_box.append(&contacts_search);
        contacts_box.append(&scrolled(&contacts_list));
        let new_contact = icon_button("list-add-symbolic", "New Contact");
        new_contact.set_action_name(Some("win.notice"));
        new_contact
            .set_action_target_value(Some(&"Editing contacts isn't available yet".to_variant()));
        let contacts = panel_page(
            "system-users-symbolic",
            &label("Contacts", &["heading"]),
            &[new_contact.upcast()],
            &contacts_box,
        );

        // The calendar: a small month to pick a day, and the week from that
        // day on. The full month grid is a button away.
        let mini = gtk::Calendar::new();
        mini.add_css_class("mini-calendar");
        let agenda = gtk::Box::new(gtk::Orientation::Vertical, 0);
        agenda.add_css_class("agenda");
        let calendar_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        calendar_box.append(&mini);
        calendar_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        calendar_box.append(&scrolled(&agenda));
        let new_event = icon_button("list-add-symbolic", "New Event");
        new_event.set_action_name(Some("win.notice"));
        new_event.set_action_target_value(Some(&"Adding events isn't available yet".to_variant()));
        let expand = icon_button("view-fullscreen-symbolic", "Open Full Calendar");
        expand.set_action_name(Some("win.calendar-full"));
        let calendar = panel_page(
            "x-office-calendar-symbolic",
            &label("Calendar", &["heading"]),
            &[new_event.upcast(), expand.upcast()],
            &calendar_box,
        );

        // Tasks: the default list, a field to add to it, and the done ones
        // folded away at the bottom.
        let tasks_entry = gtk::Entry::builder()
            .placeholder_text("Add a task")
            .primary_icon_name("list-add-symbolic")
            .build();
        tasks_entry.add_css_class("panel-search");
        let tasks_list = gtk::ListBox::new();
        tasks_list.add_css_class("task-list");
        tasks_list.set_selection_mode(gtk::SelectionMode::None);
        let done_list = gtk::ListBox::new();
        done_list.add_css_class("task-list");
        done_list.set_selection_mode(gtk::SelectionMode::None);
        let done_expander = gtk::Expander::builder()
            .label("Completed")
            .child(&done_list)
            .build();
        done_expander.add_css_class("task-done-section");
        let tasks_content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        tasks_content.append(&tasks_list);
        tasks_content.append(&done_expander);
        let tasks_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        tasks_box.append(&tasks_entry);
        tasks_box.append(&scrolled(&tasks_content));
        let list_menu = gio::Menu::new();
        list_menu.append_item(&notice_item("New List…", "Task lists aren't available yet"));
        list_menu.append_item(&notice_item(
            "Rename List…",
            "Task lists aren't available yet",
        ));
        list_menu.append_item(&notice_item(
            "Clear Completed",
            "Clearing tasks isn't available yet",
        ));
        let list_button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text("List Actions")
            .menu_model(&list_menu)
            .build();
        list_button.add_css_class("flat");
        let tasks_title = label("Tasks", &["heading"]);
        let tasks = panel_page(
            "checkbox-checked-symbolic",
            &tasks_title,
            &[list_button.upcast()],
            &tasks_box,
        );

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .width_request(PANEL_WIDTH as i32)
            .build();
        stack.add_named(&contacts, Some("contacts"));
        stack.add_named(&calendar, Some("calendar"));
        stack.add_named(&tasks, Some("tasks"));

        // The full calendar. Its header has the month and the way back to the
        // panel; the app's own buttons are added at its end by the window.
        let today = gtk::Button::with_label("Today");
        let previous = icon_button("go-previous-symbolic", "Previous Month");
        let next = icon_button("go-next-symbolic", "Next Month");
        let restore = icon_button("view-restore-symbolic", "Show in Side Panel");
        restore.set_action_name(Some("win.calendar-panel"));
        let add = icon_button("list-add-symbolic", "New Event");
        add.set_action_name(Some("win.notice"));
        add.set_action_target_value(Some(&"Adding events isn't available yet".to_variant()));
        let full_title = adw::WindowTitle::new("", "");
        let full_header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .title_widget(&full_title)
            .build();
        full_header.pack_start(&today);
        full_header.pack_start(&previous);
        full_header.pack_start(&next);
        let weekdays = gtk::Box::builder().homogeneous(true).build();
        weekdays.add_css_class("month-weekdays");
        let monday = NaiveDate::from_ymd_opt(2024, 1, 1).expect("valid date");
        for offset in 0..7 {
            let name = label(
                &(monday + Duration::days(offset)).format("%a").to_string(),
                &["caption-heading", "dim-label"],
            );
            weekdays.append(&name);
        }
        let grid = gtk::Grid::builder()
            .row_homogeneous(true)
            .column_homogeneous(true)
            .vexpand(true)
            .build();
        grid.add_css_class("month-grid");
        let month_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        month_box.add_css_class("month");
        month_box.append(&weekdays);
        month_box.append(&grid);
        let full = adw::ToolbarView::new();
        full.add_top_bar(&full_header);
        full.set_content(Some(&month_box));
        // The window packs these after its own buttons, so they sit left of them.
        let full_actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        full_actions.append(&add);
        full_actions.append(&restore);

        Panels {
            stack,
            contacts_search,
            contacts_list,
            contacts: RefCell::default(),
            mini,
            agenda,
            tasks_title,
            tasks_entry,
            tasks_list,
            done_list,
            done_expander,
            list_id: RefCell::default(),
            full,
            full_header,
            full_title,
            today,
            previous,
            next,
            grid,
            full_actions,
            month: Cell::new(first_of_month(Local::now().date_naive())),
        }
    }
}

impl Window {
    pub fn wire_panels(self: &Rc<Self>) {
        let panels = &self.panels;
        let w = self.clone();
        panels
            .contacts_search
            .connect_search_changed(move |_| w.clone().load_contacts());
        let w = self.clone();
        panels.contacts_list.connect_row_activated(move |_, row| {
            let contact = w
                .panels
                .contacts
                .borrow()
                .get(row.index() as usize)
                .cloned();
            if let Some(contact) = contact {
                w.compose(crate::compose::Draft::to(&address_line(&contact)));
            }
        });

        for signal in [
            "day-selected",
            "next-month",
            "prev-month",
            "next-year",
            "prev-year",
        ] {
            let w = self.clone();
            panels.mini.connect_local(signal, false, move |_| {
                w.clone().load_calendar_panel();
                None
            });
        }

        let w = self.clone();
        panels.tasks_entry.connect_activate(move |entry| {
            let title = entry.text().trim().to_string();
            if title.is_empty() {
                return;
            }
            entry.set_text("");
            let w = w.clone();
            glib::spawn_future_local(async move {
                let list_id = w.panels.list_id.borrow().clone();
                if let Err(err) = w
                    .core
                    .call(
                        "tasks.create",
                        json!({ "list_id": list_id, "title": title }),
                    )
                    .await
                {
                    w.toasts.add_toast(adw::Toast::new(&err));
                }
                w.load_tasks();
            });
        });

        let w = self.clone();
        panels.today.connect_clicked(move |_| {
            w.clone()
                .show_month(first_of_month(Local::now().date_naive()))
        });
        let w = self.clone();
        panels.previous.connect_clicked(move |_| {
            let month = w.panels.month.get();
            w.clone()
                .show_month(first_of_month(month - Duration::days(1)));
        });
        let w = self.clone();
        panels.next.connect_clicked(move |_| {
            let month = w.panels.month.get();
            w.clone()
                .show_month(first_of_month(month + Duration::days(31)));
        });
    }

    /// Show `name` in the side panel ("contacts", "calendar" or "tasks"), or
    /// close it with "".
    pub fn set_panel(self: &Rc<Self>, name: &str) {
        self.panel_action.set_state(&name.to_variant());
        if name.is_empty() {
            self.side.set_show_sidebar(false);
            return;
        }
        // The calendar is either full or in the panel, not both.
        if name == "calendar" && self.on_calendar() {
            self.leave_full_calendar();
        }
        self.panels.stack.set_visible_child_name(name);
        self.side.set_show_sidebar(true);
        match name {
            "contacts" => self.clone().load_contacts(),
            "calendar" => self.clone().load_calendar_panel(),
            _ => self.clone().load_tasks(),
        }
    }

    pub fn panel(&self) -> String {
        self.panel_action
            .state()
            .and_then(|state| state.get::<String>())
            .unwrap_or_default()
    }

    pub fn on_calendar(&self) -> bool {
        self.views.visible_child_name().as_deref() == Some("calendar")
    }

    /// The calendar in full, in place of mail or the board.
    pub fn open_full_calendar(self: &Rc<Self>) {
        if self.panel() == "calendar" {
            self.set_panel("");
        }
        if self.on_calendar() {
            return;
        }
        *self.before_calendar.borrow_mut() = self
            .views
            .visible_child_name()
            .map(|name| name.to_string())
            .unwrap_or("mail".into());
        // It opens on the month the panel was showing.
        self.panels
            .month
            .set(first_of_month(date_of(&self.panels.mini.date())));
        self.views.set_visible_child_name("calendar");
        self.clone().load_full_calendar();
    }

    pub fn leave_full_calendar(&self) {
        let before = self.before_calendar.borrow().clone();
        self.views.set_visible_child_name(&before);
    }

    fn load_contacts(self: Rc<Self>) {
        let query = self.panels.contacts_search.text().to_string();
        glib::spawn_future_local(async move {
            let result = self
                .core
                .call("contacts.suggest", json!({ "query": query, "limit": 100 }))
                .await;
            if self.panels.contacts_search.text() != query {
                return;
            }
            let contacts = match result {
                Ok(result) => result["contacts"].as_array().cloned().unwrap_or_default(),
                Err(err) => {
                    self.toasts.add_toast(adw::Toast::new(&err));
                    return;
                }
            };
            let list = &self.panels.contacts_list;
            list.remove_all();
            for contact in &contacts {
                let addr = str_of(contact, "addr");
                let name = str_of(contact, "name");
                let shown = if name.is_empty() { addr.clone() } else { name };
                let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
                text.set_valign(gtk::Align::Center);
                text.append(&label(&shown, &[]));
                text.append(&label(&addr, &["caption", "dim-label"]));
                let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                row_box.append(&adw::Avatar::new(32, Some(&shown), true));
                row_box.append(&text);
                let row = gtk::ListBoxRow::builder()
                    .child(&row_box)
                    .tooltip_text(format!("Write to {shown}"))
                    .build();
                list.append(&row);
            }
            if contacts.is_empty() {
                let none = label(
                    if query.is_empty() {
                        "No contacts yet"
                    } else {
                        "No matches"
                    },
                    &["dim-label"],
                );
                none.set_xalign(0.5);
                none.set_margin_top(24);
                list.append(
                    &gtk::ListBoxRow::builder()
                        .child(&none)
                        .activatable(false)
                        .selectable(false)
                        .build(),
                );
            }
            *self.panels.contacts.borrow_mut() = contacts;
        });
    }

    /// Everything on the calendar from `from` up to `to`, tasks due included.
    async fn calendar_items(&self, from: NaiveDate, to: NaiveDate) -> Vec<Value> {
        let params = json!({ "from": midnight(from), "to": midnight(to), "include_tasks": true });
        match self.core.call("calendar.events", params).await {
            Ok(result) => result["events"].as_array().cloned().unwrap_or_default(),
            Err(err) => {
                self.toasts.add_toast(adw::Toast::new(&err));
                Vec::new()
            }
        }
    }

    fn load_calendar_panel(self: Rc<Self>) {
        let picked = date_of(&self.panels.mini.date());
        let month = first_of_month(picked);
        glib::spawn_future_local(async move {
            let from = month.min(picked);
            let to = (month + Duration::days(42)).max(picked + Duration::days(AGENDA_DAYS));
            let items = self.calendar_items(from, to).await;
            if date_of(&self.panels.mini.date()) != picked {
                return;
            }
            // Days with something on get a mark in the small month.
            let mini = &self.panels.mini;
            mini.clear_marks();
            let mut day = month;
            while day.month() == month.month() {
                if items.iter().any(|item| on_day(item, day)) {
                    mini.mark_day(day.day());
                }
                day += Duration::days(1);
            }

            // The day picked always shows, if only to say it is free; later
            // days only when something is on.
            let agenda = &self.panels.agenda;
            while let Some(child) = agenda.first_child() {
                agenda.remove(&child);
            }
            let today = Local::now().date_naive();
            for offset in 0..AGENDA_DAYS {
                let day = picked + Duration::days(offset);
                let on: Vec<&Value> = items.iter().filter(|item| on_day(item, day)).collect();
                if offset > 0 && on.is_empty() {
                    continue;
                }
                let name = day.format("%A, %-d %b").to_string();
                let heading = label(
                    &if day == today {
                        format!("Today · {name}")
                    } else {
                        name
                    },
                    &[
                        "caption-heading",
                        if day == today { "accent" } else { "dim-label" },
                    ],
                );
                heading.add_css_class("agenda-day");
                agenda.append(&heading);
                if on.is_empty() {
                    let free = label("Nothing scheduled", &["caption", "dim-label"]);
                    free.add_css_class("agenda-row");
                    agenda.append(&free);
                }
                for item in on {
                    agenda.append(&agenda_row(item, day));
                }
            }
        });
    }

    fn show_month(self: Rc<Self>, month: NaiveDate) {
        self.panels.month.set(month);
        self.load_full_calendar();
    }

    fn load_full_calendar(self: Rc<Self>) {
        let month = self.panels.month.get();
        let title = month.format("%B %Y").to_string();
        self.panels.full_title.set_title(&title);
        let first = month - Duration::days(month.weekday().num_days_from_monday() as i64);
        glib::spawn_future_local(async move {
            let items = self.calendar_items(first, first + Duration::days(42)).await;
            if self.panels.month.get() != month {
                return;
            }
            let grid = &self.panels.grid;
            while let Some(child) = grid.first_child() {
                grid.remove(&child);
            }
            let today = Local::now().date_naive();
            for index in 0..42 {
                let day = first + Duration::days(index);
                let cell = gtk::Box::new(gtk::Orientation::Vertical, 3);
                cell.add_css_class("month-cell");
                if day.month() != month.month() {
                    cell.add_css_class("month-other");
                }
                let number = gtk::Label::new(Some(&day.day().to_string()));
                number.add_css_class("month-day");
                number.set_halign(gtk::Align::Start);
                if day == today {
                    number.add_css_class("today");
                }
                cell.append(&number);
                let on: Vec<&Value> = items.iter().filter(|item| on_day(item, day)).collect();
                for item in on.iter().take(CELL_EVENTS) {
                    let time = if item["all_day"].as_bool().unwrap_or(false) {
                        String::new()
                    } else {
                        format!("{} ", clock(item["start"].as_i64().unwrap_or(0)))
                    };
                    let title = str_of(item, "title");
                    let chip = label(&format!("{time}{title}"), &["event-chip"]);
                    if item["source"].as_str() == Some("task") {
                        chip.add_css_class("task-chip");
                    }
                    chip.set_tooltip_text(Some(&title));
                    cell.append(&chip);
                }
                if on.len() > CELL_EVENTS {
                    cell.append(&label(
                        &format!("+{} more", on.len() - CELL_EVENTS),
                        &["caption", "dim-label"],
                    ));
                }
                grid.attach(&cell, (index % 7) as i32, (index / 7) as i32, 1, 1);
            }
        });
    }

    fn load_tasks(self: Rc<Self>) {
        glib::spawn_future_local(async move {
            let lists = match self.core.call("tasks.lists", json!({})).await {
                Ok(lists) => lists,
                Err(err) => {
                    self.toasts.add_toast(adw::Toast::new(&err));
                    return;
                }
            };
            let list_id = str_of(&lists, "default_list_id");
            let title = lists["lists"]
                .as_array()
                .and_then(|lists| lists.iter().find(|list| str_of(list, "id") == list_id))
                .map(|list| str_of(list, "title"))
                .unwrap_or("Tasks".into());
            self.panels.tasks_title.set_label(&title);
            *self.panels.list_id.borrow_mut() = list_id.clone();
            let params = json!({ "list_id": list_id, "include_completed": true });
            let tasks = match self.core.call("tasks.items", params).await {
                Ok(result) => result["tasks"].as_array().cloned().unwrap_or_default(),
                Err(err) => {
                    self.toasts.add_toast(adw::Toast::new(&err));
                    return;
                }
            };
            self.panels.tasks_list.remove_all();
            self.panels.done_list.remove_all();
            let mut done = 0;
            for task in &tasks {
                let finished = task["done"].as_bool().unwrap_or(false);
                let row = self.clone().task_row(task);
                if finished {
                    done += 1;
                    self.panels.done_list.append(&row);
                } else {
                    self.panels.tasks_list.append(&row);
                }
            }
            self.panels
                .done_expander
                .set_label(Some(&format!("Completed ({done})")));
            self.panels.done_expander.set_visible(done > 0);
        });
    }

    /// A task: a box to tick, its title, and when it is due.
    fn task_row(self: Rc<Self>, task: &Value) -> gtk::ListBoxRow {
        let done = task["done"].as_bool().unwrap_or(false);
        let check = gtk::CheckButton::builder()
            .active(done)
            .valign(gtk::Align::Center)
            .build();
        check.add_css_class("selection-mode");
        let title = label(&str_of(task, "title"), &[]);
        title.set_wrap(true);
        title.set_ellipsize(gtk::pango::EllipsizeMode::None);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
        text.set_valign(gtk::Align::Center);
        text.set_hexpand(true);
        text.append(&title);
        let due = task["due_at"].as_i64().unwrap_or(0);
        if due > 0 && !done {
            let day = Local
                .timestamp_opt(due, 0)
                .single()
                .map(|when| when.date_naive());
            let today = Local::now().date_naive();
            let (text_due, class) = match day {
                Some(day) if day < today => (day.format("%a, %-d %b").to_string(), "error"),
                Some(day) if day == today => ("Today".to_string(), "accent"),
                Some(day) if day == today + Duration::days(1) => {
                    ("Tomorrow".to_string(), "dim-label")
                }
                Some(day) => (day.format("%a, %-d %b").to_string(), "dim-label"),
                None => (String::new(), "dim-label"),
            };
            text.append(&label(&text_due, &["caption", class]));
        }
        let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row_box.append(&check);
        row_box.append(&text);
        let row = gtk::ListBoxRow::builder()
            .child(&row_box)
            .activatable(false)
            .build();
        if done {
            row.add_css_class("task-done");
        }
        let task_id = str_of(task, "id");
        check.connect_toggled(move |check| {
            let w = self.clone();
            let params = json!({ "task_id": task_id, "done": check.is_active() });
            glib::spawn_future_local(async move {
                if let Err(err) = w.core.call("tasks.setDone", params).await {
                    w.toasts.add_toast(adw::Toast::new(&err));
                }
                w.load_tasks();
            });
        });
        row
    }
}

/// One of the side panel's pages: its icon and name, buttons at the end of
/// its header, and what it shows. Its header carries the window buttons while
/// it is open beside the rest.
fn panel_page(
    icon: &str,
    title: &gtk::Label,
    end: &[gtk::Widget],
    content: &impl IsA<gtk::Widget>,
) -> adw::ToolbarView {
    let image = gtk::Image::from_icon_name(icon);
    image.add_css_class("accent");
    let start = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    start.add_css_class("panel-title");
    start.append(&image);
    start.append(title);
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_title(false)
        .build();
    header.pack_start(&start);
    for widget in end.iter().rev() {
        header.pack_end(widget);
    }
    let page = adw::ToolbarView::new();
    page.add_css_class("side-panel");
    page.add_top_bar(&header);
    page.set_content(Some(content));
    page
}

/// An event under a day of the agenda: when, what and where.
fn agenda_row(item: &Value, day: NaiveDate) -> gtk::Box {
    let start = item["start"].as_i64().unwrap_or(0);
    let end = item["end"].as_i64().unwrap_or(0);
    let task = item["source"].as_str() == Some("task");
    let when = if item["all_day"].as_bool().unwrap_or(false) {
        "All day".to_string()
    } else if task || end <= start {
        clock(start)
    } else {
        let edge = |at: i64| {
            let date = Local
                .timestamp_opt(at, 0)
                .single()
                .map(|when| when.date_naive());
            if date == Some(day) {
                clock(at)
            } else {
                format!("{} {}", short_day(at), clock(at))
            }
        };
        format!("{} – {}", edge(start), edge(end))
    };
    let time = label(&when, &["caption", "dim-label", "numeric"]);
    time.set_width_chars(13);
    time.set_valign(gtk::Align::Start);
    let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
    text.set_hexpand(true);
    let title = label(&str_of(item, "title"), &[]);
    if task {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        line.append(&gtk::Image::from_icon_name("checkbox-symbolic"));
        line.append(&title);
        text.append(&line);
    } else {
        text.append(&title);
    }
    let location = str_of(item, "location");
    if !location.is_empty() {
        text.append(&label(&location, &["caption", "dim-label"]));
    }
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("agenda-row");
    row.append(&time);
    row.append(&text);
    row
}

/// A main-menu or list-menu item that only says what the app leaves out so far.
pub fn notice_item(text: &str, notice: &str) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(text), None);
    item.set_action_and_target_value(Some("win.notice"), Some(&notice.to_variant()));
    item
}

fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(tooltip));
    button
}

/// "Name <addr>" for the To field.
fn address_line(contact: &Value) -> String {
    let name = str_of(contact, "name");
    let addr = str_of(contact, "addr");
    if name.is_empty() {
        addr
    } else {
        format!("{name} <{addr}>")
    }
}

/// Whether a calendar item falls on `day`, in whole or in part.
/// All-day items carry calendar dates, as midnight UTC, as in Meron.
fn on_day(item: &Value, day: NaiveDate) -> bool {
    let start = item["start"].as_i64().unwrap_or(0);
    let end = item["end"].as_i64().unwrap_or(0);
    if item["all_day"].as_bool().unwrap_or(false) {
        let date = day
            .and_hms_opt(0, 0, 0)
            .expect("midnight exists")
            .and_utc()
            .timestamp();
        return start <= date && date < end.max(start + 86_400);
    }
    start < midnight(day + Duration::days(1)) && end.max(start + 1) > midnight(day)
}

fn midnight(day: NaiveDate) -> i64 {
    let naive = day.and_hms_opt(0, 0, 0).expect("midnight exists");
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|when| when.timestamp())
        .unwrap_or(0)
}

fn first_of_month(day: NaiveDate) -> NaiveDate {
    day.with_day(1).expect("every month has a first")
}

fn date_of(date: &glib::DateTime) -> NaiveDate {
    NaiveDate::from_ymd_opt(date.year(), date.month() as u32, date.day_of_month() as u32)
        .unwrap_or_else(|| Local::now().date_naive())
}

fn clock(unix: i64) -> String {
    Local
        .timestamp_opt(unix, 0)
        .single()
        .map(|when| when.format("%H:%M").to_string())
        .unwrap_or_default()
}

fn short_day(unix: i64) -> String {
    Local
        .timestamp_opt(unix, 0)
        .single()
        .map(|when| when.format("%-d %b").to_string())
        .unwrap_or_default()
}
