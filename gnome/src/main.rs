//! Meron as a native GNOME app: GTK 4 and libadwaita,
//! driving the same meron-core the desktop app uses.
//!
//! Laid out like Meron: a strip of mailbox icons, the threads, and the reading
//! pane with tabs (the current conversation, others opened on their own, and
//! messages being written). Dressed the way Meron makes mail feel easy: a big
//! search bar, a Compose button you can't miss, lively rows with colorful
//! avatars, and the conversation as cards you read in place. Every widget is a
//! stock GTK or libadwaita one; a little CSS only adjusts spacing and tints.

mod accounts;
mod arrival;
mod attachments;
mod board;
mod compose;
mod core;
mod folders;
mod panels;
mod readable;
mod reader;
mod search;
mod sign_in;
mod style;
mod window_state;

use adw::prelude::*;
use arrival::Alert;
use core::{Core, Profile};
use gtk::{gio, glib};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use webkit::prelude::*;
use window_state::WindowState;

/// Development builds get an ID and a profile of their own, as in the desktop
/// app, so they run next to the installed app without touching real mail.
const APP_ID: &str = if cfg!(debug_assertions) {
    "jp.nonbili.meron.gnome.Devel"
} else {
    "jp.nonbili.meron.gnome"
};
const PROFILE: &str = if cfg!(debug_assertions) {
    "meron-dev"
} else {
    "meron"
};
/// The app's name where people see it: in notifications, and to the other
/// Meron apps waiting for the accounts.
pub const APP_NAME: &str = "Meron GNOME";
/// Meron's app icon, as installed into the icon theme with the app.
const ICON_NAME: &str = "jp.nonbili.meron";

/// The widest a conversation's cards get, for comfortable reading.
const READABLE_WIDTH: i32 = 820;
/// The search field's width at most, centered in the header bar: 36rem, as in
/// Meron.
const SEARCH_WIDTH: i32 = 576;

fn main() -> glib::ExitCode {
    gio::resources_register_include!("meron.gresource").expect("bundled resources register");
    // GNOME Shell takes GTK's own notifications only from apps it finds a
    // desktop entry for; run from a build, there is none, so go through the
    // freedesktop service, which needs no entry.
    if std::env::var_os("GNOTIFICATION_BACKEND").is_none() && !has_desktop_entry() {
        // SAFETY: still single-threaded; nothing else reads the environment yet.
        unsafe { std::env::set_var("GNOTIFICATION_BACKEND", "freedesktop") };
    }
    glib::set_application_name(APP_NAME);
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| style::load());
    app.connect_activate(|app| {
        // Started again: the open window comes forward instead of a second one.
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let profile = Profile::named(&std::env::var("MERON_PROFILE").unwrap_or(PROFILE.into()));
        match Core::start(profile) {
            Ok(core) => Window::build(app, core),
            Err(err) => eprintln!("meron-gnome: cannot start meron-core: {err}"),
        }
    });
    app.run()
}

/// Which threads the middle pane shows.
#[derive(Clone, PartialEq)]
enum Mailbox {
    Unified,
    /// `feeds` for an RSS account, which has no folders.
    Account {
        id: String,
        name: String,
        feeds: bool,
    },
}

struct Window {
    core: Arc<Core>,
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    accounts: RefCell<Vec<Value>>,
    threads: RefCell<Vec<Value>>,
    mailbox: RefCell<Mailbox>,
    open_thread_id: RefCell<Option<String>>,

    mailboxes: gtk::ListBox,
    mailbox_title: gtk::Label,
    heading: gtk::Stack,
    feeds_title: gtk::Label,
    /// What of the mailbox is shown, and the switcher's rows: a folder or,
    /// for a path step no folder stands at, a heading.
    folder: RefCell<Shown>,
    folder_list: gtk::ListBox,
    folder_filter: gtk::SearchEntry,
    folder_rows: Rc<RefCell<Vec<FolderRow>>>,
    /// The account whose own folders the switcher lists, and them as the
    /// core last gave them: unchanged, the rows aren't drawn again.
    account_folders: RefCell<Option<(String, Vec<Value>)>>,
    search: gtk::SearchEntry,
    thread_stack: gtk::Stack,
    thread_list: gtk::ListBox,
    thread_empty: adw::StatusPage,
    inner: adw::NavigationSplitView,
    tabs: adw::TabView,
    /// The tab following the selection in a list, while there is one: it
    /// shows whatever is picked there, and turns into a kept tab on a double
    /// click or "Keep Open". Its title is in italics (see mark_preview_tab).
    current_tab: RefCell<Option<adw::TabPage>>,
    /// The thread that tab shows once loaded, and one waiting to be kept as
    /// soon as it is (a double click lands before the conversation does).
    current_shows: RefCell<Option<String>>,
    keep_pending: RefCell<Option<String>>,
    tab_bar: adw::TabBar,
    /// The tabs, or a placeholder in the mail view when none is open.
    reader_stack: gtk::Stack,
    views: gtk::Stack,
    reader_view: adw::ToolbarView,
    reader_page: adw::NavigationPage,

    /// The mail search with its options, and whether it looks in every
    /// folder rather than the one shown.
    mail_search: search::SearchField,
    search_all: Cell<bool>,
    /// The mail view's header bar, over the list and the reading pane.
    mail_header: adw::HeaderBar,
    board: board::Board,
    /// The side panel on the right, and what it shows ("" when closed).
    side: adw::OverlaySplitView,
    panels: panels::Panels,
    panel_action: gio::SimpleAction,
    /// The view the full calendar took the place of, and its row in the
    /// strip.
    before_calendar: RefCell<String>,
    before_calendar_row: Cell<i32>,
    calendar_button: gtk::ToggleButton,
    /// Thread list loads started, and the latest one shown: a load that
    /// comes back after a later one was shown has older mail.
    loads_started: Cell<u64>,
    load_shown: Cell<u64>,
    /// The latest load that asked the servers, and the account and folder
    /// whose first sync the list's spinner waits on.
    fetch_started: Cell<u64>,
    awaiting_sync: RefCell<Option<(String, String)>>,
    /// A redraw for changes in the store is waiting to run.
    redraw_queued: Cell<bool>,
    /// Badge counts asked for, and the latest shown: the list and
    /// `load_badges` both count, and an older count mustn't win.
    badges_started: Cell<u64>,
    badges_shown: Cell<u64>,
}

/// Rows of the icon strip before the account avatars.
const RAIL_MAIL: i32 = 0;
const RAIL_BOARD: i32 = 1;
const RAIL_FIXED: usize = 2;

/// More folders than this, and the switcher offers a filter.
const FOLDER_FILTER_FROM: usize = 8;

/// A folder every account can have, found by its role in each account (feeds
/// only have an inbox).
#[derive(PartialEq)]
struct Folder {
    role: &'static str,
    label: &'static str,
    icon: &'static str,
}

const FOLDERS: [Folder; 6] = [
    Folder {
        role: "inbox",
        label: "Inbox",
        icon: "mail-unread-symbolic",
    },
    Folder {
        role: "sent",
        label: "Sent",
        icon: "mail-send-symbolic",
    },
    Folder {
        role: "drafts",
        label: "Drafts",
        icon: "document-edit-symbolic",
    },
    Folder {
        role: "archive",
        label: "Archive",
        icon: "folder-symbolic",
    },
    Folder {
        role: "junk",
        label: "Junk",
        icon: "mail-mark-junk-symbolic",
    },
    Folder {
        role: "trash",
        label: "Trash",
        icon: "user-trash-symbolic",
    },
];

/// What the middle pane shows of the mailbox: a folder every account has,
/// by role, or one of the selected account's own.
#[derive(Clone, PartialEq)]
enum Shown {
    Role(&'static Folder),
    Own { name: String, leaf: String },
}

impl Shown {
    fn label(&self) -> &str {
        match self {
            Shown::Role(folder) => folder.label,
            Shown::Own { leaf, .. } => leaf,
        }
    }

    fn icon(&self) -> &'static str {
        match self {
            Shown::Role(folder) => folder.icon,
            Shown::Own { .. } => "folder-symbolic",
        }
    }

    fn is_inbox(&self) -> bool {
        *self == Shown::Role(&FOLDERS[0])
    }
}

/// A row of the folder switcher: what picking it shows (nothing for a
/// heading), and the text the filter matches.
struct FolderRow {
    shown: Option<Shown>,
    path: String,
    depth: usize,
    /// Left by the filter (see folders::filtered).
    visible: bool,
}

/// Apply the switcher's filter to its rows.
fn filter_folders(rows: &RefCell<Vec<FolderRow>>, needle: &str) {
    let mut rows = rows.borrow_mut();
    let keys: Vec<(usize, &str, bool)> = rows
        .iter()
        .map(|row| (row.depth, row.path.as_str(), row.shown.is_some()))
        .collect();
    let visible = folders::filtered(&keys, needle);
    for (row, visible) in rows.iter_mut().zip(visible) {
        row.visible = visible;
    }
}

/// Where an opened conversation goes: the "Current" tab, or a tab of its own.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    Current,
    NewTab,
}

impl Window {
    fn build(app: &adw::Application, core: Arc<Core>) {
        // Left: a slim strip of icons, as in Meron. Compose on top, then one
        // icon per mailbox (names in tooltips), the calendar at the bottom.
        let compose = gtk::Button::from_icon_name("document-edit-symbolic");
        compose.set_tooltip_text(Some("New Message (Ctrl+N)"));
        compose.set_action_name(Some("win.compose"));
        compose.set_halign(gtk::Align::Center);
        // Plain: the strip highlights the open view, not an action.
        compose.add_css_class("flat");
        compose.add_css_class("compose");
        let mailboxes = gtk::ListBox::new();
        mailboxes.add_css_class("navigation-sidebar");
        mailboxes.add_css_class("rail-list");
        // Mail, the board and the full calendar are one choice: the strip's
        // calendar button stays pressed while the calendar is open.
        let calendar = gtk::ToggleButton::builder()
            .icon_name("x-office-calendar-symbolic")
            .build();
        calendar.set_tooltip_text(Some("Calendar"));
        calendar.set_halign(gtk::Align::Center);
        calendar.add_css_class("rail-button");
        calendar.add_css_class("flat");
        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer.set_vexpand(true);
        let rail_content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        rail_content.append(&compose);
        rail_content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        rail_content.append(&mailboxes);
        rail_content.append(&spacer);
        rail_content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        rail_content.append(&calendar);
        // The strip's header bar carries Meron's icon, keeps the strip's top in
        // line with the panes' header bars, and holds the window buttons when
        // they sit on the left.
        let logo = gtk::Image::from_icon_name(ICON_NAME);
        // 20 px, as Meron draws it in its title bar on Linux.
        logo.set_pixel_size(20);
        logo.set_tooltip_text(Some("Meron"));
        let rail_header = adw::HeaderBar::builder()
            .show_end_title_buttons(false)
            .title_widget(&logo)
            .build();
        let rail = adw::ToolbarView::new();
        rail.add_css_class("rail");
        rail.add_top_bar(&rail_header);
        rail.set_content(Some(&rail_content));

        // Middle: the search bar on top of the mailbox name and its threads.
        let mail_search = search::search_field("Search messages");
        let search = mail_search.entry.clone();
        let thread_list = gtk::ListBox::new();
        thread_list.add_css_class("thread-list");
        let thread_empty = adw::StatusPage::builder()
            .icon_name("mail-inbox-symbolic")
            .title("No Messages")
            .build();
        thread_empty.add_css_class("compact");
        let loading = adw::Spinner::new();
        loading.set_size_request(32, 32);
        loading.set_halign(gtk::Align::Center);
        loading.set_valign(gtk::Align::Center);
        let thread_stack = gtk::Stack::new();
        thread_stack.add_css_class("thread-pane");
        thread_stack.add_named(&loading, Some("loading"));
        thread_stack.add_named(&scrolled(&thread_list), Some("list"));
        thread_stack.add_named(&thread_empty, Some("empty"));
        // The heading doubles as the folder switcher, as in Meron: "Unified
        // inbox ▾" opens the folders, unified or of the selected account.
        let mailbox_title = label("Unified inbox", &["title-4"]);
        let folder_list = gtk::ListBox::new();
        folder_list.add_css_class("navigation-sidebar");
        folder_list.add_css_class("folder-list");
        // A long list of folders gets a filter, as in Meron.
        let folder_filter = gtk::SearchEntry::builder()
            .placeholder_text("Filter Folders")
            .visible(false)
            .build();
        folder_filter.add_css_class("folder-filter");
        let folder_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .max_content_height(420)
            .child(&folder_list)
            .build();
        let folder_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        folder_box.append(&folder_filter);
        folder_box.append(&folder_scroll);
        let folder_popover = gtk::Popover::builder().child(&folder_box).build();
        let folder_rows: Rc<RefCell<Vec<FolderRow>>> = Rc::default();
        let rows = folder_rows.clone();
        folder_list.set_filter_func(move |row| {
            rows.borrow()
                .get(row.index() as usize)
                .is_some_and(|row| row.visible)
        });
        let rows = folder_rows.clone();
        let filtered = folder_list.clone();
        folder_filter.connect_search_changed(move |entry| {
            filter_folders(&rows, &entry.text());
            filtered.invalidate_filter();
        });
        let cleared = folder_filter.clone();
        folder_popover.connect_closed(move |_| cleared.set_text(""));
        let focused = folder_filter.clone();
        folder_popover.connect_show(move |_| {
            if focused.is_visible() {
                focused.grab_focus();
            }
        });
        let title_content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        title_content.append(&mailbox_title);
        title_content.append(&gtk::Image::from_icon_name("pan-down-symbolic"));
        let folder_button = gtk::MenuButton::builder()
            .child(&title_content)
            .popover(&folder_popover)
            .halign(gtk::Align::Start)
            .tooltip_text("Switch Folder")
            .build();
        folder_button.add_css_class("flat");
        folder_button.add_css_class("mailbox-title");
        // A feed account has no folders, so its heading is just its name.
        let feeds_title = label("", &["title-4"]);
        feeds_title.add_css_class("feeds-title");
        let heading = gtk::Stack::builder()
            .hhomogeneous(false)
            .vhomogeneous(false)
            .build();
        heading.add_named(&folder_button, Some("folders"));
        heading.add_named(&feeds_title, Some("feeds"));
        let thread_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        thread_column.add_css_class("thread-pane");
        thread_column.append(&heading);
        thread_column.append(&thread_stack);
        let thread_view = adw::ToolbarView::new();
        thread_view.set_content(Some(&thread_column));
        let thread_page = adw::NavigationPage::builder()
            .title("Inbox")
            .child(&thread_view)
            .build();

        // Right: tabs, as in Meron. "Current" shows the conversation picked in
        // the list; other tabs hold conversations opened on their own, full
        // posts, and messages being written, so the app stays usable while
        // composing. Every tab holds something and can be closed; with none
        // open, the mail view shows a placeholder instead.
        let tabs = adw::TabView::new();
        let reader_stack = gtk::Stack::new();
        reader_stack.add_named(&tabs, Some("tabs"));
        reader_stack.add_named(&placeholder(), Some("empty"));
        reader_stack.set_visible_child_name("empty");
        // As in other GNOME apps, the tabs fill their own row below the
        // header bar. Every open tab shows, even a single one, so tabs never
        // appear out of nowhere; with none open, the row goes.
        let tab_bar = adw::TabBar::builder()
            .view(&tabs)
            .autohide(false)
            .visible(false)
            .build();
        let back = gtk::Button::from_icon_name("go-previous-symbolic");
        back.set_tooltip_text(Some("Back"));
        // At the top right, as in Meron: Contacts, the calendar and Tasks in
        // the side panel, and the main menu.
        let menu = main_menu();
        let reader_tools = tools(&menu, true);
        // One header bar over the list and the reading pane, as the board
        // has, with the search centered in it as in Meron.
        let search_width = adw::Clamp::builder()
            .maximum_size(SEARCH_WIDTH)
            .tightening_threshold(400)
            .child(&mail_search.root)
            .build();
        let mail_header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .title_widget(&search_width)
            .build();
        mail_header.pack_start(&back);
        mail_header.pack_end(&reader_tools);
        let reader_view = adw::ToolbarView::new();
        reader_view.add_top_bar(&tab_bar);
        reader_view.set_content(Some(&reader_stack));
        let reader_page = adw::NavigationPage::builder()
            .title("Message")
            .child(&reader_view)
            .build();

        let inner = adw::NavigationSplitView::builder()
            .sidebar(&thread_page)
            .content(&reader_page)
            .min_sidebar_width(320.0)
            .max_sidebar_width(440.0)
            .sidebar_width_fraction(0.4)
            .build();
        // The back button only shows when the panes are folded into one and
        // the conversation is the one shown.
        let sync_back = {
            let back = back.clone();
            move |split: &adw::NavigationSplitView| {
                back.set_visible(split.is_collapsed() && split.shows_content())
            }
        };
        sync_back(&inner);
        let sync = sync_back.clone();
        inner.connect_collapsed_notify(move |split| sync(split));
        inner.connect_show_content_notify(move |split| sync_back(split));
        let folding = inner.clone();
        back.connect_clicked(move |_| folding.set_show_content(false));

        // The mail view, the kanban board and the full calendar share the
        // space beside the strip; each has the buttons at its top right.
        let board = board::Board::new();
        board.header.pack_end(&tools(&menu, false));
        let panels = panels::Panels::new();
        panels.full_header.pack_end(&tools(&menu, false));
        panels.full_header.pack_end(&panels.full_actions);
        // Sized by the view on screen only, so a hidden board doesn't keep a
        // narrow window from fitting.
        let views = gtk::Stack::builder()
            .hexpand(true)
            .hhomogeneous(false)
            .build();
        let mail_view = adw::ToolbarView::new();
        mail_view.add_top_bar(&mail_header);
        mail_view.set_content(Some(&resizable(&inner, &thread_page)));
        views.add_named(&mail_view, Some("mail"));
        views.add_named(&board.root, Some("board"));
        views.add_named(&panels.full, Some("calendar"));

        // The side panel opens to the right of whatever is shown, as in Meron.
        let side = adw::OverlaySplitView::builder()
            .content(&views)
            .sidebar(&panels.stack)
            .sidebar_position(gtk::PackType::End)
            .show_sidebar(false)
            // Open or closed stays as the user left it when the window
            // narrows or widens.
            .pin_sidebar(true)
            .min_sidebar_width(panels::PANEL_WIDTH)
            .max_sidebar_width(panels::PANEL_WIDTH)
            .build();

        let panes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        panes.append(&rail);
        panes.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        panes.append(&side);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&panes));

        // While another Meron app has the accounts open, the core waits for
        // it to quit; the window says so instead of loading forever, and can
        // ask that app to quit, which may be running with no window.
        let waiting = adw::StatusPage::builder()
            .icon_name("window-new-symbolic")
            .build();
        let cancel = gtk::Button::builder()
            .label("Cancel")
            .css_classes(["pill"])
            .build();
        let quit_other = gtk::Button::builder()
            .css_classes(["pill", "suggested-action"])
            .build();
        let choices = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        choices.set_halign(gtk::Align::Center);
        choices.append(&cancel);
        choices.append(&quit_other);
        waiting.set_child(Some(&choices));
        let screens = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build();
        screens.add_named(&toasts, Some("app"));
        screens.add_named(&waiting, Some("waiting"));
        // For what the waiting page has to say, the app's own being hidden.
        let notices = adw::ToastOverlay::new();
        notices.set_child(Some(&screens));

        let state_path = core.profile.window_state.clone();
        let state = WindowState::load(&state_path);
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Meron")
            .default_width(state.width)
            .default_height(state.height)
            .maximized(state.maximised)
            .width_request(window_state::MIN_WIDTH)
            .height_request(window_state::MIN_HEIGHT)
            .content(&notices)
            .build();
        window_state::track(&window, state, state_path);
        let closing = window.clone();
        cancel.connect_clicked(move |_| closing.close());
        let (asker, shown) = (core.clone(), notices.clone());
        quit_other.connect_clicked(move |button| {
            // Stays off on success: the other app quits, and `ready` follows.
            button.set_sensitive(false);
            let (asker, button, shown) = (asker.clone(), button.clone(), shown.clone());
            glib::spawn_future_local(async move {
                if asker.call("store.askOtherToQuit", json!({})).await.is_err() {
                    shown.add_toast(adw::Toast::new(
                        "The other app couldn't be asked to quit. Please quit it yourself.",
                    ));
                    button.set_sensitive(true);
                }
            });
        });

        // Below Meron's width for it, the side panel slides over the rest
        // instead of standing beside it.
        let medium = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            1100.0,
            adw::LengthUnit::Sp,
        ));
        medium.add_setter(&side, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(medium);
        // Narrow windows fold the two panes into one navigation stack, as
        // GNOME's own mail and chat apps do; the icon strip stays.
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            700.0,
            adw::LengthUnit::Sp,
        ));
        narrow.add_setter(&inner, "collapsed", Some(&true.to_value()));
        narrow.add_setter(&side, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(narrow);

        let panel_action = gio::SimpleAction::new_stateful(
            "panel",
            Some(glib::VariantTy::STRING),
            &"".to_variant(),
        );
        let this = Rc::new(Window {
            core,
            window: window.clone(),
            toasts,
            accounts: RefCell::default(),
            threads: RefCell::default(),
            mailbox: RefCell::new(Mailbox::Unified),
            open_thread_id: RefCell::default(),
            mailboxes,
            mailbox_title,
            heading,
            feeds_title,
            folder: RefCell::new(Shown::Role(&FOLDERS[0])),
            folder_list: folder_list.clone(),
            folder_filter,
            folder_rows,
            account_folders: RefCell::default(),
            search,
            thread_stack,
            thread_list,
            thread_empty,
            inner,
            tabs,
            current_tab: RefCell::default(),
            current_shows: RefCell::default(),
            keep_pending: RefCell::default(),
            tab_bar,
            reader_stack,
            views,
            reader_view,
            reader_page,
            mail_header,
            mail_search,
            search_all: Cell::new(false),
            board,
            side,
            panels,
            panel_action,
            before_calendar: RefCell::new("mail".into()),
            before_calendar_row: Cell::new(RAIL_MAIL),
            calendar_button: calendar.clone(),
            loads_started: Cell::new(0),
            fetch_started: Cell::new(0),
            awaiting_sync: RefCell::default(),
            load_shown: Cell::new(0),
            redraw_queued: Cell::new(false),
            badges_started: Cell::new(0),
            badges_shown: Cell::new(0),
        });
        this.wire_board();
        this.wire_mail_search();
        this.wire_panels();
        this.add_actions();

        let events = this.core.events.clone();
        let quitting = window.clone();
        let w = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            while let Ok((event, detail)) = events.recv().await {
                match event.as_str() {
                    "core.inUse" => {
                        let app = detail["app"]
                            .as_str()
                            .map(str::trim)
                            .filter(|app| !app.is_empty());
                        waiting.set_title(&match app {
                            Some(app) => format!("{app} is already running"),
                            None => "Another Meron app is already running".to_string(),
                        });
                        waiting.set_description(Some(&match app {
                            Some(app) => format!(
                                "Only one Meron app can use your accounts at a time. Quit {app} to continue."
                            ),
                            None => "Only one Meron app can use your accounts at a time. Quit it to continue."
                                .to_string(),
                        }));
                        quit_other.set_label(&match app {
                            Some(app) => format!("Quit {app}"),
                            None => "Quit the Other App".to_string(),
                        });
                        screens.set_visible_child_name("waiting");
                    }
                    // Another Meron app waits for the accounts, and was told
                    // there to have this one quit.
                    "app.quitRequested" => quitting.close(),
                    "ready" | "core.fatal" => screens.set_visible_child_name("app"),
                    "mail.newMessages" => {
                        if let Some(w) = w.upgrade() {
                            w.new_mail(&detail);
                        }
                    }
                    // Flags changed elsewhere (read on another device, a
                    // rule moved mail): redraw from the store.
                    "mail.synced" => {
                        if let Some(w) = w.upgrade() {
                            w.mail_changed();
                        }
                    }
                    "mail.syncError" => {
                        if let Some(w) = w.upgrade() {
                            w.sync_failed(&detail);
                        }
                    }
                    _ => {}
                }
            }
        });

        let w = this.clone();
        this.mailboxes.connect_row_activated(move |_, row| {
            let mailbox = match row.index() {
                RAIL_BOARD => {
                    w.show_board(true);
                    return;
                }
                RAIL_MAIL => Mailbox::Unified,
                index => {
                    let accounts = w.accounts.borrow();
                    let Some(account) = accounts.get(index as usize - RAIL_FIXED) else {
                        return;
                    };
                    Mailbox::Account {
                        id: str_of(account, "id"),
                        name: str_of(account, "display_name"),
                        feeds: is_feeds(account),
                    }
                }
            };
            w.show_board(false);
            // One account's own folder means nothing in another: go back to
            // its Inbox. A folder every account has stays chosen.
            if *w.mailbox.borrow() != mailbox {
                let mut folder = w.folder.borrow_mut();
                if matches!(*folder, Shown::Own { .. }) {
                    *folder = Shown::Role(&FOLDERS[0]);
                }
            }
            *w.mailbox.borrow_mut() = mailbox;
            w.account_folders.replace(None);
            w.render_folders();
            w.inner.set_show_content(false);
            // What is stored shows at once; new items follow from the servers.
            w.clone().load_threads(Load::Show);
            w.clone().load_threads(Load::Fetch);
        });

        let w = this.clone();
        folder_list.connect_row_activated(move |_, row| {
            let picked = w
                .folder_rows
                .borrow()
                .get(row.index() as usize)
                .and_then(|row| row.shown.clone());
            let Some(picked) = picked else { return };
            *w.folder.borrow_mut() = picked;
            folder_popover.popdown();
            // A folder not opened before has yet to be fetched.
            w.clone().load_threads(Load::Show);
            w.clone().load_threads(Load::Fetch);
        });
        this.render_folders();

        let w = this.clone();
        this.thread_list.connect_row_activated(move |_, row| {
            let thread = w.threads.borrow().get(row.index() as usize).cloned();
            if let Some(thread) = thread {
                w.clone().open_thread(thread, Target::Current);
            }
        });
        let w = this.clone();
        on_double_click(&this.thread_list, move |index| {
            let thread = w.threads.borrow().get(index).cloned();
            if let Some(thread) = thread {
                w.keep_thread(&str_of(&thread, "thread_id"));
            }
        });
        let w = this.clone();
        this.tabs
            .connect_page_reordered(move |_, _, _| w.mark_preview_tab());
        // Double-clicking the italic tab keeps it, as in VS Code and as a
        // double click in the list does. Elsewhere on the tab row a double
        // click still maximizes the window, as on any GNOME title bar.
        let w = this.clone();
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let bar = this.tab_bar.clone();
        click.connect_pressed(move |gesture, presses, x, y| {
            if presses != 2 {
                return;
            }
            let mut hit = bar.pick(x, y, gtk::PickFlags::DEFAULT);
            while let Some(widget) = hit {
                if widget.css_name() == "tab" {
                    if widget.has_css_class("preview") {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        w.keep_current();
                    }
                    return;
                }
                hit = widget.parent();
            }
        });
        this.tab_bar.add_controller(click);

        // Closing Current also lets go of the conversation picked in the list.
        let w = this.clone();
        this.tabs.connect_close_page(move |_, page| {
            if w.current_tab.borrow().as_ref() == Some(page) {
                w.current_tab.replace(None);
                w.current_shows.replace(None);
                *w.open_thread_id.borrow_mut() = None;
                w.thread_list.unselect_all();
            }
            glib::Propagation::Proceed
        });
        // With the last tab closed, the pane has nothing to show: the mail
        // view shows its placeholder, and on the board the pane closes.
        let w = this.clone();
        this.tabs.connect_n_pages_notify(move |tabs| {
            let empty = tabs.n_pages() == 0;
            w.reader_stack
                .set_visible_child_name(if empty { "empty" } else { "tabs" });
            w.tab_bar.set_visible(!empty);
            if empty {
                w.inner.set_show_content(false);
                w.board.show_reader(false);
            }
        });

        let w = this.clone();
        this.search
            .connect_search_changed(move |_| w.clone().load_threads(Load::Show));

        // Pressing the calendar again while it is open keeps it open, like
        // picking the mailbox already shown.
        let w = this.clone();
        calendar.connect_clicked(move |button| {
            if button.is_active() {
                w.open_full_calendar();
            } else {
                button.set_active(true);
            }
        });
        let w = this.clone();
        this.views
            .connect_visible_child_name_notify(move |_| w.sync_rail());

        // Ctrl+F jumps to search, as in a browser mail client.
        let search_key = gtk::ShortcutController::new();
        let w = this.clone();
        search_key.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<Control>f"),
            Some(gtk::CallbackAction::new(move |_, _| {
                if w.on_board() {
                    w.board.search.grab_focus();
                } else {
                    w.search.grab_focus();
                }
                glib::Propagation::Stop
            })),
        ));
        window.add_controller(search_key);

        // Mail and the board are there from the first frame, mail chosen; the
        // accounts join once the core has listed them.
        this.render_mailboxes(&Value::Null);
        window.present();
        this.clone().load_accounts();
    }

    fn load_accounts(self: Rc<Self>) {
        glib::spawn_future_local(async move {
            let accounts = match self.core.call("account.list", json!({})).await {
                Ok(result) => result["accounts"].as_array().cloned().unwrap_or_default(),
                Err(err) => {
                    eprintln!("meron-gnome: account.list: {err}");
                    Vec::new()
                }
            };
            *self.accounts.borrow_mut() = accounts;
            self.render_mailboxes(&Value::Null);
            self.mailboxes
                .select_row(self.mailboxes.row_at_index(0).as_ref());
            // Show what is stored right away, then fetch what is new.
            self.clone().load_threads(Load::Show);
            self.load_threads(Load::Fetch);
        });
    }

    /// The mailbox icons, each with its unread count as a badge.
    /// `unreads` holds each account's unread count in its inbox, as
    /// `messages.unifiedRecent` reports it.
    fn render_mailboxes(&self, unreads: &Value) {
        let selected = self
            .mailboxes
            .selected_row()
            .map(|row| row.index())
            .unwrap_or(0);
        let focused = self
            .mailboxes
            .focus_child()
            .and_downcast::<gtk::ListBoxRow>()
            .map(|row| row.index());
        let unread_in = |account: Option<&str>| -> u64 {
            match account {
                Some(id) => unreads[id].as_u64().unwrap_or(0),
                None => unreads
                    .as_object()
                    .map(|all| all.values().filter_map(Value::as_u64).sum())
                    .unwrap_or(0),
            }
        };
        self.mailboxes.remove_all();
        let inbox_icon = gtk::Image::from_icon_name("mail-unread-symbolic");
        inbox_icon.set_pixel_size(20);
        self.mailboxes
            .append(&mailbox_row(&inbox_icon, "Unified inbox", unread_in(None)));
        let board_icon = gtk::Image::from_icon_name("view-dual-symbolic");
        board_icon.set_pixel_size(20);
        self.mailboxes
            .append(&mailbox_row(&board_icon, "Kanban board", 0));
        for account in self.accounts.borrow().iter() {
            let name = str_of(account, "display_name");
            let avatar = adw::Avatar::new(36, Some(&name), true);
            // The account's photo, where it has one.
            let photo = str_of(account, "avatar_url");
            if let Some(texture) = photo
                .strip_prefix("/media/")
                .and_then(|key| self.core.profile.media_file(key))
                .and_then(|file| gtk::gdk::Texture::from_filename(file).ok())
            {
                avatar.set_custom_image(Some(&texture));
            }
            self.mailboxes.append(&mailbox_row(
                &avatar,
                &name,
                unread_in(Some(&str_of(account, "id"))),
            ));
        }
        // While the calendar is open, no mailbox is the chosen one.
        if !self.on_calendar() {
            self.mailboxes
                .select_row(self.mailboxes.row_at_index(selected).as_ref());
        }
        if let Some(row) = focused.and_then(|index| self.mailboxes.row_at_index(index)) {
            row.grab_focus();
        }
    }

    /// Fill the middle pane.
    /// The mail search's options, plus Meron's "Search in": the folder shown
    /// or every folder.
    fn wire_mail_search(self: &Rc<Self>) {
        self.wire_search_options(&self.mail_search);
        let label = gtk::Label::builder()
            .label("Search In")
            .hexpand(true)
            .xalign(0.0)
            .build();
        let folder = gtk::ToggleButton::with_label("Current Folder");
        let all = gtk::ToggleButton::with_label("All Folders");
        all.set_group(Some(&folder));
        folder.set_active(true);
        let choice = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        choice.add_css_class("linked");
        choice.append(&folder);
        choice.append(&all);
        self.mail_search.options.scope.append(&label);
        self.mail_search.options.scope.append(&choice);
        let w = self.clone();
        all.connect_toggled(move |all| {
            w.search_all.set(all.is_active());
            if !w.search.text().is_empty() {
                w.clone().load_threads(Load::Show);
            }
        });
    }

    fn load_threads(self: Rc<Self>, load: Load) {
        let mailbox = self.mailbox.borrow().clone();
        let feeds = matches!(&mailbox, Mailbox::Account { feeds: true, .. });
        // Feeds only have their inbox; the folder picked for mail stays chosen
        // for when the user comes back to it.
        let shown = if feeds {
            Shown::Role(&FOLDERS[0])
        } else {
            self.folder.borrow().clone()
        };
        let (title, account) = match &mailbox {
            Mailbox::Unified => (format!("Unified {}", shown.label().to_lowercase()), None),
            Mailbox::Account {
                id,
                name,
                feeds: true,
            } => (name.clone(), Some(id.clone())),
            Mailbox::Account {
                id,
                name,
                feeds: false,
            } => (format!("{name} · {}", shown.label()), Some(id.clone())),
        };
        self.mailbox_title.set_label(&title);
        self.feeds_title.set_label(&title);
        self.heading
            .set_visible_child_name(if feeds { "feeds" } else { "folders" });
        let query = self.search.text().to_string();
        let all_folders = self.search_all.get();
        if load == Load::Show {
            self.thread_stack.set_visible_child_name("loading");
        }
        let seq = self.loads_started.get() + 1;
        self.loads_started.set(seq);
        if load == Load::Fetch {
            self.fetch_started.set(seq);
        }
        // A new view waits on no sync until its folder says it needs one; an
        // error for the old one mustn't land in it.
        if load == Load::Show {
            self.awaiting_sync.replace(None);
        }
        let badges = self.badge_seq();
        glib::spawn_future_local(async move {
            let params = json!({
                "limit": 50,
                "refresh": load == Load::Fetch,
                "query": query,
                "scope": if all_folders { "all" } else { "folder" },
            });
            // A mail account's folder is read from the account itself; the
            // unified view, and a feed account's only inbox, from every
            // account's at once.
            let mail_account = account.as_ref().filter(|_| !feeds);
            let result = match mail_account {
                Some(id) => self.clone().load_account(id, &shown, load, params).await,
                None => {
                    let role = match &shown {
                        Shown::Role(folder) => folder.role,
                        Shown::Own { .. } => FOLDERS[0].role,
                    };
                    let params = with_param(params, "folder_role", json!(role));
                    let result = self.core.call("messages.unifiedRecent", params).await;
                    // The strip's badges count unread mail in the inboxes.
                    // They hold even if the user has moved on meanwhile: a
                    // redraw as mail comes in leaves them to this load, and
                    // nothing else would count again.
                    if let Ok(result) = &result
                        && query.is_empty()
                        && shown.is_inbox()
                    {
                        self.show_badges(badges, &result["folder_unreads"]);
                    }
                    result
                }
            };
            // The user may have moved on meanwhile.
            if *self.mailbox.borrow() != mailbox
                || self.search.text() != query
                || self.search_all.get() != all_folders
                || !(feeds || *self.folder.borrow() == shown)
            {
                return;
            }
            let paused = mail_account.is_some_and(|id| {
                self.accounts
                    .borrow()
                    .iter()
                    .any(|account| str_of(account, "id") == *id && account["paused"] == true)
            });
            // Shown with no fetch after it (as a search is cleared), a folder
            // never fetched would wait on a sync nobody started. Only a Show
            // starts one, so redraws while a sync runs don't start more; and
            // before the check below, so a redraw shown first can't skip it.
            let never_synced = result
                .as_ref()
                .is_ok_and(|page| page["folder_synced"].as_bool() == Some(false));
            if load == Load::Show
                && never_synced
                && query.is_empty()
                && !paused
                && self.fetch_started.get() < seq
            {
                self.clone().load_threads(Load::Fetch);
            }
            // A later load already shown has newer mail, except that a
            // search on the servers finds mail the store doesn't have: that
            // shows over a redraw from the store. Otherwise a fetch brings
            // mail the later load may have read the store too early for.
            let live_search = load == Load::Fetch && !query.is_empty();
            if seq < self.load_shown.get() && !live_search {
                if load == Load::Fetch {
                    self.load_threads(Load::Quiet);
                }
                return;
            }
            self.load_shown.set(seq.max(self.load_shown.get()));
            let result = match result {
                Ok(result) => result,
                Err(err) => {
                    self.thread_empty.set_title("Could Not Load Messages");
                    self.thread_empty.set_description(Some(&err));
                    self.thread_empty.set_child(None::<&gtk::Widget>);
                    self.thread_stack.set_visible_child_name("empty");
                    return;
                }
            };
            let threads: Vec<Value> = result["threads"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|thread| {
                    account
                        .as_deref()
                        .is_none_or(|id| str_of(thread, "account_id") == id)
                })
                .collect();
            let shown_threads = self.threads.borrow().clone();
            self.clone()
                .fill_list(&self.thread_list, &shown_threads, &threads);
            let missing = result["missing"].as_bool().unwrap_or(false);
            // A folder never fetched isn't empty yet: the spinner stays until
            // its first sync is in, or fails (see sync_failed). A paused
            // account doesn't sync, so it says so instead.
            let unsynced = result["folder_synced"].as_bool() == Some(false) && query.is_empty();
            let waiting = unsynced
                && !paused
                && threads.is_empty()
                && (load != Load::Quiet
                    || self.thread_stack.visible_child_name().as_deref() == Some("loading"));
            let awaited = waiting
                .then(|| {
                    account
                        .clone()
                        .zip(result["folder_name"].as_str().map(str::to_string))
                })
                .flatten();
            self.awaiting_sync.replace(awaited);
            let account_name = match &mailbox {
                Mailbox::Account { name, .. } => name.clone(),
                Mailbox::Unified => String::new(),
            };
            let description = format!(
                "{account_name} has no {} folder",
                shown.label().to_lowercase()
            );
            let (title, description) = if missing {
                (
                    format!("No {} Folder", shown.label()),
                    Some(description.as_str()),
                )
            } else if unsynced && paused {
                (
                    "No Messages".to_string(),
                    Some("Syncing is paused for this account"),
                )
            } else if !query.is_empty() {
                ("No Results".to_string(), Some("Try different words"))
            } else if shown.is_inbox() {
                ("Inbox Zero".to_string(), None)
            } else {
                ("No Messages".to_string(), None)
            };
            self.thread_empty.set_icon_name(Some(if query.is_empty() {
                shown.icon()
            } else {
                "edit-find-symbolic"
            }));
            self.thread_empty.set_title(&title);
            self.thread_empty.set_description(description);
            self.thread_empty.set_child(None::<&gtk::Widget>);
            // Without accounts, the first thing to do is add one.
            if self.accounts.borrow().is_empty() && query.is_empty() {
                self.thread_empty
                    .set_icon_name(Some("mail-unread-symbolic"));
                self.thread_empty.set_title("Welcome to Meron");
                self.thread_empty
                    .set_description(Some("Add a mail account to get started"));
                let add = gtk::Button::builder()
                    .label("Add Account…")
                    .action_name("win.add-account")
                    .halign(gtk::Align::Center)
                    .css_classes(["pill", "suggested-action"])
                    .build();
                self.thread_empty.set_child(Some(&add));
            }
            self.thread_stack
                .set_visible_child_name(if !threads.is_empty() {
                    "list"
                } else if waiting {
                    "loading"
                } else {
                    "empty"
                });
            *self.threads.borrow_mut() = threads;
        });
    }

    /// One page of a mail account's folder. The account's folders are read
    /// first, for the switcher and to find the folder holding a role; a role
    /// the account has no folder for gives no threads and `missing`.
    async fn load_account(
        self: Rc<Self>,
        account: &str,
        shown: &Shown,
        load: Load,
        params: Value,
    ) -> Result<Value, String> {
        let listed = self
            .core
            .call(
                "folders.list",
                json!({ "account": account, "refresh": load == Load::Fetch }),
            )
            .await?;
        let listed = listed["folders"].as_array().cloned().unwrap_or_default();
        let name = match shown {
            Shown::Own { name, .. } => Some(name.clone()),
            Shown::Role(folder) => folders::for_role(&listed, folder.role),
        };
        self.show_account_folders(account, listed);
        let Some(name) = name else {
            return Ok(json!({ "threads": [], "missing": true }));
        };
        let params = with_param(params, "account", json!(account));
        let params = with_param(params, "folder", json!(name));
        let params = with_param(params, "group", json!(true));
        let page = self.core.call("messages.recent", params).await?;
        Ok(with_param(page, "folder_name", json!(name)))
    }

    /// Read the shown account's folders again for the switcher, as stored.
    fn reload_folders(self: Rc<Self>) {
        let Mailbox::Account {
            id, feeds: false, ..
        } = self.mailbox.borrow().clone()
        else {
            return;
        };
        glib::spawn_future_local(async move {
            let params = json!({ "account": id, "refresh": false });
            if let Ok(listed) = self.core.call("folders.list", params).await {
                let listed = listed["folders"].as_array().cloned().unwrap_or_default();
                self.show_account_folders(&id, listed);
            }
        });
    }

    /// Keep an account's folders for the switcher, while it is the one shown.
    fn show_account_folders(&self, account: &str, listed: Vec<Value>) {
        let current =
            matches!(&*self.mailbox.borrow(), Mailbox::Account { id, .. } if id == account);
        if !current {
            return;
        }
        let fresh = Some((account.to_string(), listed));
        if *self.account_folders.borrow() == fresh {
            return;
        }
        self.account_folders.replace(fresh);
        self.render_folders();
    }

    /// Fill the folder switcher: the folders every account has in the unified
    /// view, or the selected account's own as a tree, as in Meron. The folder
    /// shown is the selected row.
    fn render_folders(&self) {
        let mut rows = Vec::new();
        match &*self.mailbox.borrow() {
            Mailbox::Unified => {
                for folder in &FOLDERS {
                    rows.push((
                        0,
                        folder.label.to_string(),
                        folder.icon,
                        0,
                        Some(Shown::Role(folder)),
                        folder.label.to_string(),
                    ));
                }
            }
            Mailbox::Account { id, .. } => {
                let account_folders = self.account_folders.borrow();
                let listed = account_folders
                    .as_ref()
                    .filter(|(account, _)| account == id)
                    .map(|(_, listed)| listed.as_slice())
                    .unwrap_or_default();
                for row in folders::tree(listed) {
                    let Some(folder) = &row.folder else {
                        rows.push((
                            row.depth,
                            row.leaf,
                            "folder-symbolic",
                            0,
                            None,
                            String::new(),
                        ));
                        continue;
                    };
                    let name = str_of(folder, "name");
                    let role = str_of(folder, "role");
                    // A role's folder is picked as the role, so it stays
                    // chosen going to another account; any other is the
                    // account's own.
                    let by_role = FOLDERS.iter().find(|known| {
                        known.role == role
                            && (role == "inbox"
                                || folders::for_role(listed, &role).as_deref() == Some(&name))
                    });
                    let shown = match by_role {
                        Some(known) => Shown::Role(known),
                        None => Shown::Own {
                            name,
                            leaf: row.leaf.clone(),
                        },
                    };
                    let path = match str_of(folder, "display_name") {
                        path if path.is_empty() => row.leaf.clone(),
                        path => path,
                    };
                    rows.push((
                        row.depth,
                        row.leaf,
                        by_role.map_or("folder-symbolic", |known| known.icon),
                        folder["unread"].as_u64().unwrap_or(0),
                        Some(shown),
                        path,
                    ));
                }
            }
        }
        let current = self.folder.borrow().clone();
        self.folder_list.remove_all();
        let mut kept = Vec::with_capacity(rows.len());
        for (depth, leaf, icon, unread, shown, path) in rows {
            let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row_box.set_margin_start(depth as i32 * 16);
            row_box.append(&gtk::Image::from_icon_name(icon));
            let name = label(&leaf, if shown.is_some() { &[] } else { &["dim-label"] });
            name.set_hexpand(true);
            name.set_max_width_chars(28);
            row_box.append(&name);
            if unread > 0 {
                row_box.append(&label(&unread.to_string(), &["caption", "dim-label"]));
            }
            let row = gtk::ListBoxRow::builder()
                .child(&row_box)
                .activatable(shown.is_some())
                .selectable(shown.is_some())
                .tooltip_text(&path)
                .build();
            self.folder_list.append(&row);
            if shown.as_ref() == Some(&current) {
                self.folder_list.select_row(Some(&row));
            }
            kept.push(FolderRow {
                shown,
                path,
                depth,
                visible: true,
            });
        }
        self.folder_filter
            .set_visible(kept.len() > FOLDER_FILTER_FROM);
        *self.folder_rows.borrow_mut() = kept;
        filter_folders(&self.folder_rows, &self.folder_filter.text());
        self.folder_list.invalidate_filter();
    }

    /// The core couldn't fetch a folder: if the list waits on its first
    /// sync, it says so rather than spin on.
    fn sync_failed(&self, detail: &Value) {
        let failed = Some((str_of(detail, "account"), str_of(detail, "folder")));
        if *self.awaiting_sync.borrow() == failed
            && self.thread_stack.visible_child_name().as_deref() == Some("loading")
        {
            self.awaiting_sync.replace(None);
            self.thread_empty
                .set_icon_name(Some("network-error-symbolic"));
            self.thread_empty.set_title("Could Not Load Messages");
            self.thread_empty
                .set_description(Some(&str_of(detail, "message")));
            self.thread_empty.set_child(None::<&gtk::Widget>);
            self.thread_stack.set_visible_child_name("empty");
        }
    }

    /// A thread: avatar, sender and date, then subject and preview. Hovering
    /// swaps the date for quick actions, as in Meron's own list.
    /// Put `threads` in `list` in place of `shown`, what it held. The open
    /// thread stays selected, and the row the keyboard was on keeps focus, so
    /// a refresh as mail comes in doesn't throw the user off.
    fn fill_list(self: Rc<Self>, list: &gtk::ListBox, shown: &[Value], threads: &[Value]) {
        let focused = list
            .focus_child()
            .and_downcast::<gtk::ListBoxRow>()
            .and_then(|row| shown.get(row.index() as usize))
            .map(|thread| str_of(thread, "thread_id"));
        list.remove_all();
        let open = self.open_thread_id.borrow().clone();
        for thread in threads {
            let id = str_of(thread, "thread_id");
            let row = self.clone().thread_row(thread);
            list.append(&row);
            if open.as_deref() == Some(id.as_str()) {
                list.select_row(Some(&row));
            }
            if focused.as_deref() == Some(id.as_str()) {
                row.grab_focus();
            }
        }
    }

    fn thread_row(self: Rc<Self>, thread: &Value) -> gtk::ListBoxRow {
        let sender = str_of(thread, "from_name");
        let sender = if sender.is_empty() {
            str_of(thread, "from_addr")
        } else {
            sender
        };
        let unread = thread["unread_count"].as_u64().unwrap_or(0);
        // Mail marks a starred thread with "starred"; a feed with
        // "has_starred_items" (any of its posts).
        let starred = thread["starred"].as_bool().unwrap_or(false)
            || thread["has_starred_items"].as_bool().unwrap_or(false);
        let bold: &[&str] = if unread > 0 { &["unread"] } else { &[] };

        let avatar = adw::Avatar::new(44, Some(&sender), true);
        avatar.set_valign(gtk::Align::Start);

        let name = label(&sender, bold);
        name.set_hexpand(true);
        let subject_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        if starred {
            let star = gtk::Image::from_icon_name("starred-symbolic");
            star.add_css_class("star");
            subject_line.append(&star);
        }
        // The second line is the subject, as in Meron. A feed thread's subject
        // is the feed's name, so it shows its latest post's title instead.
        let line = if str_of(thread, "feed_url").is_empty() {
            "subject"
        } else {
            "preview"
        };
        let subject = label(&str_of(thread, line), bold);
        subject.set_hexpand(true);
        subject_line.append(&subject);
        if unread > 0 {
            let badge = gtk::Label::new(Some(&unread.to_string()));
            badge.add_css_class("count-badge");
            badge.set_valign(gtk::Align::Center);
            subject_line.append(&badge);
        }

        // The date, or on hover, actions for the thread.
        let date = label(
            &short_date(thread["date"].as_i64().unwrap_or(0)),
            &["caption", "dim-label"],
        );
        if unread > 0 {
            date.add_css_class("accent");
        }
        let is_feed = !str_of(thread, "feed_url").is_empty();
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        if is_feed {
            let thread_id = str_of(thread, "thread_id");
            actions.append(&self.clone().action_button(
                if unread > 0 {
                    "mail-read-symbolic"
                } else {
                    "mail-unread-symbolic"
                },
                if unread > 0 {
                    "Mark as Read"
                } else {
                    "Mark as Unread"
                },
                "rss.markRead",
                json!({ "thread_id": thread_id, "seen": unread > 0 }),
            ));
            actions.append(&self.clone().action_button(
                if starred {
                    "starred-symbolic"
                } else {
                    "non-starred-symbolic"
                },
                if starred { "Unstar" } else { "Star" },
                "rss.markStarred",
                json!({ "thread_id": thread_id, "starred": !starred }),
            ));
        }
        let corner = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .hhomogeneous(false)
            .valign(gtk::Align::Start)
            .build();
        corner.add_named(&date, Some("date"));
        corner.add_named(&actions, Some("actions"));

        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        top.append(&name);
        top.append(&corner);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_valign(gtk::Align::Center);
        text.append(&top);
        text.append(&subject_line);

        let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row_box.append(&avatar);
        row_box.append(&text);
        let row = gtk::ListBoxRow::builder().child(&row_box).build();
        // A middle click opens the thread in a tab of its own, as in a browser.
        // (A double click keeps the following tab instead; see on_double_click.)
        let click = gtk::GestureClick::builder().button(2).build();
        let opener = self.clone();
        let opened = thread.clone();
        click.connect_pressed(move |_, _, _, _| {
            opener.clone().open_thread(opened.clone(), Target::NewTab);
        });
        row.add_controller(click);
        if is_feed {
            let hover = gtk::EventControllerMotion::new();
            let shown = corner.clone();
            hover.connect_enter(move |_, _, _| shown.set_visible_child_name("actions"));
            let hidden = corner.clone();
            hover.connect_leave(move |_| hidden.set_visible_child_name("date"));
            row.add_controller(hover);
        }
        row
    }

    /// A flat icon button that runs one core call, then refreshes the list.
    fn action_button(
        self: Rc<Self>,
        icon: &str,
        tooltip: &str,
        method: &'static str,
        params: Value,
    ) -> gtk::Button {
        let button = gtk::Button::from_icon_name(icon);
        button.set_tooltip_text(Some(tooltip));
        button.add_css_class("flat");
        button.add_css_class("circular");
        button.connect_clicked(move |_| {
            let this = self.clone();
            let params = params.clone();
            glib::spawn_future_local(async move {
                if let Err(err) = this.core.call(method, params).await {
                    this.toasts.add_toast(adw::Toast::new(&err));
                }
                this.reload_quiet();
            });
        });
        button
    }

    fn open_thread(self: Rc<Self>, thread: Value, target: Target) {
        let thread_id = str_of(&thread, "thread_id");
        // A conversation already kept in a tab is shown there, never twice.
        if let Some(page) = self.kept_tab(&thread_id) {
            self.tabs.set_selected_page(&page);
            self.reveal_reader();
            return;
        }
        if target == Target::Current {
            *self.open_thread_id.borrow_mut() = Some(thread_id.clone());
        }
        let title = str_of(&thread, "from_name");
        if str_of(&thread, "feed_url").is_empty() {
            self.open_mail(thread, target);
            return;
        }
        glib::spawn_future_local(async move {
            let params = json!({ "thread_id": thread_id, "limit": 30 });
            let mut posts = match self.core.call("rss.thread", params).await {
                Ok(result) => result["messages"].as_array().cloned().unwrap_or_default(),
                Err(err) => {
                    self.toasts.add_toast(adw::Toast::new(&err));
                    return;
                }
            };
            if target == Target::Current
                && self.open_thread_id.borrow().as_deref() != Some(thread_id.as_str())
            {
                return;
            }
            // Newest on top, like the list.
            posts.sort_by_key(|post| std::cmp::Reverse(post["date"].as_i64().unwrap_or(0)));

            // The conversation's own header, then its messages as cards.
            let avatar = adw::Avatar::new(40, Some(&title), true);
            let heading = label(&title, &["title-3"]);
            let count = label(&format!("{} posts", posts.len()), &["caption", "dim-label"]);
            let names = gtk::Box::new(gtk::Orientation::Vertical, 0);
            names.set_valign(gtk::Align::Center);
            names.append(&heading);
            names.append(&count);
            let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            header.append(&avatar);
            header.append(&names);
            let cards = gtk::Box::new(gtk::Orientation::Vertical, 14);
            cards.append(&header);
            for post in &posts {
                cards.append(&self.clone().post_card(post));
            }
            // The same column as a mail conversation's, on the left.
            let column = reader::readable(&cards, "conversation");
            self.show(&scrolled(&column), &title, "mail-read-symbolic", target);

            // Opening a conversation reads it, as in Gmail.
            if thread["unread_count"].as_u64().unwrap_or(0) > 0 {
                let _ = self
                    .core
                    .call(
                        "rss.markRead",
                        json!({ "thread_id": thread_id, "seen": true }),
                    )
                    .await;
                self.reload_quiet();
            }
        });
    }

    fn on_board(&self) -> bool {
        self.views.visible_child_name().as_deref() == Some("board")
    }

    /// Switch between the mail view and the board. The tabbed reading pane
    /// moves along, so open tabs and drafts follow.
    fn show_board(self: &Rc<Self>, board: bool) {
        let in_board = self.board.reader_slot.child().is_some();
        if board && !in_board {
            self.reader_page.set_child(None::<&gtk::Widget>);
            self.board.reader_slot.set_child(Some(&self.reader_view));
            self.board.show_reader(self.tabs.n_pages() > 0);
        } else if !board && in_board {
            self.board.reader_slot.set_child(None::<&gtk::Widget>);
            self.reader_page.set_child(Some(&self.reader_view));
        }
        if board && !self.on_board() {
            self.views.set_visible_child_name("board");
            self.open_board();
        } else if !board {
            self.views.set_visible_child_name("mail");
        }
    }

    /// The window's actions: the side panel, the full calendar, and what the
    /// main menu offers.
    fn add_actions(self: &Rc<Self>) {
        let w = self.clone();
        self.panel_action.connect_activate(move |_, target| {
            let Some(wanted) = target.and_then(|target| target.get::<String>()) else {
                return;
            };
            // A button shows its panel, or hides it when it is already shown.
            let next = if w.panel() == wanted {
                String::new()
            } else {
                wanted
            };
            w.set_panel(&next);
        });
        self.window.add_action(&self.panel_action);

        let w = self.clone();
        let full = gio::SimpleAction::new("calendar-full", None);
        full.connect_activate(move |_, _| w.open_full_calendar());
        self.window.add_action(&full);

        let w = self.clone();
        let back = gio::SimpleAction::new("calendar-panel", None);
        back.connect_activate(move |_, _| w.set_panel("calendar"));
        self.window.add_action(&back);

        let w = self.clone();
        let add_account = gio::SimpleAction::new("add-account", None);
        add_account.connect_activate(move |_, _| w.clone().add_account());
        self.window.add_action(&add_account);

        // A new message, from the Compose button or Ctrl+N anywhere.
        let w = self.clone();
        let compose = gio::SimpleAction::new("compose", None);
        compose.connect_activate(move |_, _| {
            w.compose(compose::Draft::default());
        });
        self.window.add_action(&compose);
        if let Some(app) = self.window.application() {
            app.set_accels_for_action("win.compose", &["<Control>n"]);
        }

        // The reading pane's tabs from the keyboard: Ctrl+W closes the one
        // shown, Ctrl+Tab and Ctrl+Shift+Tab go round them.
        let w = self.clone();
        let close = gio::SimpleAction::new("close-tab", None);
        close.connect_activate(move |_, _| {
            if let Some(page) = w.tabs.selected_page().filter(|_| w.reader_shown()) {
                w.tabs.close_page(&page);
            }
        });
        self.window.add_action(&close);
        for (name, step) in [("next-tab", 1), ("previous-tab", -1)] {
            let w = self.clone();
            let switch = gio::SimpleAction::new(name, None);
            switch.connect_activate(move |_, _| w.step_tab(step));
            self.window.add_action(&switch);
        }
        if let Some(app) = self.window.application() {
            app.set_accels_for_action("win.close-tab", &["<Control>w"]);
            app.set_accels_for_action("win.next-tab", &["<Control>Tab", "<Control>Page_Down"]);
            app.set_accels_for_action(
                "win.previous-tab",
                &[
                    "<Control><Shift>Tab",
                    "<Control><Shift>ISO_Left_Tab",
                    "<Control>Page_Up",
                ],
            );
        }

        let w = self.clone();
        let notice = gio::SimpleAction::new("notice", Some(glib::VariantTy::STRING));
        notice.connect_activate(move |_, text| {
            if let Some(text) = text.and_then(|text| text.get::<String>()) {
                w.toasts.add_toast(adw::Toast::new(&text));
            }
        });
        self.window.add_action(&notice);

        let w = self.clone();
        let sync = gio::SimpleAction::new("sync", None);
        sync.connect_activate(move |_, _| {
            if w.on_board() {
                w.clone().load_board();
            } else {
                w.clone().load_threads(Load::Fetch);
            }
        });
        self.window.add_action(&sync);

        let w = self.clone();
        let about = gio::SimpleAction::new("about", None);
        about.connect_activate(move |_, _| about_dialog().present(Some(&w.window)));
        self.window.add_action(&about);

        // A panel closed by other means (a click beside it while it slides
        // over the rest) leaves its button unpressed too. Whether it stands
        // beside the rest decides which header carries the window buttons.
        let w = self.clone();
        self.side.connect_show_sidebar_notify(move |side| {
            if !side.shows_sidebar() && !w.panel().is_empty() {
                w.panel_action.set_state(&"".to_variant());
            }
            w.sync_window_buttons();
        });
        let w = self.clone();
        self.side
            .connect_collapsed_notify(move |_| w.sync_window_buttons());
        let w = self.clone();
        self.views
            .connect_visible_child_name_notify(move |_| w.sync_window_buttons());
        self.sync_window_buttons();
    }

    /// The strip shows which of mail, the board and the calendar is open:
    /// one row, or the calendar button, never both.
    fn sync_rail(&self) {
        let calendar = self.on_calendar();
        self.calendar_button.set_active(calendar);
        if calendar {
            if let Some(row) = self.mailboxes.selected_row() {
                self.before_calendar_row.set(row.index());
            }
            self.mailboxes.unselect_all();
        } else if self.mailboxes.selected_row().is_none() {
            let row = if self.on_board() {
                RAIL_BOARD
            } else {
                self.before_calendar_row.get()
            };
            self.mailboxes
                .select_row(self.mailboxes.row_at_index(row).as_ref());
        }
    }

    /// The close button belongs at the window's top right corner: on the
    /// side panel when it is open beside the rest, else on the view.
    fn sync_window_buttons(&self) {
        let beside = self.side.shows_sidebar() && !self.side.is_collapsed();
        // On the board they stay in its top bar, even with a conversation
        // open beside the columns, so they don't read as closing the pane.
        self.mail_header.set_show_end_title_buttons(!beside);
        self.board.header.set_show_end_title_buttons(!beside);
        self.panels.full_header.set_show_end_title_buttons(!beside);
    }

    /// Redraw what is on screen after a change, without a spinner.
    fn reload_quiet(self: Rc<Self>) {
        if self.on_board() {
            self.load_board();
        } else {
            self.load_threads(Load::Quiet);
        }
    }

    /// Mail the core's watch on a folder brought in: shown at once, and told
    /// as a toast, or as a desktop notification while the window is away.
    fn new_mail(self: Rc<Self>, detail: &Value) {
        match arrival::alert(detail, self.window.is_active()) {
            Alert::None => {}
            Alert::Toast(text) => {
                // Folder names are the user's own, not markup.
                let toast = adw::Toast::new(&text);
                toast.set_use_markup(false);
                self.toasts.add_toast(toast);
            }
            // feature: app.notifications
            Alert::Notify { id, title, body } => {
                if let Some(app) = self.window.application() {
                    let notification = gio::Notification::new(&title);
                    // The freedesktop service may read the body as markup;
                    // mail text is not.
                    let body = if notifies_by_freedesktop() {
                        glib::markup_escape_text(&body).to_string()
                    } else {
                        body
                    };
                    notification.set_body(Some(&body));
                    notification.set_icon(&gio::ThemedIcon::new(ICON_NAME));
                    app.send_notification(Some(&id), &notification);
                }
            }
        }
        self.mail_changed();
    }

    /// The store changed under what is shown: arrivals, or flags changed
    /// elsewhere. Events come in bursts as accounts sync, so they are
    /// gathered into one redraw.
    fn mail_changed(self: Rc<Self>) {
        if self.redraw_queued.replace(true) {
            return;
        }
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            self.redraw_queued.set(false);
            let searching = !self.search.text().is_empty();
            // The full calendar may stand over the board, which shows again
            // as it closes.
            let board = self.on_board()
                || (self.on_calendar() && *self.before_calendar.borrow() == "board");
            // The list draws the badges itself when it shows the inboxes.
            let list_counts = !board
                && !searching
                && *self.mailbox.borrow() == Mailbox::Unified
                && self.folder.borrow().is_inbox();
            if !list_counts {
                self.clone().load_badges();
            }
            if board {
                self.load_board();
            } else if !searching {
                // Search results may hold mail found on the servers and not
                // stored; redrawing from the store would drop it.
                self.load_threads(Load::Quiet);
            } else {
                // The switcher still follows folders made or removed.
                self.reload_folders();
            }
        });
    }

    fn badge_seq(&self) -> u64 {
        let seq = self.badges_started.get() + 1;
        self.badges_started.set(seq);
        seq
    }

    /// Show counts asked for as `seq`, unless later ones are already shown.
    fn show_badges(&self, seq: u64, unreads: &Value) {
        if seq > self.badges_shown.get() {
            self.badges_shown.set(seq);
            self.render_mailboxes(unreads);
        }
    }

    /// Recount the unread mail in the inboxes for the rail's badges.
    fn load_badges(self: Rc<Self>) {
        let seq = self.badge_seq();
        glib::spawn_future_local(async move {
            let params = json!({
                "limit": 50,
                "refresh": false,
                "query": "",
                "folder_role": FOLDERS[0].role,
                "scope": "folder",
            });
            if let Ok(result) = self.core.call("messages.unifiedRecent", params).await {
                self.show_badges(seq, &result["folder_unreads"]);
            }
        });
    }

    /// Whether the reading pane is on screen: in the mail view, or beside
    /// the board when a conversation is open there.
    fn reader_shown(&self) -> bool {
        match self.views.visible_child_name().as_deref() {
            Some("mail") => true,
            Some("board") => self.board.shows_reader(),
            _ => false,
        }
    }

    /// Show the next tab (or the previous one), going round at the ends.
    fn step_tab(&self, step: i32) {
        let count = self.tabs.n_pages();
        if !self.reader_shown() || count < 2 {
            return;
        }
        let at = self
            .tabs
            .selected_page()
            .map_or(0, |page| self.tabs.page_position(&page));
        let next = (at + step).rem_euclid(count);
        self.tabs.set_selected_page(&self.tabs.nth_page(next));
        self.inner.set_show_content(true);
    }

    /// Put `content` in the Current tab, or in a new tab of its own.
    fn show(&self, content: &impl IsA<gtk::Widget>, title: &str, icon: &str, target: Target) {
        match target {
            Target::Current => {
                let existing = self.current_tab.borrow().clone();
                let page = match existing {
                    Some(page) => page,
                    None => {
                        // First in the row, as in Meron.
                        let page = self.tabs.insert(&adw::Bin::new(), 0);
                        page.set_icon(Some(&gtk::gio::ThemedIcon::new(icon)));
                        self.current_tab.replace(Some(page.clone()));
                        page
                    }
                };
                if let Ok(slot) = page.child().downcast::<adw::Bin>() {
                    slot.set_child(Some(content));
                }
                page.set_title(title);
                // Which conversation it shows, so it is found once kept.
                page.set_keyword(self.open_thread_id.borrow().as_deref().unwrap_or_default());
                page.set_tooltip(&format!(
                    "{}\n{PREVIEW_HINT}",
                    glib::markup_escape_text(title)
                ));
                self.tabs.set_selected_page(&page);
                self.reveal_reader();
                let shown = self.open_thread_id.borrow().clone();
                self.current_shows.replace(shown.clone());
                if shown.is_some() && *self.keep_pending.borrow() == shown {
                    self.keep_current();
                }
                self.mark_preview_tab();
            }
            Target::NewTab => {
                self.open_tab(content, title, icon);
            }
        }
    }

    /// Keep the conversation a double click picked: its following tab becomes
    /// a kept one, now or as soon as the conversation has loaded.
    fn keep_thread(&self, thread_id: &str) {
        let shown = self.current_shows.borrow().as_deref() == Some(thread_id);
        if shown && self.current_tab.borrow().is_some() {
            self.keep_current();
        } else {
            self.keep_pending.replace(Some(thread_id.to_string()));
        }
    }

    /// Turn the following tab into a kept one: it stays as it is, and the next
    /// pick in a list opens a new following tab.
    pub fn keep_current(&self) {
        self.keep_pending.replace(None);
        self.current_shows.replace(None);
        *self.open_thread_id.borrow_mut() = None;
        if let Some(page) = self.current_tab.take() {
            page.set_tooltip(&glib::markup_escape_text(&page.title()));
        }
        self.mark_preview_tab();
    }

    /// The kept tab showing a conversation, if any.
    fn kept_tab(&self, thread_id: &str) -> Option<adw::TabPage> {
        let current = self.current_tab.borrow().clone();
        (0..self.tabs.n_pages())
            .map(|at| self.tabs.nth_page(at))
            .find(|page| {
                Some(page) != current.as_ref() && page.keyword().as_deref() == Some(thread_id)
            })
    }

    /// Whether `widget` is shown in the following tab.
    pub fn in_current_tab(&self, widget: &impl IsA<gtk::Widget>) -> bool {
        self.current_tab
            .borrow()
            .as_ref()
            .is_some_and(|page| widget.is_ancestor(&page.child()))
    }

    /// Set the following tab's title in italics. The tab bar offers no style
    /// per tab, so its tab is found by the hint in its tooltip.
    fn mark_preview_tab(&self) {
        let bar = self.tab_bar.clone();
        glib::idle_add_local_once(move || {
            let mut stack = vec![bar.upcast::<gtk::Widget>()];
            while let Some(widget) = stack.pop() {
                if widget.css_name() == "tab" {
                    let preview = widget
                        .tooltip_markup()
                        .is_some_and(|tip| tip.ends_with(PREVIEW_HINT));
                    if preview {
                        widget.add_css_class("preview");
                    } else {
                        widget.remove_css_class("preview");
                    }
                    continue;
                }
                let mut child = widget.first_child();
                while let Some(next) = child {
                    child = next.next_sibling();
                    stack.push(next);
                }
            }
        });
    }

    fn open_tab(&self, content: &impl IsA<gtk::Widget>, title: &str, icon: &str) -> adw::TabPage {
        let page = self.tabs.append(content);
        page.set_title(title);
        page.set_tooltip(&glib::markup_escape_text(title));
        page.set_icon(Some(&gtk::gio::ThemedIcon::new(icon)));
        self.tabs.set_selected_page(&page);
        self.reveal_reader();
        page
    }

    /// A tab that gets content is always seen: the calendar makes way for the
    /// view it replaced, and on the board the reading pane opens.
    fn reveal_reader(&self) {
        if self.on_calendar() {
            self.leave_full_calendar();
        }
        self.inner.set_show_content(true);
        self.board.show_reader(true);
    }

    /// One post as a card: who wrote it and when, its title, and enough of the
    /// text to read in place.
    fn post_card(self: Rc<Self>, post: &Value) -> gtk::Box {
        let (author, title) = split_author(&str_of(post, "subject"));
        let author = if author.is_empty() {
            str_of(post, "from_addr")
        } else {
            author
        };

        let avatar = adw::Avatar::new(36, Some(&author), true);
        let sender = label(&author, &["sender"]);
        let date = label(
            &long_date(post["date"].as_i64().unwrap_or(0)),
            &["caption", "dim-label"],
        );
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        head.append(&avatar);
        let who = gtk::Box::new(gtk::Orientation::Vertical, 0);
        who.set_valign(gtk::Align::Center);
        who.set_hexpand(true);
        who.append(&sender);
        who.append(&label(
            &str_of(post, "from_addr"),
            &["caption", "dim-label"],
        ));
        head.append(&who);
        head.append(&date);

        let heading = gtk::Label::builder()
            .label(&title)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["title-3"])
            .build();
        let excerpt = gtk::Label::builder()
            .label(excerpt(&str_of(post, "body"), 420))
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .selectable(true)
            .css_classes(["body"])
            .build();

        let read = gtk::Button::with_label("Read Post");
        read.add_css_class("pill");
        let this = self.clone();
        let full = post.clone();
        let tab_title = title.clone();
        read.connect_clicked(move |_| {
            this.open_tab(&post_view(&full), &tab_title, "text-x-generic-symbolic");
        });
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        footer.append(&read);
        let link = str_of(post, "link");
        if !link.is_empty() {
            let browser = gtk::Button::from_icon_name("web-browser-symbolic");
            browser.set_tooltip_text(Some("Open in Browser"));
            browser.add_css_class("flat");
            browser.add_css_class("circular");
            let window = self.window.clone();
            browser.connect_clicked(move |_| open_uri(&window, &link));
            footer.append(&browser);
        }

        let card = gtk::Box::new(gtk::Orientation::Vertical, 12);
        card.add_css_class("card");
        card.add_css_class("message-card");
        card.append(&head);
        card.append(&heading);
        card.append(&excerpt);
        card.append(&footer);
        card
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Load {
    /// Show what is stored, with a spinner meanwhile.
    Show,
    /// Ask the core to fetch from the servers first; the list stays up.
    Fetch,
    /// Redraw from what is stored, without a spinner.
    Quiet,
}

fn placeholder() -> adw::StatusPage {
    adw::StatusPage::builder()
        .icon_name("mail-read-symbolic")
        .title("No Conversation Selected")
        .build()
}

/// One post in full, rendered by WebKitGTK. Links open in the default browser.
fn post_view(post: &Value) -> webkit::WebView {
    let web = webkit::WebView::new();
    web.set_vexpand(true);
    if let Some(settings) = WebViewExt::settings(&web) {
        settings.set_enable_javascript(false);
    }
    let link = str_of(post, "link");
    web.load_html(
        &str_of(post, "body_html"),
        (!link.is_empty()).then_some(link.as_str()),
    );
    open_links_outside(&web);
    web
}

/// Links clicked in a web view open in the default browser, never inside it.
fn open_links_outside(web: &webkit::WebView) {
    web.connect_decide_policy(|web, decision, kind| {
        if kind != webkit::PolicyDecisionType::NavigationAction {
            return false;
        }
        let Some(navigation) = decision.downcast_ref::<webkit::NavigationPolicyDecision>() else {
            return false;
        };
        let Some(action) = navigation.navigation_action() else {
            return false;
        };
        if action.navigation_type() != webkit::NavigationType::LinkClicked {
            return false;
        }
        if let Some(uri) = action.request().and_then(|request| request.uri())
            && let Some(window) = web.root().and_downcast::<gtk::Window>()
        {
            open_uri(&window, &uri);
        }
        decision.ignore();
        true
    });
}

fn open_uri(window: &impl IsA<gtk::Window>, uri: &str) {
    gtk::UriLauncher::new(uri).launch(Some(window), None::<&gtk::gio::Cancellable>, |_| {});
}

/// The buttons at the top right, as in Meron: Contacts, the calendar and
/// Tasks each show or hide the side panel, then the main menu. Each view has
/// its own set; the panel's state keeps them in step.
fn tools(menu: &gio::Menu, primary: bool) -> gtk::Box {
    let tools = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    tools.set_valign(gtk::Align::Center);
    for (icon, tooltip, panel) in [
        ("system-users-symbolic", "Contacts", "contacts"),
        ("x-office-calendar-symbolic", "Calendar", "calendar"),
        ("checkbox-checked-symbolic", "Tasks", "tasks"),
    ] {
        let button = gtk::ToggleButton::builder()
            .icon_name(icon)
            .tooltip_text(tooltip)
            .build();
        button.add_css_class("flat");
        button.set_action_name(Some("win.panel"));
        button.set_action_target_value(Some(&panel.to_variant()));
        tools.append(&button);
    }
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text("Main Menu")
        .menu_model(menu)
        .primary(primary)
        .build();
    menu_button.add_css_class("flat");
    tools.append(&menu_button);
    tools
}

/// Meron's quick menu, the GNOME way: what to add or open, then the app's
/// own entries at the bottom.
/// The mail list and the reading pane share a divider that can be dragged to
/// give either more room, as in Meron. libadwaita's split view has no such
/// handle, so a thin one sits over the edge between them; it fixes the list's
/// width where it is let go. Folded into one pane, there is nothing to drag.
fn resizable(split: &adw::NavigationSplitView, list: &adw::NavigationPage) -> gtk::Overlay {
    const GRIP: i32 = 8;
    const LIST_RANGE: (f64, f64) = (260.0, 720.0);
    const READER_MIN: f64 = 360.0;
    let handle = gtk::Box::builder().width_request(GRIP).build();
    handle.set_cursor_from_name(Some("col-resize"));
    split
        .bind_property("collapsed", &handle, "visible")
        .invert_boolean()
        .sync_create()
        .build();
    let overlay = gtk::Overlay::builder().child(split).build();
    overlay.add_overlay(&handle);
    let edge = list.clone();
    overlay.connect_get_child_position(move |overlay, _| {
        let x = edge.width() - GRIP / 2;
        Some(gtk::gdk::Rectangle::new(x, 0, GRIP, overlay.height()))
    });

    // On the overlay, which stays put while the edge moves with the drag.
    let drag = gtk::GestureDrag::new();
    drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    let start = std::rc::Rc::new(std::cell::Cell::new(0.0));
    let (from, grip, list) = (start.clone(), handle.clone(), list.clone());
    drag.connect_drag_begin(move |gesture, x, _| {
        let edge = list.width() as f64;
        if !grip.is_visible() || (x - edge).abs() > GRIP as f64 {
            gesture.set_state(gtk::EventSequenceState::Denied);
            return;
        }
        gesture.set_state(gtk::EventSequenceState::Claimed);
        from.set(edge);
    });
    let split = split.clone();
    drag.connect_drag_update(move |_, dx, _| {
        let room = split.width() as f64 - READER_MIN;
        let width =
            (start.get() + dx).clamp(LIST_RANGE.0, LIST_RANGE.1.min(room).max(LIST_RANGE.0));
        split.set_min_sidebar_width(width);
        split.set_max_sidebar_width(width);
    });
    overlay.add_controller(drag);
    overlay
}

/// The last line of the following tab's tooltip.
const PREVIEW_HINT: &str = "Follows the selection in the list";

/// Call `then` with the index of a row double-clicked in `list`.
pub fn on_double_click(list: &gtk::ListBox, then: impl Fn(usize) + 'static) {
    let click = gtk::GestureClick::new();
    let rows = list.clone();
    click.connect_pressed(move |_, presses, _, y| {
        if presses == 2
            && let Some(row) = rows.row_at_y(y as i32)
        {
            then(row.index() as usize);
        }
    });
    list.add_controller(click);
}

/// The About dialog, filled from the same metadata as Meron's other apps:
/// the AppStream file the Linux packages ship (name, developer, version,
/// license, links and the release's notes), the tagline in
/// desktop/wails.json, and the source and donation links the core keeps for
/// every app, labeled as in the English translation.
fn about_dialog() -> adw::AboutDialog {
    let info: Value = serde_json::from_str(include_str!("../../desktop/wails.json"))
        .expect("wails.json is valid JSON");
    let info = &info["info"];
    let about = adw::AboutDialog::from_appdata(
        "/jp/nonbili/meron/metainfo.xml",
        info["productVersion"].as_str(),
    );
    if let Some(comments) = info["comments"].as_str() {
        about.set_comments(comments);
    }
    let constants: Value =
        serde_json::from_str(include_str!("../../meron-core/src/app/constants.json"))
            .expect("constants.json is valid JSON");
    let labels: Value =
        serde_json::from_str(include_str!("../../locales/en.json")).expect("en.json is valid JSON");
    about.add_link("_Source Code", &str_of(&constants, "source_url"));
    for link in constants["donate"].as_array().into_iter().flatten() {
        let id = str_of(link, "id");
        let label = labels[format!("about.{id}")]
            .as_str()
            .unwrap_or(&id)
            .to_string();
        about.add_link(
            &format!(
                "{} ({label})",
                labels["about.donate"].as_str().unwrap_or("Donate")
            ),
            &str_of(link, "url"),
        );
    }
    about
}

fn main_menu() -> gio::Menu {
    use panels::notice_item;
    let add = gio::Menu::new();
    add.append(Some("Add Account…"), Some("win.add-account"));
    add.append_item(&notice_item(
        "New Board…",
        "New boards aren't available yet",
    ));
    add.append_item(&notice_item(
        "Open Message File…",
        "Opening .eml files isn't available yet",
    ));
    add.append(Some("Sync Mailboxes"), Some("win.sync"));
    let app = gio::Menu::new();
    app.append_item(&notice_item(
        "Command Palette",
        "The command palette isn't available yet",
    ));
    app.append_item(&notice_item(
        "Preferences",
        "Preferences aren't available yet",
    ));
    app.append_item(&notice_item(
        "Keyboard Shortcuts",
        "Keyboard shortcuts aren't available yet",
    ));
    app.append(Some("About Meron"), Some("win.about"));
    let menu = gio::Menu::new();
    menu.append_section(None, &add);
    menu.append_section(None, &app);
    menu
}

/// A mailbox in the icon strip: just its icon, the name as tooltip, and the
/// unread count as a badge on the corner.
fn mailbox_row(icon: &impl IsA<gtk::Widget>, title: &str, unread: u64) -> gtk::ListBoxRow {
    let overlay = gtk::Overlay::new();
    icon.set_halign(gtk::Align::Center);
    icon.set_valign(gtk::Align::Center);
    let slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    slot.set_size_request(40, 40);
    slot.set_halign(gtk::Align::Center);
    slot.append(icon);
    icon.set_hexpand(true);
    overlay.set_child(Some(&slot));
    if unread > 0 {
        let badge = gtk::Label::new(Some(&if unread > 99 {
            "99+".to_string()
        } else {
            unread.to_string()
        }));
        badge.add_css_class("rail-badge");
        badge.set_halign(gtk::Align::End);
        badge.set_valign(gtk::Align::Start);
        overlay.add_overlay(&badge);
    }
    let tooltip = if unread > 0 {
        format!("{title} ({unread} unread)")
    } else {
        title.to_string()
    };
    gtk::ListBoxRow::builder()
        .child(&overlay)
        .tooltip_text(tooltip)
        .build()
}

/// `params` with one more field.
fn with_param(mut params: Value, key: &str, value: Value) -> Value {
    params[key] = value;
    params
}

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    for class in classes {
        label.add_css_class(class);
    }
    label
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(child)
        .build()
}

/// Whether an account is an RSS account, which has feeds instead of folders.
fn is_feeds(account: &Value) -> bool {
    str_of(account, "provider") == "rss"
}

fn notifies_by_freedesktop() -> bool {
    std::env::var("GNOTIFICATION_BACKEND").as_deref() == Ok("freedesktop")
}

/// Whether a desktop entry for this app is installed where the shell looks.
fn has_desktop_entry() -> bool {
    let file = format!("applications/{APP_ID}.desktop");
    let mut dirs = vec![glib::user_data_dir()];
    dirs.extend(glib::system_data_dirs());
    dirs.iter().any(|dir| dir.join(&file).is_file())
}

fn str_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Planet-style titles name the author first: "Matthew Garrett: What do we do
/// with keys?" gives ("Matthew Garrett", "What do we do with keys?").
fn split_author(subject: &str) -> (String, String) {
    match subject.split_once(": ") {
        Some((author, title)) if author.split_whitespace().count() <= 4 => {
            (author.to_string(), title.to_string())
        }
        _ => (String::new(), subject.to_string()),
    }
}

/// The start of a post's text, with Markdown links reduced to their labels.
fn excerpt(markdown: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut rest = markdown;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after
            .find("](")
            .and_then(|mid| after[mid..].find(')').map(|close| (mid, mid + close)))
        {
            Some((mid, close)) if !after[..mid].contains('\n') => {
                out.push_str(&after[..mid]);
                rest = &after[close + 1..];
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let text = out
        .lines()
        .map(|line| line.trim_start_matches(['#', '>', '*', '-', ' ']))
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if text.chars().count() <= max_chars {
        return text;
    }
    let cut: String = text.chars().take(max_chars).collect();
    let cut = cut
        .rsplit_once(char::is_whitespace)
        .map_or(cut.as_str(), |(head, _)| head)
        .to_string();
    format!("{cut}…")
}

/// "14:05" today, "Mon" this week, "3 Dec" this year, else "3 Dec 2025".
fn short_date(unix: i64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(when) = Local.timestamp_opt(unix, 0).single() else {
        return String::new();
    };
    let now = Local::now();
    let days = (now.date_naive() - when.date_naive()).num_days();
    if days == 0 {
        when.format("%H:%M").to_string()
    } else if (1..7).contains(&days) {
        when.format("%a").to_string()
    } else if when.year() == now.year() {
        when.format("%-d %b").to_string()
    } else {
        when.format("%-d %b %Y").to_string()
    }
}

/// "Sat, 5 Dec, 14:05".
fn long_date(unix: i64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_opt(unix, 0)
        .single()
        .map(|when| when.format("%a, %-d %b, %H:%M").to_string())
        .unwrap_or_default()
}
