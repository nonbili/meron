//! How new mail is told: what the core's `mail.newMessages` event becomes on
//! screen, kept apart from GTK so it can be tested.

use serde_json::Value;

/// What to show for a batch of arrivals.
#[derive(Debug, PartialEq)]
pub enum Alert {
    /// Muted account or quiet hours: the list still updates, nothing more.
    None,
    /// The window is in front: a toast says where the mail landed.
    Toast(String),
    /// The window is away: a desktop notification, one per account so a
    /// later batch replaces the one before.
    Notify {
        id: String,
        title: String,
        body: String,
    },
}

pub fn alert(detail: &Value, window_active: bool) -> Alert {
    // GLib takes no NUL inside a string, and mail may carry one.
    let text = |key: &str| {
        let text = detail[key].as_str().unwrap_or_default().replace('\0', "");
        text.trim().to_string()
    };
    let flag = |key: &str| detail[key].as_bool().unwrap_or(false);
    if flag("muted") || flag("quiet") {
        return Alert::None;
    }
    let count = detail["count"].as_u64().unwrap_or(1).max(1);
    if window_active {
        let folder = match text("folderName") {
            name if name.is_empty() => "Inbox".to_string(),
            name => name,
        };
        return Alert::Toast(format!("New mail in {folder} (+{count})"));
    }
    let from = match text("from") {
        from if from.is_empty() => "Unknown sender".to_string(),
        from => from,
    };
    let subject = match text("subject") {
        subject if subject.is_empty() => "(No subject)".to_string(),
        subject => subject,
    };
    let (title, body) = if count > 1 {
        (
            format!("{count} new messages"),
            format!("{from}: {subject}"),
        )
    } else {
        let preview = text("preview");
        let body = if preview.is_empty() {
            subject
        } else {
            format!("{subject}\n{preview}")
        };
        (from, body)
    };
    Alert::Notify {
        id: format!("new-mail-{}", text("account")),
        title,
        body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn one() -> Value {
        json!({
            "account": "ann@x.com",
            "folder": "inbox",
            "folderName": "",
            "count": 1,
            "muted": false,
            "quiet": false,
            "from": "Bob",
            "subject": "Lunch?",
            "preview": "Noon at the usual place",
        })
    }

    #[test]
    fn muted_account_and_quiet_hours_stay_silent() {
        for key in ["muted", "quiet"] {
            let mut detail = one();
            detail[key] = json!(true);
            assert_eq!(alert(&detail, true), Alert::None, "{key}");
            assert_eq!(alert(&detail, false), Alert::None, "{key}");
        }
    }

    #[test]
    fn window_in_front_gets_a_toast_naming_the_folder() {
        assert_eq!(
            alert(&one(), true),
            Alert::Toast("New mail in Inbox (+1)".into())
        );
        let mut detail = one();
        detail["folder"] = json!("Work");
        detail["folderName"] = json!("Work");
        detail["count"] = json!(3);
        assert_eq!(
            alert(&detail, true),
            Alert::Toast("New mail in Work (+3)".into())
        );
    }

    #[test]
    fn one_message_notifies_with_sender_subject_and_preview() {
        assert_eq!(
            alert(&one(), false),
            Alert::Notify {
                id: "new-mail-ann@x.com".into(),
                title: "Bob".into(),
                body: "Lunch?\nNoon at the usual place".into(),
            }
        );
    }

    #[test]
    fn several_messages_notify_with_count_and_newest() {
        let mut detail = one();
        detail["count"] = json!(4);
        assert_eq!(
            alert(&detail, false),
            Alert::Notify {
                id: "new-mail-ann@x.com".into(),
                title: "4 new messages".into(),
                body: "Bob: Lunch?".into(),
            }
        );
    }

    #[test]
    fn nul_characters_are_dropped() {
        let mut detail = one();
        detail["from"] = json!("Bo\u{0}b");
        detail["preview"] = json!("\u{0}");
        let Alert::Notify { title, body, .. } = alert(&detail, false) else {
            panic!("expected a notification");
        };
        assert_eq!((title.as_str(), body.as_str()), ("Bob", "Lunch?"));
    }

    #[test]
    fn missing_fields_get_stand_ins() {
        let detail = json!({ "account": "ann@x.com", "from": " ", "subject": "" });
        assert_eq!(
            alert(&detail, false),
            Alert::Notify {
                id: "new-mail-ann@x.com".into(),
                title: "Unknown sender".into(),
                body: "(No subject)".into(),
            }
        );
    }
}
