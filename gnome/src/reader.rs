//! A mail conversation in the reading pane, as in Meron: the messages as chat
//! bubbles (the other side on the left, yours on the right), the actions Meron
//! keeps above a conversation, and a quick reply at the bottom.

use super::{READABLE_WIDTH, Target, Window, label, scrolled, str_of};
use crate::attachments::Attachments;
use crate::compose::Draft;
use crate::core::Core;
use adw::prelude::*;
use base64::Engine;
use chrono::{Local, NaiveDate, TimeZone};
use gtk::{gio, glib};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use webkit::prelude::*;

/// Where a mail's HTML is loaded from, so the `/media/<key>` addresses the
/// core gives its inline images point at the `meron-media` scheme, which
/// serves the attachment files.
const MAIL_BASE: &str = "meron-media://mail/";

/// How a conversation's bubbles show their messages: the text the core reads
/// out of them, or each message's original formatting.
type ShowFormatted = Rc<dyn Fn(bool)>;

/// Where a mail thread lives. Its id is "account#folder#t.<key>", the key in
/// URL-safe base64, as the desktop app's bridge reads it.
#[derive(Clone)]
struct MailThread {
    account: String,
    folder: String,
    key: String,
}

impl MailThread {
    fn parse(thread_id: &str) -> Option<MailThread> {
        let first = thread_id.find('#')?;
        let last = thread_id.rfind('#')?;
        if last <= first {
            return None;
        }
        let encoded = thread_id[last + 1..].strip_prefix("t.")?;
        let key = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(encoded)
            .ok()?;
        Some(MailThread {
            account: thread_id[..first].to_string(),
            folder: thread_id[first + 1..last].to_string(),
            key: String::from_utf8(key).ok()?,
        })
    }

    /// The parameters every thread call takes.
    fn params(&self) -> Value {
        json!({ "account": self.account, "folder": self.folder, "thread_key": self.key })
    }
}

fn with(mut params: Value, extra: Value) -> Value {
    if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
        params.extend(extra.clone());
    }
    params
}

impl Window {
    pub fn open_mail(self: Rc<Self>, thread: Value, target: Target) {
        let thread_id = str_of(&thread, "thread_id");
        let subject = str_of(&thread, "subject");
        let Some(ids) = MailThread::parse(&thread_id) else {
            let status = adw::StatusPage::builder()
                .icon_name("mail-read-symbolic")
                .title(&subject)
                .description("This kind of message can't be shown here yet.")
                .build();
            self.show(&status, &subject, "mail-read-symbolic", target);
            return;
        };
        glib::spawn_future_local(async move {
            let params = with(ids.params(), json!({ "thread_id": thread_id, "limit": 50 }));
            let messages = match self.core.call("messages.thread", params).await {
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
            let starred = thread["starred"].as_bool().unwrap_or(false);
            let place = Place::of(&thread, &ids);
            let view = self
                .clone()
                .conversation(&ids, &thread_id, &subject, &messages, starred, place);
            self.show(&view, &subject, "mail-read-symbolic", target);

            // Opening a conversation reads it, as in Gmail.
            if thread["unread_count"].as_u64().unwrap_or(0) > 0 {
                let params = with(ids.params(), json!({ "seen": true }));
                if let Err(err) = self.core.call("messages.markRead", params).await {
                    self.toasts.add_toast(adw::Toast::new(&err));
                }
                self.reload_quiet();
            }
        });
    }

    /// The whole conversation: its header, the bubbles, the quick reply.
    fn conversation(
        self: Rc<Self>,
        ids: &MailThread,
        thread_id: &str,
        subject: &str,
        messages: &[Value],
        starred: bool,
        place: Place,
    ) -> gtk::Box {
        let reply = Draft::reply(&ids.account, messages, subject);
        let forward = Draft::forward(&ids.account, messages, subject);
        let other = messages
            .iter()
            .find(|message| !message["outgoing"].as_bool().unwrap_or(false))
            .map(sender_name)
            .unwrap_or_else(|| {
                reply
                    .to
                    .split('<')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_string()
            });

        let bubbles = gtk::Box::new(gtk::Orientation::Vertical, 8);
        // Grows by the replies sent from here, shown before the server has
        // the Sent copy.
        let messages = Rc::new(RefCell::new(messages.to_vec()));
        let shows_formatted = Rc::new(Cell::new(false));
        let fill: ShowFormatted = {
            let (w, bubbles, messages) = (self.clone(), bubbles.clone(), messages.clone());
            let shows_formatted = shows_formatted.clone();
            Rc::new(move |formatted| {
                shows_formatted.set(formatted);
                while let Some(child) = bubbles.first_child() {
                    bubbles.remove(&child);
                }
                let mut day: Option<NaiveDate> = None;
                for message in messages.borrow().iter() {
                    let date = message["date"].as_i64().unwrap_or(0);
                    let this_day = Local
                        .timestamp_opt(date, 0)
                        .single()
                        .map(|when| when.date_naive());
                    if this_day != day {
                        if let Some(this_day) = this_day {
                            let separator = label(
                                &this_day.format("%A, %-d %B").to_string(),
                                &["caption-heading", "dim-label"],
                            );
                            separator.set_xalign(0.5);
                            separator.add_css_class("day-separator");
                            bubbles.append(&separator);
                        }
                        day = this_day;
                    }
                    bubbles.append(&w.bubble(message, formatted));
                }
            })
        };
        fill(false);
        // Only offered when a message has formatting of its own.
        let formatting = messages
            .borrow()
            .iter()
            .any(|message| !str_of(message, "body_html").is_empty())
            .then(|| fill.clone());
        let header = self.clone().conversation_header(
            ids,
            thread_id,
            subject,
            &messages.borrow(),
            starred,
            &other,
            &reply,
            &forward,
            place,
            formatting,
        );
        let column = gtk::Box::new(gtk::Orientation::Vertical, 14);
        column.append(&header);
        column.append(&bubbles);
        let scroll = scrolled(&readable(&column, "conversation"));
        // A conversation opens at its latest message, as a chat does.
        let adjustment = scroll.vadjustment();
        adjustment.connect_upper_notify(|adjustment| {
            adjustment.set_value(adjustment.upper() - adjustment.page_size())
        });

        // The quick reply is as wide as the conversation above it.
        let sent = {
            let (fill, messages) = (fill.clone(), messages.clone());
            Rc::new(move |message: Value| {
                messages.borrow_mut().push(message);
                fill(shows_formatted.get());
            })
        };
        let reply = self.quick_reply(&other, &reply, sent);
        let width = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        width.add_widget(&column);
        width.add_widget(&reply);
        let view = gtk::Box::new(gtk::Orientation::Vertical, 0);
        view.append(&scroll);
        view.append(&readable(&reply, "quick-reply-row"));
        view
    }

    /// Subject, who takes part, and Meron's conversation actions: archive,
    /// delete, add to Tasks, star, and more.
    #[allow(clippy::too_many_arguments)]
    fn conversation_header(
        self: Rc<Self>,
        ids: &MailThread,
        thread_id: &str,
        subject: &str,
        messages: &[Value],
        starred: bool,
        other: &str,
        reply: &Draft,
        forward: &Draft,
        place: Place,
        formatting: Option<ShowFormatted>,
    ) -> gtk::Box {
        let mut people: Vec<String> = Vec::new();
        for message in messages {
            let name = sender_name(message);
            if !people.contains(&name) {
                people.push(name);
            }
        }
        let count = match messages.len() {
            1 => "1 message".to_string(),
            n => format!("{n} messages"),
        };
        let title = gtk::Label::builder()
            .label(subject)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["title-3"])
            .build();
        let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
        names.set_valign(gtk::Align::Center);
        names.set_hexpand(true);
        names.append(&title);
        names.append(&label(
            &format!("{count} · {}", people.join(", ")),
            &["caption", "dim-label"],
        ));

        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        actions.set_valign(gtk::Align::Start);
        if place.archivable {
            let archive = round_button("folder-symbolic", "Archive");
            let (w, params) = (self.clone(), ids.params());
            archive.connect_clicked(move |button| {
                w.clone()
                    .remove_thread(button, "messages.archive", params.clone(), "Archived")
            });
            actions.append(&archive);
        }
        let delete = round_button(
            "user-trash-symbolic",
            if place.delete_is_final {
                "Delete Forever"
            } else {
                "Delete"
            },
        );
        let (w, params) = (self.clone(), ids.params());
        delete.connect_clicked(move |button| {
            if !place.delete_is_final {
                w.clone().remove_thread(
                    button,
                    "messages.delete",
                    params.clone(),
                    "Moved to Trash",
                );
                return;
            }
            // As in Meron: what can't be undone is asked about first.
            let ask = adw::AlertDialog::new(
                Some("Delete Forever?"),
                Some("This conversation will be deleted for good. This can't be undone."),
            );
            ask.add_responses(&[("cancel", "_Cancel"), ("delete", "_Delete")]);
            ask.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
            ask.set_close_response("cancel");
            let (asker, params, button) = (w.clone(), params.clone(), button.clone());
            ask.connect_response(None, move |_, response| {
                if response == "delete" {
                    asker.clone().remove_thread(
                        &button,
                        "messages.delete",
                        params.clone(),
                        "Deleted",
                    );
                }
            });
            ask.present(Some(&w.window));
        });
        actions.append(&delete);

        // Adding to Tasks is real: the task links back to this conversation.
        let task = round_button("checkbox-checked-symbolic", "Add to Tasks");
        let w = self.clone();
        let (account, thread, title_text) = (
            ids.account.clone(),
            thread_id.to_string(),
            subject.to_string(),
        );
        task.connect_clicked(move |_| {
            let w = w.clone();
            let params = json!({ "title": title_text, "account": account, "thread_id": thread });
            glib::spawn_future_local(async move {
                match w.core.call("tasks.create", params).await {
                    Ok(_) => w.toasts.add_toast(adw::Toast::new("Added to Tasks")),
                    Err(err) => w.toasts.add_toast(adw::Toast::new(&err)),
                }
            });
        });
        actions.append(&task);

        let star = gtk::ToggleButton::builder()
            .icon_name(if starred {
                "starred-symbolic"
            } else {
                "non-starred-symbolic"
            })
            .tooltip_text(if starred { "Unstar" } else { "Star" })
            .active(starred)
            .build();
        star.add_css_class("flat");
        star.add_css_class("circular");
        if starred {
            star.add_css_class("star");
        }
        let w = self.clone();
        let star_ids = ids.clone();
        star.connect_toggled(move |star| {
            let on = star.is_active();
            star.set_icon_name(if on {
                "starred-symbolic"
            } else {
                "non-starred-symbolic"
            });
            star.set_tooltip_text(Some(if on { "Unstar" } else { "Star" }));
            if on {
                star.add_css_class("star");
            } else {
                star.remove_css_class("star");
            }
            let w = w.clone();
            let params = with(star_ids.params(), json!({ "starred": on }));
            glib::spawn_future_local(async move {
                if let Err(err) = w.core.call("messages.markStarred", params).await {
                    w.toasts.add_toast(adw::Toast::new(&err));
                }
                w.reload_quiet();
            });
        });
        actions.append(&star);

        // More: replying in the full editor, and marking unread.
        let more_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text("More Actions")
            .popover(
                &gtk::Popover::builder()
                    .child(&more_box)
                    .has_arrow(false)
                    .build(),
            )
            .build();
        more.add_css_class("flat");
        more.add_css_class("circular");
        let item = |icon: &str, text: &str| {
            let button = gtk::Button::builder()
                .child(
                    &adw::ButtonContent::builder()
                        .icon_name(icon)
                        .label(text)
                        .halign(gtk::Align::Start)
                        .build(),
                )
                .build();
            button.add_css_class("flat");
            more_box.append(&button);
            button
        };
        let reply_button = item("mail-reply-sender-symbolic", "Reply");
        let (w, draft) = (self.clone(), reply.clone());
        let menu = more.clone();
        reply_button.connect_clicked(move |_| {
            menu.popdown();
            w.compose(draft.clone());
        });
        let forward_button = item("mail-forward-symbolic", "Forward");
        let (w, draft) = (self.clone(), forward.clone());
        let menu = more.clone();
        forward_button.connect_clicked(move |_| {
            menu.popdown();
            w.compose(draft.clone());
        });
        more_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        if let Some(show) = formatting {
            let toggle = gtk::ToggleButton::builder()
                .child(
                    &adw::ButtonContent::builder()
                        .icon_name("text-html-symbolic")
                        .label("Show Original Formatting")
                        .halign(gtk::Align::Start)
                        .build(),
                )
                .build();
            toggle.add_css_class("flat");
            toggle.connect_toggled(move |toggle| show(toggle.is_active()));
            more_box.append(&toggle);
        }
        // Only while the conversation is in the tab that follows the list.
        let keep = item("tab-new-symbolic", "Keep Open");
        let w = self.clone();
        let menu = more.clone();
        keep.connect_clicked(move |_| {
            menu.popdown();
            w.keep_current();
        });
        let w = self.clone();
        let (shown, owner) = (keep.clone(), more.clone());
        more.popover()
            .expect("popover set")
            .connect_show(move |_| shown.set_visible(w.in_current_tab(&owner)));
        let unread = item("mail-unread-symbolic", "Mark as Unread");
        let w = self.clone();
        let unread_ids = ids.clone();
        let menu = more.clone();
        unread.connect_clicked(move |_| {
            menu.popdown();
            let w = w.clone();
            let params = with(unread_ids.params(), json!({ "seen": false }));
            glib::spawn_future_local(async move {
                if let Err(err) = w.core.call("messages.markRead", params).await {
                    w.toasts.add_toast(adw::Toast::new(&err));
                }
                w.reload_quiet();
            });
        });
        actions.append(&more);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.add_css_class("conversation-head");
        let avatar = adw::Avatar::new(40, Some(other), true);
        avatar.set_valign(gtk::Align::Start);
        header.append(&avatar);
        header.append(&names);
        header.append(&actions);
        header
    }

    /// Meron's quick reply: write below the conversation and send, with the
    /// full editor a click away.
    fn quick_reply(
        self: &Rc<Self>,
        other: &str,
        reply: &Draft,
        sent: Rc<dyn Fn(Value)>,
    ) -> gtk::Box {
        let text = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(9)
            .bottom_margin(9)
            .left_margin(4)
            .right_margin(4)
            .accepts_tab(false)
            .build();
        // A text view has no placeholder of its own.
        let hint = label(&format!("Reply to {other}"), &["dim-label"]);
        hint.set_margin_start(4);
        hint.set_can_target(false);
        let overlay = gtk::Overlay::builder().child(&text).build();
        overlay.add_overlay(&hint);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(180)
            .hexpand(true)
            .child(&overlay)
            .build();

        // feature: compose.attachments
        let attachments = Attachments::new(Vec::new());
        let attach = round_button("mail-attachment-symbolic", "Attach Files");
        let (picking, w) = (attachments.clone(), self.clone());
        attach.connect_clicked(move |_| picking.pick(&w.window, &w.toasts));
        let full = round_button("view-fullscreen-symbolic", "Open Full Editor");
        let send = gtk::Button::from_icon_name("document-send-symbolic");
        send.set_tooltip_text(Some("Send (Ctrl+Enter)"));
        send.add_css_class("circular");
        send.add_css_class("suggested-action");
        send.set_sensitive(false);
        for button in [&attach, &full, &send] {
            button.set_valign(gtk::Align::End);
        }

        let buffer = text.buffer();
        // Something to send: words, or files alone.
        // The attachments keep this, so it holds them weakly.
        let can_send = {
            let (buffer, attachments, ready) =
                (buffer.clone(), attachments.downgrade(), send.clone());
            move || {
                let words = !buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), false)
                    .trim()
                    .is_empty();
                let (files, pending) =
                    attachments.upgrade().map_or((false, false), |attachments| {
                        (!attachments.is_empty(), attachments.is_pending())
                    });
                ready.set_sensitive((words || files) && !pending);
            }
        };
        let shown = hint.clone();
        let on_text = can_send.clone();
        buffer.connect_changed(move |buffer| {
            shown.set_visible(buffer.char_count() == 0);
            on_text();
        });
        attachments.connect_changed(can_send);

        // The draft moves to a tab of its own, as Meron's full editor does.
        let (w, draft) = (self.clone(), reply.clone());
        let (moving, moving_files) = (buffer.clone(), attachments.clone());
        full.connect_clicked(move |_| {
            let body = moving
                .text(&moving.start_iter(), &moving.end_iter(), false)
                .to_string();
            if moving_files.wait_for_pending(&w.toasts) {
                return;
            }
            // Taken out of the box only once the editor has them.
            let opened = w.compose(Draft {
                body,
                attachments: moving_files.files(),
                ..draft.clone()
            });
            if opened {
                moving.set_text("");
                moving_files.clear();
            }
        });

        // feature: compose.send
        let (w, draft) = (self.clone(), reply.clone());
        let (sending, button) = (buffer.clone(), send.clone());
        let (writing, to_full) = (text.clone(), full.clone());
        let (files, attaching) = (attachments.clone(), attach.clone());
        let busy = Rc::new(Cell::new(false));
        let do_send = move || {
            let body = sending
                .text(&sending.start_iter(), &sending.end_iter(), false)
                .to_string();
            // Files still being looked at come first, so a reply of only
            // a file says why it waits.
            if busy.get()
                || files.wait_for_pending(&w.toasts)
                || (body.trim().is_empty() && files.is_empty())
            {
                return;
            }
            // Nobody to answer, as in a thread of only one's own mail: the
            // full editor takes the reply, where someone can be added.
            if draft.to.trim().is_empty() {
                w.toasts
                    .add_toast(adw::Toast::new("Add someone to send it to"));
                to_full.emit_clicked();
                return;
            }
            // While it goes out, the reply can't be changed or moved.
            busy.set(true);
            button.set_sensitive(false);
            writing.set_sensitive(false);
            to_full.set_sensitive(false);
            attaching.set_sensitive(false);
            files.set_locked(true);
            let draft = Draft {
                body,
                attachments: files.files(),
                ..draft.clone()
            };
            let (w, sending, button, writing, to_full, attaching, files, busy, sent) = (
                w.clone(),
                sending.clone(),
                button.clone(),
                writing.clone(),
                to_full.clone(),
                attaching.clone(),
                files.clone(),
                busy.clone(),
                sent.clone(),
            );
            glib::spawn_future_local(async move {
                // The files as they are now, read again: one may have
                // changed since it was attached.
                let (draft, result) = match files.checked().await {
                    Ok(checked) => {
                        let draft = Draft {
                            attachments: checked,
                            ..draft
                        };
                        let result = w.core.call("send", draft.send_params()).await;
                        (draft, result)
                    }
                    Err(err) => (draft, Err(err)),
                };
                busy.set(false);
                writing.set_sensitive(true);
                to_full.set_sensitive(true);
                attaching.set_sensitive(true);
                files.set_locked(false);
                match result {
                    Ok(result) => {
                        sending.set_text("");
                        files.clear();
                        // Shown as sent until the conversation reads the
                        // copy from the server.
                        let attachments: Vec<Value> = draft
                            .attachments
                            .iter()
                            .map(|file| json!({ "filename": file.name, "size": file.size, "sent": true }))
                            .collect();
                        sent(json!({
                            "outgoing": true,
                            "to": draft.to,
                            "body": draft.body,
                            "attachments": attachments,
                            "date": Local::now().timestamp(),
                        }));
                        w.warn_undelivered(&result);
                        w.reload_quiet();
                    }
                    Err(err) => {
                        // The reply stays in the box, to send again.
                        button.set_sensitive(true);
                        w.toasts
                            .add_toast(adw::Toast::new(&format!("Couldn't send: {err}")));
                    }
                }
            });
        };
        let on_click = do_send.clone();
        send.connect_clicked(move |_| on_click());
        let keys = gtk::ShortcutController::new();
        // Ahead of the text view, which takes Return for a new line.
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<Control>Return"),
            Some(gtk::CallbackAction::new(move |_, _| {
                do_send();
                glib::Propagation::Stop
            })),
        ));
        text.add_controller(keys);

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        bar.append(&attach);
        bar.append(&scroll);
        bar.append(&full);
        bar.append(&send);
        // The files sit in the reply's card, above what is written.
        let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
        card.add_css_class("quick-reply");
        card.append(attachments.widget());
        card.append(&bar);
        attachments.accept_drops(&card, &self.toasts);
        card
    }
}

impl Window {
    /// Archive or delete the conversation `from` is in, then close its tab.
    fn remove_thread(
        self: Rc<Self>,
        from: &impl IsA<gtk::Widget>,
        method: &'static str,
        params: Value,
        done: &'static str,
    ) {
        let from = from.clone().upcast::<gtk::Widget>();
        glib::spawn_future_local(async move {
            match self.core.call(method, params).await {
                Ok(_) => {
                    let page = (0..self.tabs.n_pages())
                        .map(|at| self.tabs.nth_page(at))
                        .find(|page| from.is_ancestor(&page.child()));
                    if let Some(page) = page {
                        self.tabs.close_page(&page);
                    }
                    self.toasts.add_toast(adw::Toast::new(done));
                    self.reload_quiet();
                }
                Err(err) => self.toasts.add_toast(adw::Toast::new(&err)),
            }
        });
    }

    // feature: mail.save-attachment
    /// Save an attachment where the user picks, copied from the file the core
    /// keeps for it.
    fn save_attachment(self: &Rc<Self>, key: &str, filename: &str) {
        let Some(source) = self.core.profile.media_file(key) else {
            self.toasts
                .add_toast(adw::Toast::new("This attachment isn't available"));
            return;
        };
        let dialog = gtk::FileDialog::builder()
            .initial_name(filename)
            .modal(true)
            .build();
        let w = self.clone();
        dialog.save(
            Some(&self.window),
            None::<&gio::Cancellable>,
            move |chosen| {
                // Nothing chosen: the dialog was canceled.
                let Ok(target) = chosen else { return };
                glib::spawn_future_local(async move {
                    let (copy, _progress) = gio::File::for_path(&source).copy_future(
                        &target,
                        gio::FileCopyFlags::OVERWRITE,
                        glib::Priority::DEFAULT,
                    );
                    match copy.await {
                        Ok(()) => w.toasts.add_toast(adw::Toast::new("Attachment saved")),
                        Err(err) => w.toasts.add_toast(adw::Toast::new(err.message())),
                    }
                });
            },
        );
    }

    /// One message as a bubble: the other side's on the left with their
    /// avatar, yours on the right, drafts dashed. `formatted` shows its
    /// original formatting where it has any, else the text the core reads out
    /// of it.
    fn bubble(self: &Rc<Self>, message: &Value, formatted: bool) -> gtk::Box {
        let html = str_of(message, "body_html");
        let formatted = formatted && !html.is_empty();
        let card = bubble_card(message, formatted.then(|| self.mail_html_view(&html)));
        let files = self.attachment_list(message, &html);
        if let Some(files) = files {
            card.append(&files);
        }
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let outgoing = message["outgoing"].as_bool().unwrap_or(false);
        row.set_halign(if formatted {
            gtk::Align::Fill
        } else if outgoing {
            gtk::Align::End
        } else {
            gtk::Align::Start
        });
        if !outgoing {
            let avatar = adw::Avatar::new(32, Some(&sender_name(message)), true);
            avatar.set_valign(gtk::Align::End);
            row.append(&avatar);
        }
        row.append(&card);
        row
    }

    /// A message's files, each saved with a click. Images its formatting
    /// already shows inline aren't counted, as in Meron.
    fn attachment_list(self: &Rc<Self>, message: &Value, html: &str) -> Option<gtk::FlowBox> {
        let files: Vec<&Value> = message["attachments"]
            .as_array()?
            .iter()
            .filter(|file| {
                let key = str_of(file, "key");
                key.is_empty() || !html.contains(&format!("/media/{key}"))
            })
            .collect();
        if files.is_empty() {
            return None;
        }
        let list = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(3)
            .build();
        list.add_css_class("attachments");
        for file in files {
            let (key, name) = (str_of(file, "key"), str_of(file, "filename"));
            let name = if name.is_empty() {
                "Attachment".to_string()
            } else {
                name
            };
            let size = glib::format_size(file["size"].as_u64().unwrap_or(0));
            let button = gtk::Button::builder()
                .child(
                    &adw::ButtonContent::builder()
                        .icon_name("mail-attachment-symbolic")
                        .label(format!("{name} · {size}"))
                        .build(),
                )
                .tooltip_text(format!("Save {name}…"))
                .build();
            if key.is_empty() {
                button.set_sensitive(false);
                button.set_tooltip_text(Some(if file["sent"].as_bool().unwrap_or(false) {
                    "Sent"
                } else if file["oversized"].as_bool().unwrap_or(false) {
                    "Too large to keep on this computer"
                } else {
                    "Not downloaded yet"
                }));
            }
            let w = self.clone();
            button.connect_clicked(move |_| w.save_attachment(&key, &name));
            list.append(&button);
        }
        Some(list)
    }

    /// A message's original formatting, as the core cleaned it: no scripts,
    /// and remote images only where the account allows them.
    fn mail_html_view(&self, html: &str) -> webkit::WebView {
        serve_media(&self.core);
        let web = webkit::WebView::new();
        if let Some(settings) = WebViewExt::settings(&web) {
            // The mail's own scripts never run; only the measuring below does.
            settings.set_enable_javascript_markup(false);
        }
        web.set_hexpand(true);
        web.set_size_request(-1, 120);
        web.load_html(html, Some(MAIL_BASE));
        crate::open_links_outside(&web);
        // A web view doesn't grow with its page, so it takes the page's height
        // once loaded.
        web.connect_load_changed(|web, event| {
            if event != webkit::LoadEvent::Finished {
                return;
            }
            let sized = web.clone();
            web.evaluate_javascript(
                "document.documentElement.scrollHeight",
                None,
                None,
                None::<&gio::Cancellable>,
                move |height| {
                    let height = height.map(|value| value.to_int32()).unwrap_or(480);
                    sized.set_size_request(-1, height.clamp(40, 20_000));
                },
            );
        });
        web
    }
}

/// Serve the attachment files to the web views showing mail, at
/// meron-media://mail/media/<key>. Set up once, the first time it's needed.
fn serve_media(core: &Arc<Core>) {
    thread_local!(static SERVING: Cell<bool> = const { Cell::new(false) });
    if SERVING.replace(true) {
        return;
    }
    let Some(context) = webkit::WebContext::default() else {
        return;
    };
    let core = core.clone();
    context.register_uri_scheme("meron-media", move |request| {
        let path = request
            .path()
            .map(|path| path.to_string())
            .unwrap_or_default();
        let file = path
            .strip_prefix("/media/")
            .and_then(|key| core.profile.media_file(key));
        match file.and_then(|file| std::fs::read(file).ok()) {
            Some(data) => {
                let (kind, _) = gio::content_type_guess(Some(path.as_str()), Some(data.as_slice()));
                let mime = gio::content_type_get_mime_type(&kind);
                let length = data.len() as i64;
                let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(data));
                request.finish(&stream, length, mime.as_deref());
            }
            None => {
                let mut missing =
                    glib::Error::new(gio::IOErrorEnum::NotFound, "No such attachment");
                request.finish_error(&mut missing);
            }
        }
    });
}

/// Where a conversation sits, which decides what archiving and deleting do.
#[derive(Clone, Copy)]
struct Place {
    /// Not for mail that's already archived, nor for local folders, which
    /// have no Archive.
    archivable: bool,
    /// In Trash, in Drafts, and in local folders, deleting is for good.
    delete_is_final: bool,
}

impl Place {
    fn of(thread: &Value, ids: &MailThread) -> Place {
        let role = str_of(thread, "folder_role");
        let local = ids.account == "local";
        Place {
            archivable: !local && role != "archive",
            delete_is_final: local || role == "trash" || role == "drafts",
        }
    }
}

/// The bubble's card: who wrote it and when, then the message, as text or in
/// `web` with its original formatting.
fn bubble_card(message: &Value, web: Option<webkit::WebView>) -> gtk::Box {
    let outgoing = message["outgoing"].as_bool().unwrap_or(false);
    let draft = str_of(message, "folder_role") == "drafts";
    let name = sender_name(message);
    let date = message["date"].as_i64().unwrap_or(0);
    let time = Local
        .timestamp_opt(date, 0)
        .single()
        .map(|when| when.format("%H:%M").to_string())
        .unwrap_or_default();

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    if outgoing {
        let to = str_of(message, "to");
        let to = to
            .split('<')
            .next()
            .unwrap_or_default()
            .trim()
            .trim_matches('"')
            .to_string();
        if !to.is_empty() {
            head.append(&label(&format!("To {to}"), &["caption", "dim-label"]));
        }
    } else {
        head.append(&label(&name, &["sender"]));
    }
    if draft {
        head.append(&label("Draft", &["caption-heading", "accent"]));
    }
    let when = label(&time, &["caption", "dim-label"]);
    when.set_hexpand(true);
    when.set_xalign(1.0);
    head.append(&when);

    let body = str_of(message, "body");
    let body = body.trim_end();
    let text: gtk::Widget = match web {
        Some(web) => web.upcast(),
        None => gtk::Label::builder()
            .label(if body.is_empty() { "(No text)" } else { body })
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .max_width_chars(64)
            .selectable(true)
            .build()
            .upcast(),
    };

    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("bubble");
    card.add_css_class(if draft {
        "bubble-draft"
    } else if outgoing {
        "bubble-out"
    } else {
        "bubble-in"
    });
    card.append(&head);
    card.append(&text);
    card.set_hexpand(text.hexpands());
    card
}

fn sender_name(message: &Value) -> String {
    let name = str_of(message, "from_name");
    if name.is_empty() {
        str_of(message, "from_addr")
    } else {
        name
    }
}

/// `child` at a readable width, kept on the left of a wide pane like the
/// feed cards (a clamp centers what it holds, so a spacer takes the rest).
/// A conversation's column: no wider than reads well, kept on the left.
pub fn readable(child: &impl IsA<gtk::Widget>, class: &str) -> crate::readable::Readable {
    let column = crate::readable::Readable::new(child, READABLE_WIDTH);
    column.add_css_class(class);
    column
}

fn round_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(tooltip));
    button.add_css_class("flat");
    button.add_css_class("circular");
    button
}
