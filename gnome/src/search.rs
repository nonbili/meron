//! The search field of the mail view and the board, as in Meron: centered in
//! the header bar, with Meron's search options behind an icon at its right
//! end. The options build the same search terms Meron does (from:, is:unread,
//! after:…), through the core, so the text in the field stays the one truth.

use super::Window;
use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

pub struct SearchField {
    /// The field with the options icon over its right end.
    pub root: gtk::Overlay,
    pub entry: gtk::SearchEntry,
    pub options: Options,
}

/// The options form, filled from the field's text when it opens.
#[derive(Clone)]
pub struct Options {
    pub button: gtk::MenuButton,
    from: adw::EntryRow,
    to: adw::EntryRow,
    subject: adw::EntryRow,
    tags: adw::EntryRow,
    words: adw::EntryRow,
    after: DateRow,
    before: DateRow,
    unread: gtk::CheckButton,
    starred: gtk::CheckButton,
    attachment: gtk::CheckButton,
    /// Where the view puts its own "Search in" choice.
    pub scope: gtk::Box,
    /// "Save Search as Column", on the board only.
    pub save: gtk::Button,
    pub search: gtk::Button,
}

/// The search field. Escape clears it, or, when it is already empty, leaves
/// it, so typing goes back to the rest of the window.
pub fn search_field(placeholder: &str) -> SearchField {
    let entry = gtk::SearchEntry::builder()
        .placeholder_text(placeholder)
        .hexpand(true)
        .build();
    entry.add_css_class("with-options");
    entry.connect_stop_search(|entry| {
        if !entry.text().is_empty() {
            entry.set_text("");
        } else if let Some(root) = entry.root() {
            root.set_focus(None::<&gtk::Widget>);
        }
    });
    let options = options_form();
    let root = gtk::Overlay::builder().child(&entry).build();
    root.add_overlay(&options.button);
    SearchField {
        root,
        entry,
        options,
    }
}

fn options_form() -> Options {
    let row = |title: &str| adw::EntryRow::builder().title(title).build();
    let (from, to, subject, tags, words) = (
        row("From"),
        row("To"),
        row("Subject"),
        row("Tags"),
        row("Has the Words"),
    );
    let (after, before) = (DateRow::new("After"), DateRow::new("Before"));
    let fields = gtk::ListBox::new();
    fields.add_css_class("boxed-list");
    fields.set_selection_mode(gtk::SelectionMode::None);
    for widget in [&from, &to, &subject, &tags, &words] {
        fields.append(widget);
    }
    fields.append(&after.row);
    fields.append(&before.row);

    let check = |label: &str| gtk::CheckButton::with_label(label);
    let (unread, starred, attachment) =
        (check("Unread"), check("Starred"), check("Has Attachment"));
    let checks = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    checks.append(&unread);
    checks.append(&starred);
    checks.append(&attachment);

    let scope = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let save = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("list-add-symbolic")
                .label("Save Search as Column")
                .build(),
        )
        .visible(false)
        .build();
    save.add_css_class("flat");
    let search = gtk::Button::with_label("Search");
    search.add_css_class("suggested-action");
    let spacer = gtk::Box::builder().hexpand(true).build();
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    actions.append(&save);
    actions.append(&spacer);
    actions.append(&search);

    let form = gtk::Box::new(gtk::Orientation::Vertical, 12);
    form.add_css_class("search-options");
    form.append(&scope);
    form.append(&fields);
    form.append(&checks);
    form.append(&actions);
    let popover = gtk::Popover::builder().child(&form).build();
    let button = gtk::MenuButton::builder()
        .icon_name("meron-search-options-symbolic")
        .tooltip_text("Search Options")
        .popover(&popover)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Center)
        .build();
    button.add_css_class("flat");
    button.add_css_class("circular");
    button.add_css_class("search-options-button");
    Options {
        button,
        from,
        to,
        subject,
        tags,
        words,
        after,
        before,
        unread,
        starred,
        attachment,
        scope,
        save,
        search,
    }
}

impl Options {
    fn fill(&self, fields: &Value) {
        let text = |key: &str| fields[key].as_str().unwrap_or_default().to_string();
        self.from.set_text(&text("from"));
        self.to.set_text(&text("to"));
        self.subject.set_text(&text("subject"));
        self.tags.set_text(&text("tags"));
        self.words.set_text(&text("words"));
        self.after.set(&text("after"));
        self.before.set(&text("before"));
        let flag = |key: &str| fields[key].as_bool().unwrap_or(false);
        self.unread.set_active(flag("unread"));
        self.starred.set_active(flag("starred"));
        self.attachment.set_active(flag("has_attachment"));
    }

    fn fields(&self) -> Value {
        json!({
            "from": self.from.text().as_str(),
            "to": self.to.text().as_str(),
            "subject": self.subject.text().as_str(),
            "tags": self.tags.text().as_str(),
            "words": self.words.text().as_str(),
            "after": self.after.value.borrow().clone(),
            "before": self.before.value.borrow().clone(),
            "unread": self.unread.is_active(),
            "starred": self.starred.is_active(),
            "has_attachment": self.attachment.is_active(),
        })
    }
}

/// A date for "After" or "Before", picked from a calendar; empty means any.
#[derive(Clone)]
struct DateRow {
    row: adw::ActionRow,
    label: gtk::Label,
    value: Rc<RefCell<String>>,
}

impl DateRow {
    fn new(title: &str) -> Self {
        let label = gtk::Label::new(Some("Any Date"));
        let calendar = gtk::Calendar::new();
        let clear = gtk::Button::with_label("Any Date");
        clear.add_css_class("flat");
        let picker = gtk::Box::new(gtk::Orientation::Vertical, 6);
        picker.append(&calendar);
        picker.append(&clear);
        let popover = gtk::Popover::builder().child(&picker).build();
        let button = gtk::MenuButton::builder()
            .child(&label)
            .popover(&popover)
            .valign(gtk::Align::Center)
            .build();
        button.add_css_class("flat");
        let row = adw::ActionRow::builder().title(title).build();
        row.add_suffix(&button);
        row.set_activatable_widget(Some(&button));
        let this = DateRow {
            row,
            label,
            value: Rc::default(),
        };
        let (value, shown, menu) = (this.value.clone(), this.label.clone(), popover.clone());
        calendar.connect_day_selected(move |calendar| {
            let date = calendar
                .date()
                .format("%Y-%m-%d")
                .map(|d| d.to_string())
                .unwrap_or_default();
            shown.set_label(&date);
            *value.borrow_mut() = date;
            menu.popdown();
        });
        let (value, shown) = (this.value.clone(), this.label.clone());
        clear.connect_clicked(move |_| {
            shown.set_label("Any Date");
            value.borrow_mut().clear();
            popover.popdown();
        });
        this
    }

    fn set(&self, date: &str) {
        *self.value.borrow_mut() = date.to_string();
        self.label
            .set_label(if date.is_empty() { "Any Date" } else { date });
    }
}

impl Window {
    /// Fill the options from the field when they open, and on "Search" put
    /// what they describe back into the field, which runs the search.
    pub(super) fn wire_search_options(self: &Rc<Self>, field: &SearchField) {
        let options = Rc::new(field.options.clone());
        let popover = field
            .options
            .button
            .popover()
            .expect("options have a popover");
        let (w, form, entry) = (self.clone(), options.clone(), field.entry.clone());
        popover.connect_show(move |_| {
            let (w, form, query) = (w.clone(), form.clone(), entry.text().to_string());
            glib::spawn_future_local(async move {
                match w.core.call("search.parse", json!({ "query": query })).await {
                    Ok(fields) => form.fill(&fields),
                    Err(err) => w.toasts.add_toast(adw::Toast::new(&err)),
                }
            });
        });
        let (w, form, entry) = (self.clone(), options.clone(), field.entry.clone());
        field.options.search.connect_clicked(move |_| {
            let (w, form, entry, popover) =
                (w.clone(), form.clone(), entry.clone(), popover.clone());
            glib::spawn_future_local(async move {
                match w
                    .core
                    .call("search.build", json!({ "fields": form.fields() }))
                    .await
                {
                    Ok(result) => {
                        popover.popdown();
                        entry.set_text(result["query"].as_str().unwrap_or_default());
                        entry.grab_focus();
                    }
                    Err(err) => w.toasts.add_toast(adw::Toast::new(&err)),
                }
            });
        });
    }

    /// The query the options describe, for a caller that does more with it
    /// than the field (the board's "Save Search as Column").
    pub(super) async fn built_query(&self, field: &SearchField) -> Option<String> {
        let result = self
            .core
            .call("search.build", json!({ "fields": field.options.fields() }))
            .await;
        match result {
            Ok(result) => Some(result["query"].as_str().unwrap_or_default().to_string()),
            Err(err) => {
                self.toasts.add_toast(adw::Toast::new(&err));
                None
            }
        }
    }
}
