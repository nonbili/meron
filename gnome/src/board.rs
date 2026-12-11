//! The kanban board, as in Meron: one column per folder (unified, or of one
//! account), threads as cards, and the conversation opening beside the board
//! in the same tabbed reading pane the mail view uses.

use super::{FOLDERS, Folder, Target, Window, is_feeds, label, str_of};
use adw::prelude::*;
use gtk::{gio, glib};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Which threads a column shows: a folder, unified or of one account.
#[derive(Clone)]
pub struct ColumnSpec {
    /// (id, name); None for a unified column.
    account: Option<(String, String)>,
    folder: &'static Folder,
    /// An RSS account's column: its feeds, named after the account, as feed
    /// accounts have no folders.
    feeds: bool,
    /// A saved search: the column shows what it finds, and is named after it.
    query: Option<String>,
}

impl ColumnSpec {
    fn title(&self) -> String {
        if let Some(query) = &self.query {
            return query.clone();
        }
        match &self.account {
            None => format!("Unified {}", self.folder.label.to_lowercase()),
            Some((_, name)) if self.feeds => name.clone(),
            Some(_) => self.folder.label.to_string(),
        }
    }
    fn avatar_text(&self) -> String {
        match &self.account {
            None => "Unified".to_string(),
            Some((_, name)) => name.clone(),
        }
    }
}

struct Column {
    spec: ColumnSpec,
    widget: gtk::Box,
    list: gtk::ListBox,
    count: gtk::Label,
    threads: RefCell<Vec<Value>>,
    minimized: Cell<bool>,
    /// Loads started, and the latest one shown, so a slow load doesn't put
    /// older mail back over newer.
    loads_started: Cell<u64>,
    load_shown: Cell<u64>,
}

/// Column widths, as in Meron: its default, its limits, and the menu's step.
const COLUMN_WIDTH: i32 = 360;
const COLUMN_WIDTH_RANGE: (i32, i32) = (240, 700);
const COLUMN_WIDTH_STEP: i32 = 20;

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Unread,
    Starred,
}

pub struct Board {
    pub root: adw::ToolbarView,
    /// Its end holds the window buttons, unless the conversation or the side
    /// panel beside it does (see Window::sync_window_buttons).
    pub header: adw::HeaderBar,
    split: gtk::Paned,
    /// Whether the divider has had its first place; after that it stays
    /// where the user drags it.
    placed: Cell<bool>,
    pub reader_slot: adw::Bin,
    pub search: gtk::SearchEntry,
    /// The search with its options, and the one column it is limited to, if
    /// any ("Search in" among the options).
    search_field: super::search::SearchField,
    search_column: RefCell<Option<Rc<Column>>>,
    scope_choice: gtk::DropDown,
    columns_box: gtk::Box,
    add_button: gtk::MenuButton,
    add_list: gtk::ListBox,
    /// What each row of `add_list` adds; None for section headings.
    add_choices: RefCell<Vec<Option<ColumnSpec>>>,
    filters: [gtk::ToggleButton; 3],
    columns: RefCell<Vec<Rc<Column>>>,
    filter: Cell<Filter>,
    /// The board menu's settings: only threads with attachments, and the
    /// columns' width with the stepper that changes it.
    attachments_only: Cell<bool>,
    column_width: Cell<i32>,
    width_label: gtk::Label,
    menu_button: gtk::MenuButton,
    narrower: gtk::Button,
    wider: gtk::Button,
}

/// The board's menu, as in Meron's: the attachment filter, marking every
/// column read, adding a column, the columns' width, and the board's
/// settings. Returns the button and the width stepper's parts.
fn board_menu() -> (gtk::MenuButton, gtk::Label, gtk::Button, gtk::Button) {
    let filter = gio::Menu::new();
    filter.append(Some("Has Attachment"), Some("board.has-attachment"));
    let actions = gio::Menu::new();
    actions.append(
        Some("Mark All Columns as Read"),
        Some("board.mark-all-read"),
    );
    actions.append(Some("Add Column…"), Some("board.add-column"));
    let layout = gio::Menu::new();
    let width_item = gio::MenuItem::new(None, None);
    width_item.set_attribute_value("custom", Some(&"column-width".to_variant()));
    layout.append_item(&width_item);
    layout.append(
        Some("Lock Scroll While Dragging"),
        Some("board.lock-scroll"),
    );
    let settings = gio::Menu::new();
    settings.append_item(&super::panels::notice_item(
        "Board Settings…",
        "Board settings aren't available yet",
    ));
    let menu = gio::Menu::new();
    for section in [&filter, &actions, &layout, &settings] {
        menu.append_section(None, section);
    }

    // Column width with a − and + on either side of the value, in one row.
    let stepper = |icon: &str, tooltip: &str| {
        let button = gtk::Button::from_icon_name(icon);
        button.set_tooltip_text(Some(tooltip));
        button.add_css_class("flat");
        button.add_css_class("circular");
        button
    };
    let narrower = stepper("list-remove-symbolic", "Narrower Columns");
    let wider = stepper("list-add-symbolic", "Wider Columns");
    let width_label = gtk::Label::new(None);
    width_label.add_css_class("numeric");
    width_label.set_width_chars(7);
    let name = gtk::Label::builder()
        .label("Column Width")
        .xalign(0.0)
        .hexpand(true)
        .build();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.add_css_class("menu-stepper");
    row.append(&name);
    row.append(&narrower);
    row.append(&width_label);
    row.append(&wider);

    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    popover.add_child(&row, "column-width");
    let button = gtk::MenuButton::builder()
        .icon_name("view-more-horizontal-symbolic")
        .tooltip_text("Board Menu")
        .popover(&popover)
        .valign(gtk::Align::Center)
        .build();
    button.add_css_class("flat");
    (button, width_label, narrower, wider)
}

impl Board {
    fn save_sensitive(&self, column: bool) {
        let save = &self.search_field.options.save;
        save.set_sensitive(column);
        save.set_tooltip_text(Some(if column {
            "Add a column showing what this search finds"
        } else {
            "Pick a column under \"Search In\" first: a saved search lives in its folder"
        }));
    }

    /// Open or close the reading pane beside the columns. It first takes
    /// about 45% of the room, as in Meron.
    pub fn show_reader(&self, show: bool) {
        if show && !self.placed.get() && self.split.width() > 0 {
            self.split
                .set_position((self.split.width() as f64 * 0.55) as i32);
            self.placed.set(true);
        }
        self.reader_slot.set_visible(show);
    }

    pub fn shows_reader(&self) -> bool {
        self.reader_slot.is_visible()
    }

    pub fn new() -> Board {
        // Centered, as wide as the mail view's, so switching between the two
        // leaves it in place.
        let search_field = super::search::search_field("Search board");
        let search = search_field.entry.clone();
        search_field.options.save.set_visible(true);
        let search_width = adw::Clamp::builder()
            .maximum_size(super::SEARCH_WIDTH)
            .tightening_threshold(400)
            .child(&search_field.root)
            .build();
        let header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .title_widget(&search_width)
            .build();

        // Title row: the board's tile and name, then the filters.
        let tile = gtk::Image::from_icon_name("view-dual-symbolic");
        tile.add_css_class("board-tile");
        let name = label("Kanban board", &["title-3"]);
        name.set_hexpand(true);
        let filter_button = |icon: &str, text: &str| {
            gtk::ToggleButton::builder()
                .child(
                    &adw::ButtonContent::builder()
                        .icon_name(icon)
                        .label(text)
                        .build(),
                )
                .build()
        };
        let all = filter_button("mail-inbox-symbolic", "All");
        let unread = filter_button("mail-unread-symbolic", "Unread");
        let starred = filter_button("starred-symbolic", "Starred");
        unread.set_group(Some(&all));
        starred.set_group(Some(&all));
        all.set_active(true);
        let filters_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        filters_box.add_css_class("linked");
        filters_box.append(&all);
        filters_box.append(&unread);
        filters_box.append(&starred);
        // Next to the filters, as in Meron: what only the board offers.
        let (board_menu, width_label, narrower, wider) = board_menu();
        let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        title_row.add_css_class("board-title");
        title_row.append(&tile);
        title_row.append(&name);
        title_row.append(&filters_box);
        title_row.append(&board_menu);
        let menu_button = board_menu.clone();

        // The columns, side by side, with a place to add one at the end.
        let add_list = gtk::ListBox::new();
        add_list.add_css_class("navigation-sidebar");
        let add_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(420)
            .child(&add_list)
            .build();
        let add_button = gtk::MenuButton::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("Add Column")
            .popover(&gtk::Popover::builder().child(&add_scroll).build())
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .build();
        add_button.add_css_class("circular");
        let add_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        add_slot.add_css_class("kanban-add");
        add_slot.append(&add_button);
        add_button.set_vexpand(true);
        let columns_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        columns_box.add_css_class("board-columns");
        columns_box.append(&add_slot);
        let columns_scroll = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&columns_box)
            .build();

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.add_css_class("board");
        content.append(&title_row);
        content.append(&columns_scroll);

        // The conversation opens beside the board, so the columns stay in
        // view while reading. The divider between them can be dragged to
        // give either side more room.
        let reader_slot = adw::Bin::builder()
            .visible(false)
            .width_request(360)
            .build();
        let split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&content)
            .end_child(&reader_slot)
            // The columns scroll sideways, so they give way when room is
            // short; the conversation keeps its minimum width.
            .shrink_start_child(true)
            .shrink_end_child(false)
            .build();

        let root = adw::ToolbarView::new();
        root.add_top_bar(&header);
        root.set_content(Some(&split));
        root.set_top_bar_style(adw::ToolbarStyle::Flat);

        Board {
            root,
            header,
            split,
            placed: Cell::new(false),
            reader_slot,
            search,
            search_field,
            search_column: RefCell::default(),
            scope_choice: gtk::DropDown::from_strings(&["All Columns"]),
            columns_box,
            add_button,
            add_list,
            add_choices: RefCell::default(),
            filters: [all, unread, starred],
            columns: RefCell::default(),
            filter: Cell::new(Filter::All),
            attachments_only: Cell::new(false),
            column_width: Cell::new(COLUMN_WIDTH),
            width_label,
            menu_button,
            narrower,
            wider,
        }
    }
}

impl Window {
    /// Connect the board's controls; called once the window exists.
    pub(super) fn wire_board(self: &Rc<Self>) {
        for (button, filter) in
            self.board
                .filters
                .iter()
                .zip([Filter::All, Filter::Unread, Filter::Starred])
        {
            let w = self.clone();
            button.connect_toggled(move |button| {
                if button.is_active() {
                    w.board.filter.set(filter);
                    w.clone().load_board();
                }
            });
        }
        let w = self.clone();
        self.board
            .search
            .connect_search_changed(move |_| w.clone().load_board());
        self.wire_board_menu();
        self.wire_board_search();
        let w = self.clone();
        self.board.add_list.connect_row_activated(move |_, row| {
            let choice = w
                .board
                .add_choices
                .borrow()
                .get(row.index() as usize)
                .cloned()
                .flatten();
            if let Some(spec) = choice {
                w.board.add_button.popdown();
                let column = w.clone().add_column(spec);
                w.clone().load_column(column);
            }
        });
    }

    /// The board search's options, plus Meron's "Search in" (every column or
    /// one) and "Save Search as Column".
    fn wire_board_search(self: &Rc<Self>) {
        let field = &self.board.search_field;
        self.wire_search_options(field);
        let label = gtk::Label::builder()
            .label("Search In")
            .hexpand(true)
            .xalign(0.0)
            .build();
        field.options.scope.append(&label);
        field.options.scope.append(&self.board.scope_choice);

        // The choice lists the columns there are when the options open.
        let w = self.clone();
        field
            .options
            .button
            .popover()
            .expect("options have a popover")
            .connect_show(move |_| {
                let columns = w.board.columns.borrow();
                let mut names = vec!["All Columns".to_string()];
                names.extend(columns.iter().map(|column| column.spec.title()));
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let chosen = w.board.search_column.borrow().as_ref().and_then(|column| {
                    columns
                        .iter()
                        .position(|c| Rc::ptr_eq(c, column))
                        .map(|at| at as u32 + 1)
                });
                w.board
                    .scope_choice
                    .set_model(Some(&gtk::StringList::new(&names)));
                w.board.scope_choice.set_selected(chosen.unwrap_or(0));
            });
        let w = self.clone();
        self.board
            .scope_choice
            .connect_selected_notify(move |choice| {
                let column = match choice.selected() {
                    0 | gtk::INVALID_LIST_POSITION => None,
                    at => w.board.columns.borrow().get(at as usize - 1).cloned(),
                };
                let changed = match (w.board.search_column.borrow().as_ref(), column.as_ref()) {
                    (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
                    (a, b) => a.is_some() != b.is_some(),
                };
                w.board.save_sensitive(column.is_some());
                *w.board.search_column.borrow_mut() = column;
                if changed && !w.board.search.text().is_empty() {
                    w.clone().load_board();
                }
            });
        self.board.save_sensitive(false);

        // A saved search lives in one column's account and folder, as in Meron.
        let w = self.clone();
        field.options.save.connect_clicked(move |_| {
            let w = w.clone();
            glib::spawn_future_local(async move {
                let Some(column) = w.board.search_column.borrow().clone() else {
                    return;
                };
                let Some(query) = w
                    .built_query(&w.board.search_field)
                    .await
                    .filter(|q| !q.trim().is_empty())
                else {
                    return;
                };
                if let Some(popover) = w.board.search_field.options.button.popover() {
                    popover.popdown();
                }
                let mut spec = column.spec.clone();
                spec.query = Some(query);
                *w.board.search_column.borrow_mut() = None;
                w.board.search.set_text("");
                let added = w.clone().add_column(spec);
                w.clone().load_column(added);
            });
        });
    }

    /// The board menu's actions, as in Meron's: filter by attachments, mark
    /// every column read, add a column, and the columns' width.
    fn wire_board_menu(self: &Rc<Self>) {
        let actions = gio::SimpleActionGroup::new();

        let w = self.clone();
        let attachments =
            gio::SimpleAction::new_stateful("has-attachment", None, &false.to_variant());
        attachments.connect_activate(move |action, _| {
            let on = !action
                .state()
                .and_then(|s| s.get::<bool>())
                .unwrap_or(false);
            action.set_state(&on.to_variant());
            w.board.attachments_only.set(on);
            // As in Meron, the menu button shows that a filter in it is on.
            if on {
                w.board.menu_button.add_css_class("filter-on");
            } else {
                w.board.menu_button.remove_css_class("filter-on");
            }
            w.clone().load_board();
        });
        actions.add_action(&attachments);

        let w = self.clone();
        let read = gio::SimpleAction::new("mark-all-read", None);
        read.connect_activate(move |_, _| w.clone().mark_columns_read());
        actions.add_action(&read);

        let w = self.clone();
        let add = gio::SimpleAction::new("add-column", None);
        add.connect_activate(move |_, _| {
            // The "+" at the end of the row, scrolled into view.
            w.board.add_button.grab_focus();
            w.board.add_button.popup();
        });
        actions.add_action(&add);

        // Shown as a switch, as in Meron, though cards can't be dragged here.
        let w = self.clone();
        let lock = gio::SimpleAction::new_stateful("lock-scroll", None, &false.to_variant());
        lock.connect_activate(move |action, _| {
            let on = !action
                .state()
                .and_then(|s| s.get::<bool>())
                .unwrap_or(false);
            action.set_state(&on.to_variant());
            w.toasts
                .add_toast(adw::Toast::new("Dragging cards isn't available yet"));
        });
        actions.add_action(&lock);
        self.window.insert_action_group("board", Some(&actions));

        for (button, step) in [
            (&self.board.narrower, -COLUMN_WIDTH_STEP),
            (&self.board.wider, COLUMN_WIDTH_STEP),
        ] {
            let w = self.clone();
            button.connect_clicked(move |_| w.set_column_width(w.board.column_width.get() + step));
        }
        self.set_column_width(COLUMN_WIDTH);
    }

    fn set_column_width(&self, width: i32) {
        let width = width.clamp(COLUMN_WIDTH_RANGE.0, COLUMN_WIDTH_RANGE.1);
        self.board.column_width.set(width);
        self.board.width_label.set_label(&format!("{width} px"));
        self.board
            .narrower
            .set_sensitive(width > COLUMN_WIDTH_RANGE.0);
        self.board.wider.set_sensitive(width < COLUMN_WIDTH_RANGE.1);
        for column in self
            .board
            .columns
            .borrow()
            .iter()
            .filter(|c| !c.minimized.get())
        {
            column.widget.set_size_request(width, -1);
        }
    }

    /// Mark everything in every column read, the way Meron does per column:
    /// a feed account's items, an account's inbox, or a unified folder.
    fn mark_columns_read(self: Rc<Self>) {
        let calls: Vec<(&'static str, Value)> = self
            .board
            .columns
            .borrow()
            .iter()
            .filter_map(|column| match &column.spec.account {
                Some((id, _)) if column.spec.feeds => {
                    Some(("rss.markAllRead", json!({ "account": id })))
                }
                Some((id, _)) if column.spec.folder.role == "inbox" => Some((
                    "messages.markAllRead",
                    json!({ "account": id, "folder": "INBOX" }),
                )),
                Some(_) => None,
                None => Some((
                    "messages.markAllReadUnified",
                    json!({ "folder": column.spec.folder.role }),
                )),
            })
            .collect();
        glib::spawn_future_local(async move {
            for (method, params) in calls {
                if let Err(err) = self.core.call(method, params).await {
                    self.toasts.add_toast(adw::Toast::new(&err));
                }
            }
            self.toasts
                .add_toast(adw::Toast::new("All columns marked as read"));
            self.reload_quiet();
        });
    }

    /// Show the board, starting it like Meron's default board the first time:
    /// the unified inbox, then each account's inbox.
    pub(super) fn open_board(self: &Rc<Self>) {
        if self.board.columns.borrow().is_empty() {
            self.clone().add_column(ColumnSpec {
                account: None,
                folder: &FOLDERS[0],
                feeds: false,
                query: None,
            });
            let accounts = self.accounts.borrow().clone();
            for account in &accounts {
                let feeds = is_feeds(account);
                let account = (str_of(account, "id"), str_of(account, "display_name"));
                self.clone().add_column(ColumnSpec {
                    account: Some(account),
                    folder: &FOLDERS[0],
                    feeds,
                    query: None,
                });
            }
        }
        self.fill_add_choices();
        self.clone().load_board();
    }

    /// The "+" menu: every unified folder, then each mail account's folders,
    /// then the feed accounts, one column each.
    fn fill_add_choices(&self) {
        let list = &self.board.add_list;
        list.remove_all();
        let mut choices = Vec::new();
        let heading = |title: &str, choices: &mut Vec<Option<ColumnSpec>>| {
            let text = label(title, &["heading", "dim-label"]);
            list.append(
                &gtk::ListBoxRow::builder()
                    .child(&text)
                    .activatable(false)
                    .selectable(false)
                    .build(),
            );
            choices.push(None);
        };
        let choice = |icon: &str, spec: ColumnSpec, choices: &mut Vec<Option<ColumnSpec>>| {
            let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row_box.append(&gtk::Image::from_icon_name(icon));
            row_box.append(&label(&spec.title(), &[]));
            list.append(&gtk::ListBoxRow::builder().child(&row_box).build());
            choices.push(Some(spec));
        };
        heading("Unified", &mut choices);
        for folder in &FOLDERS {
            choice(
                folder.icon,
                ColumnSpec {
                    account: None,
                    folder,
                    feeds: false,
                    query: None,
                },
                &mut choices,
            );
        }
        let accounts = self.accounts.borrow();
        for account in accounts.iter().filter(|a| !is_feeds(a)) {
            let name = str_of(account, "display_name");
            heading(&name, &mut choices);
            for folder in &FOLDERS {
                let spec = ColumnSpec {
                    account: Some((str_of(account, "id"), name.clone())),
                    folder,
                    feeds: false,
                    query: None,
                };
                choice(folder.icon, spec, &mut choices);
            }
        }
        let feeds: Vec<_> = accounts.iter().filter(|a| is_feeds(a)).collect();
        if !feeds.is_empty() {
            heading("Feeds", &mut choices);
            for account in feeds {
                let account = (str_of(account, "id"), str_of(account, "display_name"));
                let spec = ColumnSpec {
                    account: Some(account),
                    folder: &FOLDERS[0],
                    feeds: true,
                    query: None,
                };
                choice("application-rss+xml-symbolic", spec, &mut choices);
            }
        }
        *self.board.add_choices.borrow_mut() = choices;
    }

    fn add_column(self: Rc<Self>, spec: ColumnSpec) -> Rc<Column> {
        let avatar = adw::Avatar::new(28, Some(&spec.avatar_text()), true);
        let title = label(&spec.title(), &["heading"]);
        title.set_hexpand(true);
        let count = gtk::Label::new(None);
        count.add_css_class("count-badge");
        count.set_valign(gtk::Align::Center);
        count.set_visible(false);
        let minimize = gtk::Button::from_icon_name("list-remove-symbolic");
        minimize.set_tooltip_text(Some("Minimize Column"));
        minimize.add_css_class("flat");
        minimize.add_css_class("circular");
        let remove = gtk::Button::with_label("Remove Column");
        remove.add_css_class("flat");
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text("Column Menu")
            .popover(&gtk::Popover::builder().child(&remove).build())
            .build();
        menu.add_css_class("flat");
        menu.add_css_class("circular");
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.add_css_class("kanban-head");
        head.append(&avatar);
        head.append(&title);
        head.append(&count);
        head.append(&minimize);
        head.append(&menu);

        let list = gtk::ListBox::new();
        list.add_css_class("kanban-list");
        let list_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("kanban-column");
        widget.set_size_request(self.board.column_width.get(), -1);
        widget.append(&head);
        widget.append(&list_scroll);

        let column = Rc::new(Column {
            spec,
            widget,
            list,
            count,
            threads: RefCell::default(),
            minimized: Cell::new(false),
            loads_started: Cell::new(0),
            load_shown: Cell::new(0),
        });
        // Before the "+" placeholder, which stays last.
        let after = self.board.columns.borrow().last().map(|c| c.widget.clone());
        self.board
            .columns_box
            .insert_child_after(&column.widget, after.as_ref());
        self.board.columns.borrow_mut().push(column.clone());
        self.clone().make_draggable(&column, &head);

        let w = self.clone();
        let c = column.clone();
        column.list.connect_row_activated(move |_, row| {
            let thread = c.threads.borrow().get(row.index() as usize).cloned();
            if let Some(thread) = thread {
                w.clone().open_thread(thread, Target::Current);
            }
        });
        let w = self.clone();
        let c = column.clone();
        super::on_double_click(&column.list, move |index| {
            let thread = c.threads.borrow().get(index).cloned();
            if let Some(thread) = thread {
                w.keep_thread(&str_of(&thread, "thread_id"));
            }
        });

        // Minimized, a column shrinks to a narrow strip with its avatar and
        // count, as in Meron.
        let c = column.clone();
        let parts = (title.clone(), menu.clone(), list_scroll.clone());
        let width = self.clone();
        minimize.connect_clicked(move |button| {
            let minimized = parts.2.is_visible();
            c.minimized.set(minimized);
            parts.0.set_visible(!minimized);
            parts.1.set_visible(!minimized);
            parts.2.set_visible(!minimized);
            c.widget.set_size_request(
                if minimized {
                    64
                } else {
                    width.board.column_width.get()
                },
                -1,
            );
            head.set_orientation(if minimized {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            });
            button.set_icon_name(if minimized {
                "list-add-symbolic"
            } else {
                "list-remove-symbolic"
            });
            button.set_tooltip_text(Some(if minimized {
                "Expand Column"
            } else {
                "Minimize Column"
            }));
        });

        let w = self.clone();
        let c = column.clone();
        remove.connect_clicked(move |_| {
            w.board.columns_box.remove(&c.widget);
            w.board
                .columns
                .borrow_mut()
                .retain(|other| !Rc::ptr_eq(other, &c));
        });
        column
    }

    /// Columns are reordered by dragging them by their header, as in Meron.
    /// The column dims while it is carried, and a line on the left or right
    /// of another column shows where it will land.
    fn make_draggable(self: Rc<Self>, column: &Rc<Column>, head: &gtk::Box) {
        // A column is known by its address while it is carried.
        let id = |column: &Rc<Column>| Rc::as_ptr(column) as usize as u64;
        let source = gtk::DragSource::new();
        source.set_actions(gtk::gdk::DragAction::MOVE);
        let carried = column.clone();
        source.connect_prepare(move |_, _, _| {
            Some(gtk::gdk::ContentProvider::for_value(
                &id(&carried).to_value(),
            ))
        });
        let carried = column.clone();
        source.connect_drag_begin(move |source, _| {
            let picture = gtk::WidgetPaintable::new(Some(&carried.widget));
            source.set_icon(Some(&picture), 24, 24);
            carried.widget.add_css_class("dragging");
        });
        let carried = column.clone();
        source.connect_drag_end(move |_, _, _| carried.widget.remove_css_class("dragging"));
        head.add_controller(source);

        let target = gtk::DropTarget::new(u64::static_type(), gtk::gdk::DragAction::MOVE);
        let landing = column.clone();
        let mark = move |x: f64| {
            let before = x < landing.widget.width() as f64 / 2.0;
            landing
                .widget
                .remove_css_class(if before { "drop-after" } else { "drop-before" });
            landing
                .widget
                .add_css_class(if before { "drop-before" } else { "drop-after" });
            gtk::gdk::DragAction::MOVE
        };
        let marked = mark.clone();
        target.connect_enter(move |_, x, _| marked(x));
        target.connect_motion(move |_, x, _| mark(x));
        let landing = column.clone();
        let unmark = move || {
            landing.widget.remove_css_class("drop-before");
            landing.widget.remove_css_class("drop-after");
        };
        let unmarked = unmark.clone();
        target.connect_leave(move |_| unmarked());
        let (w, landing) = (self.clone(), column.clone());
        target.connect_drop(move |_, value, x, _| {
            unmark();
            let Ok(carried) = value.get::<u64>() else {
                return false;
            };
            let mut columns = w.board.columns.borrow_mut();
            let Some(from) = columns.iter().position(|c| id(c) == carried) else {
                return false;
            };
            if Rc::ptr_eq(&columns[from], &landing) {
                return false;
            }
            let moved = columns.remove(from);
            let to = columns
                .iter()
                .position(|c| Rc::ptr_eq(c, &landing))
                .expect("the column dropped on is there");
            let to = if x < landing.widget.width() as f64 / 2.0 {
                to
            } else {
                to + 1
            };
            columns.insert(to, moved.clone());
            let previous = to.checked_sub(1).map(|at| columns[at].widget.clone());
            w.board
                .columns_box
                .reorder_child_after(&moved.widget, previous.as_ref());
            true
        });
        column.widget.add_controller(target);
    }

    pub(super) fn load_board(self: Rc<Self>) {
        let columns = self.board.columns.borrow().clone();
        for column in columns {
            self.clone().load_column(column);
        }
    }

    fn load_column(self: Rc<Self>, column: Rc<Column>) {
        let typed = self.board.search.text().to_string();
        let attachments = self.board.attachments_only.get();
        // The search applies to every column, or only the one it is limited to.
        let searched = self
            .board
            .search_column
            .borrow()
            .as_ref()
            .is_none_or(|c| Rc::ptr_eq(c, &column));
        let mut terms: Vec<&str> = Vec::new();
        terms.extend(column.spec.query.as_deref());
        if searched {
            terms.push(&typed);
        }
        if attachments {
            terms.push("has:attachment");
        }
        let query = terms.join(" ").trim().to_string();
        let filter = self.board.filter.get();
        let seq = column.loads_started.get() + 1;
        column.loads_started.set(seq);
        glib::spawn_future_local(async move {
            let params = json!({
                "limit": 50,
                "refresh": false,
                "query": query,
                "folder_role": column.spec.folder.role,
            });
            let threads: Vec<Value> = match self.core.call("messages.unifiedRecent", params).await {
                Ok(result) => result["threads"].as_array().cloned().unwrap_or_default(),
                Err(err) => {
                    self.toasts.add_toast(adw::Toast::new(&err));
                    return;
                }
            };
            let board = &self.board;
            if board.search.text() != typed
                || board.filter.get() != filter
                || board.attachments_only.get() != attachments
            {
                return;
            }
            if seq < column.load_shown.get() {
                return;
            }
            column.load_shown.set(seq);
            let threads: Vec<Value> = threads
                .into_iter()
                .filter(|t| {
                    column
                        .spec
                        .account
                        .as_ref()
                        .is_none_or(|(id, _)| str_of(t, "account_id") == *id)
                })
                .filter(|t| match filter {
                    Filter::All => true,
                    Filter::Unread => t["unread_count"].as_u64().unwrap_or(0) > 0,
                    Filter::Starred => {
                        t["starred"].as_bool().unwrap_or(false)
                            || t["has_starred_items"].as_bool().unwrap_or(false)
                    }
                })
                .collect();
            let unread: u64 = threads
                .iter()
                .map(|t| t["unread_count"].as_u64().unwrap_or(0))
                .sum();
            column.count.set_label(&unread.to_string());
            column.count.set_visible(unread > 0);
            let shown = column.threads.borrow().clone();
            self.clone().fill_list(&column.list, &shown, &threads);
            *column.threads.borrow_mut() = threads;
        });
    }
}
