//! Emoji reactions sent as mail, in the format Gmail documents
//! (<https://developers.google.com/workspace/gmail/reactions/format>): a reply
//! whose `text/vnd.google.email-reaction+json` part names one emoji, beside
//! ordinary text for clients that don't know the format.
//!
//! A reaction is shown on the message it answers when both are on the same
//! page of a thread. Otherwise it stays the ordinary message it also is, so
//! none is ever hidden.

use std::collections::HashMap;
use std::sync::LazyLock;

use mailparse::{DispositionType, ParsedMail};
use regex::Regex;

use crate::thread_read::ThreadMessage;

const REACTION_MIME: &str = "text/vnd.google.email-reaction+json";

/// The longest real sequences (families, subdivision flags) stay well below
/// this; joiners would otherwise let one "emoji" grow without end.
const MAX_EMOJI_CHARS: usize = 32;

/// One emoji sequence of Unicode TR51: a flag, a keycap, or pictographs with
/// their modifiers and tags, joined by ZWJ.
static EMOJI: LazyLock<Regex> = LazyLock::new(|| {
    let element = r"[\p{Extended_Pictographic}\p{Emoji_Modifier}](?:\p{Emoji_Modifier}|\x{FE0F})?(?:[\x{E0020}-\x{E007E}]+\x{E007F})?";
    Regex::new(&format!(
        r"^(?:\p{{Regional_Indicator}}{{2}}|[0-9#*]\x{{FE0F}}?\x{{20E3}}|{element}(?:\x{{200D}}{element})*)$"
    ))
    .expect("the emoji pattern compiles")
});

/// A reaction as the message it answers carries it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MessageReaction {
    pub emoji: String,
    pub from_name: String,
    pub from_addr: String,
    /// Sent by this account.
    pub outgoing: bool,
}

/// One unread mail behind a message of a page.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UnreadMail {
    /// A message id, as `mail.markRead` takes it.
    pub id: String,
    pub folder_id: String,
}

/// The emoji of a message's reaction part; `None` when it has no valid one,
/// which leaves the message an ordinary mail.
pub(crate) fn reaction_of(part: &ParsedMail) -> Option<String> {
    // An attached mail's reaction, at any depth, is not this message's.
    if part.get_content_disposition().disposition == DispositionType::Attachment {
        return None;
    }
    if !part.subparts.is_empty() {
        return part.subparts.iter().find_map(reaction_of);
    }
    if !part.ctype.mimetype.eq_ignore_ascii_case(REACTION_MIME) {
        return None;
    }
    parse_reaction(&part.get_body_raw().ok()?)
}

fn parse_reaction(json: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(json).ok()?;
    // Exactly the integer 1: another version may mean something else.
    if value.get("version")?.as_u64()? != 1 {
        return None;
    }
    let emoji = value.get("emoji")?.as_str()?;
    (emoji.chars().count() <= MAX_EMOJI_CHARS && EMOJI.is_match(emoji)).then(|| emoji.to_string())
}

pub(crate) fn id_key(message_id: &str) -> String {
    message_id
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_ascii_lowercase()
}

/// Move each reaction of a page onto the message it answers. `messages` come
/// with their reaction's emoji, if they are one. One that answers a message
/// not on the page, or another reaction, stays a message.
///
/// An unread reaction makes its message unread: that is what brings the reader
/// to it, and `unread_mails` names what reading the message then reads.
pub(crate) fn fold(messages: Vec<(ThreadMessage, Option<String>)>) -> Vec<ThreadMessage> {
    let targets: HashMap<String, usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, (message, emoji))| emoji.is_none() && !message.message_id.trim().is_empty())
        .map(|(index, (message, _))| (id_key(&message.message_id), index))
        .collect();
    let mut kept: Vec<Option<ThreadMessage>> = Vec::with_capacity(messages.len());
    let mut folded: Vec<(usize, MessageReaction, Option<UnreadMail>)> = Vec::new();
    for (message, emoji) in messages {
        let target = targets.get(&id_key(&message.in_reply_to));
        if let (Some(emoji), Some(&target)) = (emoji, target) {
            folded.push((
                target,
                MessageReaction {
                    emoji,
                    from_name: message.from_name,
                    from_addr: message.from_addr,
                    outgoing: message.outgoing,
                },
                message.unread.then_some(UnreadMail {
                    id: message.id,
                    folder_id: message.folder_id,
                }),
            ));
            kept.push(None);
        } else {
            kept.push(Some(message));
        }
    }
    for (target, reaction, unread) in folded {
        let Some(message) = kept[target].as_mut() else {
            continue;
        };
        if let Some(mail) = unread {
            if message.unread && message.unread_mails.is_empty() {
                message.unread_mails.push(UnreadMail {
                    id: message.id.clone(),
                    folder_id: message.folder_id.clone(),
                });
            }
            message.unread = true;
            message.unread_mails.push(mail);
        }
        let repeated = message.reactions.iter().any(|known| {
            known.emoji == reaction.emoji
                && known.from_addr.eq_ignore_ascii_case(&reaction.from_addr)
        });
        if !repeated {
            message.reactions.push(reaction);
        }
    }
    kept.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_message;

    fn mail(json: &str) -> String {
        format!(
            "From: Alice <alice@example.com>\r\nTo: bob@example.com\r\nSubject: Re: Lunch\r\n\
             Message-ID: <r1@example.com>\r\nIn-Reply-To: <m1@example.com>\r\nMIME-Version: 1.0\r\n\
             Content-Type: multipart/alternative; boundary=b\r\n\r\n\
             --b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n👍\r\n\r\nAlice reacted via Gmail\r\n\
             --b\r\nContent-Type: text/vnd.google.email-reaction+json; charset=utf-8\r\n\r\n{json}\r\n\
             --b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>👍</p>\r\n--b--\r\n"
        )
    }

    #[test]
    fn reads_the_reaction_part_and_keeps_the_text() {
        let message = parse_message(mail(r#"{"version":1,"emoji":"👍"}"#).as_bytes(), None);
        assert_eq!(message.reaction.as_deref(), Some("👍"));
        assert!(message.body.contains("reacted via Gmail"));
        assert!(message.attachments.is_empty());
    }

    #[test]
    fn a_message_that_is_only_a_reaction_reads_as_its_emoji() {
        let raw = "Subject: Re: Lunch\r\nMIME-Version: 1.0\r\n\
                   Content-Type: text/vnd.google.email-reaction+json\r\n\
                   Content-Transfer-Encoding: base64\r\n\r\n\
                   eyJ2ZXJzaW9uIjoxLCJlbW9qaSI6IvCfkY0ifQ==\r\n";
        let message = parse_message(raw.as_bytes(), None);
        assert_eq!(message.reaction.as_deref(), Some("👍"));
        assert_eq!(message.body, "👍");
    }

    #[test]
    fn an_invalid_part_leaves_an_ordinary_message() {
        for json in [
            "nonsense",
            r#"{"emoji":"👍"}"#,
            r#"{"version":"1","emoji":"👍"}"#,
            r#"{"version":2,"emoji":"👍"}"#,
            r#"{"version":1}"#,
            r#"{"version":1,"emoji":""}"#,
            r#"{"version":1,"emoji":"👍👍"}"#,
            r#"{"version":1,"emoji":"ok"}"#,
            r#"{"version":1,"emoji":"1"}"#,
        ] {
            let message = parse_message(mail(json).as_bytes(), None);
            assert_eq!(message.reaction, None, "{json}");
            assert!(message.body.contains("reacted via Gmail"), "{json}");
        }
        let endless = vec!["👩"; 40].join("\u{200D}");
        let json = format!(r#"{{"version":1,"emoji":"{endless}"}}"#);
        assert_eq!(parse_reaction(json.as_bytes()), None);
    }

    #[test]
    fn accepts_every_kind_of_emoji_sequence() {
        for emoji in ["❤️", "❤", "👍🏽", "🇯🇵", "1️⃣", "👨‍👩‍👧‍👦", "👩🏻‍❤️‍💋‍👨🏿", "🏴󠁧󠁢󠁳󠁣󠁴󠁿", "🏳️‍🌈", "🤷🏽‍♀️"]
        {
            let json = serde_json::json!({ "version": 1, "emoji": emoji }).to_string();
            assert_eq!(parse_reaction(json.as_bytes()).as_deref(), Some(emoji));
        }
    }

    fn message(id: &str, in_reply_to: &str, from: &str, unread: bool) -> ThreadMessage {
        ThreadMessage {
            id: format!("acct#INBOX#{id}"),
            folder_id: "INBOX".into(),
            message_id: id.into(),
            in_reply_to: in_reply_to.into(),
            from_addr: from.into(),
            unread,
            ..Default::default()
        }
    }

    #[test]
    fn folds_reactions_onto_the_message_they_answer() {
        let thumb = || Some("👍".to_string());
        let page = fold(vec![
            (message("m1@x", "", "bob@example.com", false), None),
            (message("m2@x", "m1@x", "bob@example.com", false), None),
            (
                message("r1@x", "<M1@x>", "alice@example.com", true),
                thumb(),
            ),
            // The same reaction again says nothing new.
            (message("r2@x", "m1@x", "Alice@example.com", false), thumb()),
            // Answers a message that is not here, and another reaction.
            (
                message("r3@x", "gone@x", "alice@example.com", true),
                thumb(),
            ),
            (message("r4@x", "r1@x", "bob@example.com", false), thumb()),
        ]);
        let ids: Vec<&str> = page.iter().map(|m| m.message_id.as_str()).collect();
        assert_eq!(ids, ["m1@x", "m2@x", "r3@x", "r4@x"]);
        assert_eq!(page[0].reactions.len(), 1);
        assert_eq!(page[0].reactions[0].emoji, "👍");
        assert!(page[0].unread, "an unread reaction shows on its message");
        // Only the reaction: the message itself was read.
        let unread: Vec<&str> = page[0].unread_mails.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(unread, ["acct#INBOX#r1@x"]);
        assert!(!page[1].unread && page[1].reactions.is_empty());
    }

    #[test]
    fn an_unread_message_is_named_beside_its_unread_reactions() {
        let page = fold(vec![
            (message("m1@x", "", "bob@example.com", true), None),
            (
                message("r1@x", "m1@x", "alice@example.com", true),
                Some("👍".to_string()),
            ),
        ]);
        let unread: Vec<&str> = page[0].unread_mails.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(unread, ["acct#INBOX#m1@x", "acct#INBOX#r1@x"]);
    }

    #[test]
    fn a_reaction_that_carries_a_file_stays_a_message() {
        let raw = "Subject: Re: Lunch\r\nMIME-Version: 1.0\r\n\
                   Content-Type: multipart/mixed; boundary=a\r\n\r\n\
                   --a\r\nContent-Type: text/vnd.google.email-reaction+json\r\n\r\n\
                   {\"version\":1,\"emoji\":\"👍\"}\r\n\
                   --a\r\nContent-Type: application/pdf\r\n\
                   Content-Disposition: attachment; filename=menu.pdf\r\n\r\nPDF\r\n--a--\r\n";
        let message = parse_message(raw.as_bytes(), None);
        assert_eq!(message.reaction, None);
        assert_eq!(message.attachments.len(), 1);
    }

    #[test]
    fn a_reaction_inside_an_attached_message_is_not_the_message_s() {
        let raw = "Subject: Re: Lunch\r\nMIME-Version: 1.0\r\n\
                   Content-Type: multipart/mixed; boundary=a\r\n\r\n\
                   --a\r\nContent-Type: text/plain\r\n\r\nSee attached\r\n\
                   --a\r\nContent-Type: multipart/alternative; boundary=b\r\n\
                   Content-Disposition: attachment\r\n\r\n\
                   --b\r\nContent-Type: text/vnd.google.email-reaction+json\r\n\r\n\
                   {\"version\":1,\"emoji\":\"👍\"}\r\n--b--\r\n--a--\r\n";
        assert_eq!(parse_message(raw.as_bytes(), None).reaction, None);
    }
}
