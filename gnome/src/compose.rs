//! What a new message, a reply or a forward starts with, picked from a
//! conversation the way Meron picks it, and what the core's `send` takes.

use super::attachments::{Attached, Attachments};
use super::{Mailbox, Window, str_of};
use adw::prelude::*;
use chrono::{Local, TimeZone};
use gtk::glib;
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;

/// Marks a forwarded message in the body, as Meron's other apps write it.
const FORWARDED_MESSAGE_MARKER: &str = "---------- Forwarded message ---------";

/// A message being written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    /// The account it goes out from; empty lets the composer pick one.
    pub account: String,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    /// What keeps a reply in its conversation for every mail app.
    pub in_reply_to: String,
    pub references: String,
    pub attachments: Vec<Attached>,
}

impl Draft {
    /// A new message to someone.
    pub fn to(recipient: &str) -> Draft {
        Draft {
            to: recipient.to_string(),
            ..Draft::default()
        }
    }

    /// A reply to the conversation, from the account it is in.
    pub fn reply(account: &str, messages: &[Value], subject: &str) -> Draft {
        let target = reply_target(messages);
        let (to, cc) = target.map(recipients).unwrap_or_default();
        let (in_reply_to, references) = target.map(threading).unwrap_or_default();
        Draft {
            account: account.to_string(),
            to,
            cc,
            subject: reply_subject(subject),
            in_reply_to,
            references,
            ..Draft::default()
        }
    }

    /// The conversation's latest message, passed on with its headers.
    pub fn forward(account: &str, messages: &[Value], subject: &str) -> Draft {
        Draft {
            account: account.to_string(),
            subject: forward_subject(subject),
            body: latest_sent(messages)
                .filter(|message| may_quote(message))
                .map(forwarded_body)
                .unwrap_or_default(),
            ..Draft::default()
        }
    }

    /// What the core's `send` takes. The core fills in the sender's address
    /// and name from the account.
    pub fn send_params(&self) -> Value {
        json!({
            "account": self.account,
            "to": self.to,
            "cc": self.cc,
            "bcc": self.bcc,
            "subject": self.subject,
            "body": self.body,
            "in_reply_to": self.in_reply_to,
            "references": self.references,
            "attachments": self.attachments.iter().map(Attached::param).collect::<Vec<_>>(),
        })
    }
}

/// The conversation's latest message, whoever sent it. Drafts never count,
/// as they were never sent.
fn latest_sent(messages: &[Value]) -> Option<&Value> {
    messages
        .iter()
        .rev()
        .find(|message| message["folder_role"].as_str() != Some("drafts"))
}

/// The message a reply answers: the latest one from someone else, preferring
/// one that takes replies, so a no-reply notice or a bounce doesn't take it.
/// Drafts never count, as they were never sent.
pub fn reply_target(messages: &[Value]) -> Option<&Value> {
    let sent: Vec<&Value> = messages
        .iter()
        .filter(|message| message["folder_role"].as_str() != Some("drafts"))
        .collect();
    let received: Vec<&Value> = sent
        .iter()
        .copied()
        .filter(|message| !message["outgoing"].as_bool().unwrap_or(false))
        .collect();
    received
        .iter()
        .rev()
        .find(|message| message["reply"]["accepts_replies"].as_bool() != Some(false))
        .or(received.last())
        .or(sent.last())
        .copied()
}

/// Whom a reply goes to, as the core worked it out (the Reply-To header,
/// and no one of our own).
fn recipients(message: &Value) -> (String, String) {
    let reply = &message["reply"];
    if reply.is_object() {
        return (text(reply, "to"), text(reply, "cc"));
    }
    (sender(message), String::new())
}

/// The parent's Message-ID, and its ancestry with the parent added.
fn threading(message: &Value) -> (String, String) {
    let parent = text(message, "message_id").trim().to_string();
    if parent.is_empty() {
        return (String::new(), String::new());
    }
    let mut references: Vec<&str> = message["references"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    if !references.contains(&parent.as_str()) {
        references.push(&parent);
    }
    let references = references.join(" ");
    (parent, references)
}

pub fn reply_subject(subject: &str) -> String {
    if subject.to_lowercase().starts_with("re:") {
        subject.to_string()
    } else {
        format!("Re: {subject}")
    }
}

fn forward_subject(subject: &str) -> String {
    let subject = subject.trim();
    let lower = subject.to_lowercase();
    if subject.is_empty() {
        "Fwd: (no subject)".to_string()
    } else if lower.starts_with("fwd:") || lower.starts_with("fw:") {
        subject.to_string()
    } else {
        format!("Fwd: {subject}")
    }
}

/// Decrypted mail is passed on only when its sender is shown to have written
/// it, as in Meron's other apps.
fn may_quote(message: &Value) -> bool {
    let crypto = &message["crypto"];
    !crypto["encrypted"].as_bool().unwrap_or(false)
        || crypto["trust"].as_str() != Some("unconfirmed")
}

fn forwarded_body(message: &Value) -> String {
    let date = Local
        .timestamp_opt(message["date"].as_i64().unwrap_or(0), 0)
        .single()
        .map(|when| when.format("%A, %-d %B %Y at %H:%M").to_string())
        .unwrap_or_default();
    let subject = match text(message, "subject") {
        subject if subject.trim().is_empty() => "(no subject)".to_string(),
        subject => subject,
    };
    let header: Vec<String> = [
        ("From", sender(message)),
        ("Date", date),
        ("Subject", subject),
        ("To", text(message, "to")),
        ("Cc", text(message, "cc")),
    ]
    .into_iter()
    .filter(|(_, value)| !value.trim().is_empty())
    .map(|(name, value)| format!("{name}: {value}"))
    .collect();
    format!(
        "\n\n{FORWARDED_MESSAGE_MARKER}\n{}\n\n{}",
        header.join("\n"),
        text(message, "body")
    )
}

fn sender(message: &Value) -> String {
    let (name, address) = (text(message, "from_name"), text(message, "from_addr"));
    if name.is_empty() {
        address
    } else {
        format!("{name} <{address}>")
    }
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

/// Accounts mail can go out from: not feeds, not the local folders, and not
/// one waiting to be signed in again.
pub fn sendable(account: &Value) -> bool {
    account["provider"].as_str() != Some("rss")
        && account["auth_type"].as_str() != Some("rss")
        && account["id"].as_str() != Some("local")
        && account["needs_reconnect"].as_bool() != Some(true)
}

impl Window {
    // feature: compose.send
    /// A new message, in a tab of its own as in Meron, so reading and switching
    /// threads go on while it is open. Whether it opened: with no account to
    /// send from, it doesn't.
    pub fn compose(self: &Rc<Self>, draft: Draft) -> bool {
        let accounts: Vec<Value> = self
            .accounts
            .borrow()
            .iter()
            .filter(|account| sendable(account))
            .cloned()
            .collect();
        if accounts.is_empty() {
            self.toasts
                .add_toast(adw::Toast::new("Add a mail account to send mail"));
            self.clone().add_account();
            return false;
        }
        let ids: Vec<String> = accounts.iter().map(|a| str_of(a, "id")).collect();
        // A reply belongs to its thread's account; from another address it
        // would land in that thread as a stranger.
        let replying = !draft.in_reply_to.is_empty() && !draft.account.is_empty();
        if replying && !ids.contains(&draft.account) {
            self.toasts.add_toast(adw::Toast::new(&format!(
                "Sign in to {} again to reply from it",
                draft.account
            )));
            return false;
        }
        let names: Vec<String> = accounts
            .iter()
            .map(|account| match str_of(account, "email") {
                email if email.is_empty() => str_of(account, "display_name"),
                email => email,
            })
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        // From the reply's account, else the mailbox shown, else the first.
        let shown = match &*self.mailbox.borrow() {
            Mailbox::Account { id, .. } => id.clone(),
            Mailbox::Unified => String::new(),
        };
        let chosen = ids
            .iter()
            .position(|id| *id == draft.account)
            .or_else(|| ids.iter().position(|id| *id == shown))
            .unwrap_or(0);
        let from = adw::ComboRow::builder()
            .title("From")
            .model(&gtk::StringList::new(&names))
            .selected(chosen as u32)
            .build();

        let to = adw::EntryRow::builder().title("To").text(&draft.to).build();
        let copies = gtk::ToggleButton::builder()
            .label("Cc, Bcc")
            .tooltip_text("Show Cc and Bcc")
            .valign(gtk::Align::Center)
            .active(!draft.cc.is_empty() || !draft.bcc.is_empty())
            .build();
        copies.add_css_class("flat");
        to.add_suffix(&copies);
        let cc = adw::EntryRow::builder().title("Cc").text(&draft.cc).build();
        let bcc = adw::EntryRow::builder()
            .title("Bcc")
            .text(&draft.bcc)
            .build();
        copies
            .bind_property("active", &cc, "visible")
            .sync_create()
            .build();
        copies
            .bind_property("active", &bcc, "visible")
            .sync_create()
            .build();
        let subject = adw::EntryRow::builder().title("Subject").build();
        let fields = gtk::ListBox::new();
        fields.add_css_class("boxed-list");
        fields.set_selection_mode(gtk::SelectionMode::None);
        for row in [
            from.upcast_ref::<gtk::Widget>(),
            to.upcast_ref(),
            cc.upcast_ref(),
            bcc.upcast_ref(),
            subject.upcast_ref(),
        ] {
            fields.append(row);
        }
        let body = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(14)
            .bottom_margin(14)
            .left_margin(14)
            .right_margin(14)
            .build();
        body.add_css_class("compose-body");
        let body_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&body)
            .build();
        body_scroll.add_css_class("card");
        // feature: compose.attachments
        let attachments = Attachments::new(draft.attachments.clone());
        let form = gtk::Box::new(gtk::Orientation::Vertical, 12);
        form.add_css_class("compose-form");
        form.append(&fields);
        form.append(&body_scroll);
        form.append(attachments.widget());

        let attach = gtk::Button::from_icon_name("mail-attachment-symbolic");
        attach.set_tooltip_text(Some("Attach Files"));
        attach.add_css_class("flat");
        let (picking, w) = (attachments.clone(), self.clone());
        attach.connect_clicked(move |_| picking.pick(&w.window, &w.toasts));
        let discard = gtk::Button::with_label("Discard");
        discard.add_css_class("flat");
        let send_label = adw::ButtonContent::builder()
            .icon_name("mail-send-symbolic")
            .label("Send")
            .build();
        let send = gtk::Button::builder()
            .child(&send_label)
            .tooltip_text("Send (Ctrl+Enter)")
            .build();
        send.add_css_class("suggested-action");
        send.add_css_class("pill");
        let actions = gtk::ActionBar::new();
        actions.pack_start(&attach);
        actions.pack_end(&send);
        actions.pack_end(&discard);

        body.buffer().set_text(&draft.body);
        // The cursor goes above a forwarded message, not below it.
        body.buffer().place_cursor(&body.buffer().start_iter());

        let view = gtk::Box::new(gtk::Orientation::Vertical, 0);
        view.append(&form);
        view.append(&actions);
        let page = self.open_tab(&view, "New message", "document-edit-symbolic");
        attachments.accept_drops(&view, &self.toasts);

        // The tab is named after the subject as it is typed, as in Meron.
        let named = page.clone();
        subject.connect_changed(move |entry| {
            let text = entry.text();
            let title = if text.is_empty() {
                "New message".to_string()
            } else {
                text.to_string()
            };
            named.set_title(&title);
            named.set_tooltip(&glib::markup_escape_text(&title));
        });
        let tabs = self.tabs.clone();
        let closing = page.clone();
        discard.connect_clicked(move |_| tabs.close_page(&closing));

        let busy = Rc::new(Cell::new(false));
        let send_now = {
            let w = self.clone();
            let (to, cc, bcc, subject, body) = (
                to.clone(),
                cc.clone(),
                bcc.clone(),
                subject.clone(),
                body.clone(),
            );
            let attachments = attachments.clone();
            let (send, send_label) = (send.clone(), send_label.clone());
            let threading = (draft.in_reply_to.clone(), draft.references.clone());
            move || {
                if busy.get() || attachments.wait_for_pending(&w.toasts) {
                    return;
                }
                let copies = cc.is_visible();
                let buffer = body.buffer();
                let draft = Draft {
                    account: ids[from.selected() as usize].clone(),
                    to: to.text().to_string(),
                    cc: if copies {
                        cc.text().to_string()
                    } else {
                        String::new()
                    },
                    bcc: if copies {
                        bcc.text().to_string()
                    } else {
                        String::new()
                    },
                    subject: subject.text().to_string(),
                    body: buffer
                        .text(&buffer.start_iter(), &buffer.end_iter(), false)
                        .to_string(),
                    in_reply_to: threading.0.clone(),
                    references: threading.1.clone(),
                    attachments: attachments.files(),
                };
                if draft.to.trim().is_empty() {
                    w.toasts
                        .add_toast(adw::Toast::new("Add someone to send it to"));
                    to.grab_focus();
                    return;
                }
                busy.set(true);
                send.set_sensitive(false);
                send_label.set_label("Sending…");
                // The files stay as they are while it goes out.
                attachments.set_locked(true);
                let (w, page, send, send_label, busy, attachments) = (
                    w.clone(),
                    page.clone(),
                    send.clone(),
                    send_label.clone(),
                    busy.clone(),
                    attachments.clone(),
                );
                glib::spawn_future_local(async move {
                    let result = match attachments.checked().await {
                        Ok(files) => {
                            let draft = Draft {
                                attachments: files,
                                ..draft
                            };
                            w.core.call("send", draft.send_params()).await
                        }
                        Err(err) => Err(err),
                    };
                    busy.set(false);
                    attachments.set_locked(false);
                    match result {
                        Ok(result) => {
                            w.tabs.close_page(&page);
                            w.toasts.add_toast(adw::Toast::new("Sent"));
                            w.warn_undelivered(&result);
                            w.clone().reload_quiet();
                        }
                        Err(err) => {
                            // The message stays open, to send again.
                            send.set_sensitive(true);
                            send_label.set_label("Send");
                            w.toasts
                                .add_toast(adw::Toast::new(&format!("Couldn't send: {err}")));
                        }
                    }
                });
            }
        };
        let send_now = Rc::new(send_now);
        let on_click = send_now.clone();
        send.connect_clicked(move |_| on_click());
        let keys = gtk::ShortcutController::new();
        keys.set_scope(gtk::ShortcutScope::Managed);
        // Ahead of the text view, which takes Return for a new line.
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<Control>Return"),
            Some(gtk::CallbackAction::new(move |_, _| {
                send_now();
                glib::Propagation::Stop
            })),
        ));
        view.add_controller(keys);

        // Set after the tab exists, so it takes the subject's name.
        subject.set_text(&draft.subject);
        if draft.to.is_empty() {
            to.grab_focus();
        } else if draft.subject.is_empty() {
            subject.grab_focus();
        } else {
            body.grab_focus();
        }
        true
    }

    /// Says who a sent message didn't reach: encrypted mail goes out once
    /// per Bcc, and some copies can be refused, or lost before the server
    /// confirmed them, after the rest went out.
    pub fn warn_undelivered(&self, result: &Value) {
        if let Some(text) = undelivered_warning(result) {
            self.toasts.add_toast(adw::Toast::new(&text));
        }
    }
}

/// Who a send missed, apart from who may have it already: sending those
/// again could deliver a duplicate.
fn undelivered_warning(result: &Value) -> Option<String> {
    let list = |key: &str| -> Vec<&str> {
        result[key]
            .as_array()
            .map(|list| list.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    };
    let (missed, unconfirmed) = (list("undelivered"), list("unconfirmed"));
    let mut parts = Vec::new();
    if !missed.is_empty() {
        parts.push(format!("Not delivered to {}", missed.join(", ")));
    }
    if !unconfirmed.is_empty() {
        parts.push(format!(
            "Delivery to {} couldn't be confirmed. They may already have it, so sending again could give them a duplicate",
            unconfirmed.join(", ")
        ));
    }
    (!parts.is_empty()).then(|| parts.join(". "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_refused_copies_from_unconfirmed_ones() {
        assert_eq!(undelivered_warning(&json!({ "ok": true })), None);
        let text = undelivered_warning(&json!({
            "undelivered": ["a@example.com"],
            "unconfirmed": ["b@example.com"],
        }))
        .unwrap();
        assert!(text.starts_with("Not delivered to a@example.com. Delivery to b@example.com"));
    }

    fn received(id: &str, from: &str, accepts: bool) -> Value {
        json!({
            "message_id": id,
            "from_addr": from,
            "outgoing": false,
            "reply": { "to": from, "cc": "", "accepts_replies": accepts },
        })
    }

    #[test]
    fn reply_answers_latest_message_that_takes_replies() {
        let messages = [
            received("<a@x>", "ann@x.com", true),
            json!({ "message_id": "<b@me>", "outgoing": true }),
            received("<c@x>", "no-reply@x.com", false),
        ];
        let draft = Draft::reply("acc", &messages, "Plans");
        assert_eq!(draft.to, "ann@x.com");
        assert_eq!(draft.in_reply_to, "<a@x>");
        assert_eq!(draft.subject, "Re: Plans");
        assert_eq!(draft.account, "acc");
    }

    #[test]
    fn reply_skips_drafts_and_falls_back_to_own_message() {
        let mut draft = received("<d@me>", "ann@x.com", true);
        draft["folder_role"] = json!("drafts");
        let own =
            json!({ "message_id": "<b@me>", "outgoing": true, "reply": { "to": "bob@x.com" } });
        let messages = [own, draft];
        assert_eq!(reply_target(&messages).unwrap()["message_id"], "<b@me>");
    }

    #[test]
    fn reply_links_whole_ancestry() {
        let mut parent = received("<c@x>", "ann@x.com", true);
        parent["references"] = json!("<a@x> <b@x>");
        let draft = Draft::reply("acc", &[parent], "Re: Plans");
        assert_eq!(draft.references, "<a@x> <b@x> <c@x>");
        assert_eq!(draft.subject, "Re: Plans");
    }

    #[test]
    fn forward_keeps_headers_and_body() {
        let message = json!({
            "from_name": "Ann",
            "from_addr": "ann@x.com",
            "to": "me@y.com",
            "subject": "Plans",
            "body": "See you.",
            "date": 0,
        });
        let draft = Draft::forward("acc", &[message], "Plans");
        assert_eq!(draft.subject, "Fwd: Plans");
        assert!(draft.to.is_empty());
        assert!(draft.body.contains(FORWARDED_MESSAGE_MARKER));
        assert!(draft.body.contains("From: Ann <ann@x.com>"));
        assert!(draft.body.contains("To: me@y.com"));
        assert!(!draft.body.contains("Cc:"));
        assert!(draft.body.ends_with("See you."));
    }

    #[test]
    fn forward_takes_latest_message_even_own_or_no_reply() {
        let thread = [
            json!({ "from_addr": "ann@x.com", "body": "first" }),
            json!({ "from_addr": "me@y.com", "outgoing": true, "body": "mine" }),
            json!({ "from_addr": "me@y.com", "folder_role": "drafts", "body": "draft" }),
        ];
        assert!(Draft::forward("acc", &thread, "x").body.ends_with("mine"));
        let notice = [
            json!({ "from_addr": "ann@x.com", "body": "first" }),
            json!({
                "from_addr": "noreply@x.com",
                "reply": { "accepts_replies": false },
                "body": "notice",
            }),
        ];
        assert!(Draft::forward("acc", &notice, "x").body.ends_with("notice"));
    }

    #[test]
    fn only_mail_accounts_send() {
        assert!(sendable(
            &json!({ "id": "ann@x.com", "provider": "custom" })
        ));
        assert!(!sendable(&json!({ "id": "feeds", "provider": "rss" })));
        assert!(!sendable(&json!({ "id": "local" })));
        assert!(!sendable(
            &json!({ "id": "a@x.com", "needs_reconnect": true })
        ));
    }

    #[test]
    fn forward_leaves_out_unconfirmed_decrypted_mail() {
        let message = json!({
            "body": "secret",
            "crypto": { "encrypted": true, "trust": "unconfirmed" },
        });
        assert!(Draft::forward("acc", &[message], "x").body.is_empty());
    }
}
