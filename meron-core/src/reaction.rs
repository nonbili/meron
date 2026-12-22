//! Emoji reactions sent as mail, in the format Gmail documents
//! (<https://developers.google.com/workspace/gmail/reactions/format>): a reply
//! whose `text/vnd.google.email-reaction+json` part names one emoji, beside
//! ordinary text for clients that don't know the format.
//!
//! A reaction is shown on the message it answers when both are on the same
//! page of a thread. Otherwise it stays the ordinary message it also is, so
//! none is ever hidden.
//!
//! Sending one ([`send`]) mails everyone on the message, and can't be taken
//! back: the format has no way to. So [`refusal`] keeps to the limits Gmail
//! asks other clients to observe, and clients hold a reaction back for a
//! moment in which it can be undone.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use anyhow::{Context, anyhow, bail};
use mailparse::{DispositionType, ParsedMail};
use regex::Regex;

use crate::engine::Engine;
use crate::reply::{self, OwnAddrs, ReplyTarget};
use crate::smtp::ReactionMail;
use crate::thread_read::ThreadMessage;
use crate::{parse, store};

pub(crate) const REACTION_MIME: &str = "text/vnd.google.email-reaction+json";

/// The longest real sequences (families, subdivision flags) stay well below
/// this; joiners would otherwise let one "emoji" grow without end.
const MAX_EMOJI_CHARS: usize = 32;

/// Gmail's limits: no reacting to a message with more To and Cc recipients
/// than this, nor more often than this to one message.
const MAX_RECIPIENTS: usize = 20;
const MAX_OWN_REACTIONS: usize = 20;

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
    is_one_emoji(emoji).then(|| emoji.to_string())
}

fn is_one_emoji(text: &str) -> bool {
    text.chars().count() <= MAX_EMOJI_CHARS && EMOJI.is_match(text)
}

/// Why the user may not react to a message, or `None` when they may. `mine`
/// are the account's own addresses.
///
/// A message whose mailing-list headers were not read when it was cached
/// passes here; [`send`] asks the server for them.
pub(crate) fn refusal(
    account: &str,
    folder_role: &str,
    message: &parse::Message,
    mine: &HashSet<String>,
    outgoing: bool,
) -> Option<&'static str> {
    if store::is_local_account(account) || matches!(folder_role, "drafts" | "junk" | "trash") {
        return Some("messages in this folder can't be reacted to");
    }
    if outgoing {
        return Some("your own messages can't be reacted to");
    }
    if message.message_id.trim().is_empty() {
        return Some("this message has no Message-ID to react to");
    }
    if message.reaction.is_some() {
        return Some("a reaction can't be reacted to");
    }
    // A reaction goes in the clear and would say what was answered.
    if message.crypto.as_ref().is_some_and(|c| c.encrypted) {
        return Some("encrypted messages can't be reacted to");
    }
    if message.mailing_list == Some(true) {
        return Some(MAILING_LIST);
    }
    let addresses = |list: &str| -> HashSet<String> {
        reply::split_address_list(list)
            .iter()
            .map(|entry| reply::bare_addr(entry))
            .filter(|addr| !addr.is_empty())
            .collect()
    };
    let from = reply::bare_addr(&message.from_addr);
    if from.is_empty()
        || addresses(&message.reply_to)
            .iter()
            .any(|addr| *addr != from)
    {
        return Some("this message's replies go elsewhere, so it can't be reacted to");
    }
    if reply::unattended_address(&from) {
        return Some("this message's sender takes no replies");
    }
    let mut recipients = addresses(&message.to);
    recipients.extend(addresses(&message.cc));
    if recipients.len() > MAX_RECIPIENTS {
        return Some("this message has too many recipients to react to");
    }
    if recipients.is_disjoint(mine) {
        return Some("this message isn't addressed to you, so you can't react to it");
    }
    None
}

const MAILING_LIST: &str = "mailing list messages can't be reacted to";

/// A reaction that went out: the account it went from, and the message, for
/// the host to file in Sent.
pub struct SentReaction {
    pub account: String,
    pub raw: Vec<u8>,
}

/// What a reaction needs to know of the message it answers.
pub struct Target {
    account: String,
    folder: String,
    uid: u32,
    message: parse::Message,
    to: String,
    cc: String,
    /// The address of ours it was sent to, which is the one that reacts.
    addressed: String,
    /// The emoji we had already reacted with when it was read.
    reacted: HashSet<String>,
}

/// How long [`prepare`]d messages are kept: far longer than an Undo lasts.
const PREPARED_TTL: std::time::Duration = std::time::Duration::from_secs(600);

/// Read all a reaction to `message` needs, so [`send`] can follow once its
/// Undo has passed, even if the message was archived or deleted meanwhile.
pub async fn prepare(engine: &Arc<Engine>, message: &str, emoji: &str) -> anyhow::Result<()> {
    if !is_one_emoji(emoji) {
        bail!("not an emoji: {emoji}");
    }
    let target = target(engine, message).await?;
    let mut prepared = engine.reaction_targets.lock().unwrap();
    prepared.retain(|_, (at, _)| at.elapsed() < PREPARED_TTL);
    prepared.insert(
        message.to_string(),
        (std::time::Instant::now(), Arc::new(target)),
    );
    Ok(())
}

/// React with `emoji` to `message` (a thread message's `id`): mail it to the
/// sender and everyone else on the message.
pub async fn send(
    engine: &Arc<Engine>,
    message: &str,
    emoji: &str,
) -> anyhow::Result<SentReaction> {
    if !is_one_emoji(emoji) {
        bail!("not an emoji: {emoji}");
    }
    let prepared = engine
        .reaction_targets
        .lock()
        .unwrap()
        .get(message)
        .filter(|(at, _)| at.elapsed() < PREPARED_TTL)
        .map(|(_, target)| target.clone());
    let target = match prepared {
        Some(target) => target,
        None => Arc::new(target(engine, message).await?),
    };
    let claim = claim(engine, &target, emoji)?;
    let sent = deliver(engine, &target, emoji).await;
    // One that may have arrived all the same is not sent again.
    if let Err(err) = &sent
        && !err.is::<crate::smtp::UnconfirmedDelivery>()
        && let Some(emojis) = engine.sent_reactions.lock().unwrap().get_mut(&claim)
    {
        emojis.remove(emoji);
    }
    Ok(SentReaction {
        raw: sent?,
        account: target.account.clone(),
    })
}

/// Look up `message`, and refuse one that can't be reacted to.
async fn target(engine: &Arc<Engine>, message: &str) -> anyhow::Result<Target> {
    let (account, folder, uid) = crate::calendar::parse_message_ref(message)
        .ok_or_else(|| anyhow!("invalid message id: {message}"))?;
    let target = {
        let db = engine.db.lock().unwrap();
        let message = store::get_cached_message(&db, &account, &folder, uid)?
            .ok_or_else(|| anyhow!("message is not downloaded"))?;
        let role = store::folder_role(&db, &account, &folder)?;
        let mine = store::self_addrs(&db, &account);
        let in_sent = store::is_sent_mailbox_role(&account, &role);
        let outgoing = in_sent
            || store::account_message_is_outgoing(
                &account,
                &mine,
                &folder,
                &message.from_addr,
                message.delivered,
            );
        if let Some(reason) = refusal(&account, &role, &message, &mine, outgoing) {
            bail!(reason);
        }
        let everyone = reply::reply_recipients(
            &ReplyTarget {
                from_name: &message.from_name,
                from_addr: &message.from_addr,
                reply_to: &message.reply_to,
                to: &message.to,
                cc: &message.cc,
                in_sent,
                delivered: Some(message.delivered),
            },
            &OwnAddrs {
                account: &mine,
                all: &store::all_self_addrs(&db),
                others: &store::other_self_addrs(&db, &account),
            },
            true,
        );
        let addressed = reply::split_address_list(&message.to)
            .iter()
            .chain(&reply::split_address_list(&message.cc))
            .map(|entry| reply::bare_addr(entry))
            .find(|addr| mine.contains(addr))
            .unwrap_or_default();
        Target {
            reacted: store::own_reactions(&db, &account, &folder, uid, &message.message_id)?,
            to: everyone.to,
            cc: everyone.cc,
            addressed,
            account,
            folder,
            uid,
            message,
        }
    };
    if target.message.mailing_list.is_none() {
        let header =
            crate::engine::message_header(engine, &target.account, &target.folder, uid).await?;
        let (headers, _) = mailparse::parse_headers(&header).context("read message headers")?;
        if parse::from_mailing_list(&headers) {
            bail!(MAILING_LIST);
        }
    }
    Ok(target)
}

/// Take `emoji` as sent before it is, so no second window or client sends it
/// too, unless it already went or the message has all the reactions of ours
/// it may have. Returns the key it is kept under.
fn claim(engine: &Engine, target: &Target, emoji: &str) -> anyhow::Result<(String, String)> {
    // Again, as one made on another device may have synced since. A message
    // moved away meanwhile no longer leads to its conversation.
    let mut stored = store::own_reactions(
        &engine.db.lock().unwrap(),
        &target.account,
        &target.folder,
        target.uid,
        &target.message.message_id,
    )?;
    stored.extend(target.reacted.iter().cloned());
    let key = (target.account.clone(), id_key(&target.message.message_id));
    let mut sent = engine.sent_reactions.lock().unwrap();
    let emojis = sent.entry(key.clone()).or_default();
    if stored.contains(emoji) || emojis.contains(emoji) {
        bail!("you already reacted with {emoji}");
    }
    if stored.union(emojis).count() >= MAX_OWN_REACTIONS {
        bail!("you can't react to this message any more");
    }
    emojis.insert(emoji.to_string());
    Ok(key)
}

/// Mail the reaction, and return it as sent.
async fn deliver(engine: &Arc<Engine>, target: &Target, emoji: &str) -> anyhow::Result<Vec<u8>> {
    let account = &target.account;
    let creds = engine.ensure_valid_creds(account).await?;
    let (from_addr, sender_name) = {
        let db = engine.db.lock().unwrap();
        store::resolve_send_from(&db, account, &creds.user, &target.addressed)?
    };
    let transport = crate::engine::transport_creds(engine, account, creds, &from_addr).await?;
    let mail = reaction_mail(
        &target.message,
        emoji,
        &from_addr,
        &sender_name,
        target.to.clone(),
        target.cc.clone(),
    );
    crate::smtp::send_reaction(&transport.creds, &from_addr, &sender_name, &mail)
        .await
        .map_err(|err| transport.own_error(err))
}

fn reaction_mail(
    message: &parse::Message,
    emoji: &str,
    from_addr: &str,
    sender_name: &str,
    to: String,
    cc: String,
) -> ReactionMail {
    let who = match sender_name.trim() {
        "" => from_addr,
        name => name,
    };
    let subject = message.subject.trim();
    let answers = subject
        .get(..3)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("re:"));
    ReactionMail {
        to,
        cc,
        subject: if answers {
            subject.to_string()
        } else {
            format!("Re: {subject}")
        },
        body: format!("{emoji}\r\n\r\n{who} reacted via Meron\r\n"),
        html: format!(
            "<p style=\"font-size:2em;margin:0\">{emoji}</p><p>{} reacted via Meron</p>",
            escape_html(who)
        ),
        json: serde_json::json!({ "version": 1, "emoji": emoji }).to_string(),
        in_reply_to: message.message_id.clone(),
        references: message.references.clone(),
    }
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
        let own = message.reactions.iter().filter(|r| r.outgoing).count();
        if own >= MAX_OWN_REACTIONS {
            message.can_react = false;
        }
    }
    kept.into_iter().flatten().collect()
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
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
    fn accepts_every_emoji_the_picker_offers() {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../desktop/frontend/src/generated/emoji.json"
        );
        let categories: HashMap<String, Vec<String>> =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        for entry in categories.values().flatten() {
            let emoji = entry.split(' ').next().unwrap();
            assert!(is_one_emoji(emoji), "{entry}");
        }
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

    fn received() -> parse::Message {
        parse::Message {
            subject: "Lunch".into(),
            from_name: "Alice".into(),
            from_addr: "alice@example.com".into(),
            to: "Bob <bob@example.com>, carol@example.com".into(),
            message_id: "m1@example.com".into(),
            references: "m0@example.com".into(),
            delivered: true,
            mailing_list: Some(false),
            ..Default::default()
        }
    }

    fn refused(message: &parse::Message, role: &str, outgoing: bool) -> bool {
        let mine = HashSet::from(["bob@example.com".to_string()]);
        refusal("bob@example.com", role, message, &mine, outgoing).is_some()
    }

    #[test]
    fn only_personal_mail_addressed_to_the_user_can_be_reacted_to() {
        assert!(!refused(&received(), "inbox", false));
        // Not known yet: asked of the server when a reaction is sent.
        let unknown = parse::Message {
            mailing_list: None,
            ..received()
        };
        assert!(!refused(&unknown, "inbox", false));

        assert!(refused(&received(), "inbox", true), "own message");
        for role in ["drafts", "junk", "trash"] {
            assert!(refused(&received(), role, false), "{role}");
        }
        let many = |count: usize| {
            let mut to = vec!["bob@example.com".to_string()];
            to.extend((1..count).map(|n| format!("p{n}@example.com")));
            // Named twice, a recipient counts once.
            to.push("Bob <BOB@example.com>".into());
            to.join(", ")
        };
        let change = |change: &dyn Fn(&mut parse::Message)| {
            let mut message = received();
            change(&mut message);
            message
        };
        assert!(!refused(&change(&|m| m.to = many(20)), "inbox", false));
        assert!(!refused(
            &change(&|m| m.reply_to = "Alice <Alice@example.com>".into()),
            "inbox",
            false
        ));
        for (why, message) in [
            ("21 recipients", change(&|m| m.to = many(21))),
            ("blind copy", change(&|m| m.to = "carol@example.com".into())),
            ("a list", change(&|m| m.mailing_list = Some(true))),
            ("no id", change(&|m| m.message_id.clear())),
            ("a reaction", change(&|m| m.reaction = Some("👍".into()))),
            (
                "replies elsewhere",
                change(&|m| m.reply_to = "team@example.com".into()),
            ),
            (
                "takes no replies",
                change(&|m| m.from_addr = "no-reply@example.com".into()),
            ),
            (
                "encrypted",
                change(&|m| {
                    m.crypto = Some(crate::openpgp::mime::CryptoStatus {
                        encrypted: true,
                        ..Default::default()
                    })
                }),
            ),
        ] {
            assert!(refused(&message, "inbox", false), "{why}");
        }
    }

    #[test]
    fn mailing_list_headers_are_recognised() {
        for (header, list) in [
            ("List-Id: <garden.example.com>", true),
            ("List-Unsubscribe: <https://example.com/u>", true),
            ("Precedence: Bulk", true),
            ("Precedence: first-class", false),
            ("X-Mailer: Example", false),
        ] {
            let raw = format!("Subject: Hi\r\n{header}\r\n\r\nHello\r\n");
            let message = parse_message(raw.as_bytes(), None);
            assert_eq!(message.mailing_list, Some(list), "{header}");
        }
    }

    #[test]
    fn a_sent_reaction_reads_back_as_one() {
        let mail = reaction_mail(
            &received(),
            "❤️",
            "bob@example.com",
            "Bob <3",
            "Alice <alice@example.com>".into(),
            "carol@example.com".into(),
        );
        let raw = crate::smtp::build_reaction("Bob <3", "bob@example.com", &mail).unwrap();
        let mime = mailparse::parse_mail(&raw).unwrap();
        let parts: Vec<&str> = mime
            .subparts
            .iter()
            .map(|part| part.ctype.mimetype.as_str())
            .collect();
        assert_eq!(parts, ["text/plain", REACTION_MIME, "text/html"]);

        let message = parse_message(&raw, None);
        assert_eq!(message.reaction.as_deref(), Some("❤️"));
        assert_eq!(message.subject, "Re: Lunch");
        assert_eq!(message.references, "m0@example.com m1@example.com");
        assert!(message.body.contains("Bob <3 reacted via Meron"));
        assert!(message.body_html.unwrap().contains("Bob &lt;3 reacted"));
        assert!(message.to.contains("alice@example.com"));
        assert!(message.cc.contains("carol@example.com"));
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("In-Reply-To: <m1@example.com>"), "{text}");
        assert!(text.is_ascii(), "every relay can carry it");
    }

    struct Host;
    impl crate::engine::EngineHost for Host {
        fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
            store::open_at(":memory:")
        }
        fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut crate::imap::Creds) {}
        fn store_secret(
            &self,
            _: &rusqlite::Connection,
            _: &str,
            _: &crate::secrets::Secrets,
        ) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_reaction_is_claimed_once_and_within_the_limit() {
        let engine = Arc::new(Engine::new(Box::new(Host)).unwrap());
        let target = {
            let db = engine.db.lock().unwrap();
            db.execute(
                "INSERT INTO accounts(id, engine, provider, email, config)
                 VALUES('acc', 'mail', 'custom', 'me@example.com', '{}')",
                [],
            )
            .unwrap();
            // Alice's message, our reaction to it, hers, and one a colleague
            // sent from the address we share.
            let me = "me@example.com";
            for (uid, folder, id, parent, from, reaction, delivered) in [
                (1, "INBOX", "m1@x", "", "alice@example.com", None, true),
                (1, "Sent", "r1@x", "m1@x", me, Some("👍"), false),
                (
                    2,
                    "INBOX",
                    "r2@x",
                    "m1@x",
                    "alice@example.com",
                    Some("🎉"),
                    true,
                ),
                (3, "INBOX", "r3@x", "m1@x", me, Some("👀"), true),
            ] {
                let header = crate::imap::MessageHeader {
                    uid,
                    thread_key: "m1@x".into(),
                    message_id: id.into(),
                    in_reply_to: parent.into(),
                    from_addr: from.into(),
                    to: vec![crate::imap::Recipient {
                        addr: me.into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                };
                store::upsert_messages(&db, "acc", folder, &[header]).unwrap();
                let body = parse::Message {
                    message_id: id.into(),
                    from_addr: from.into(),
                    mailing_list: Some(false),
                    delivered,
                    reaction: reaction.map(str::to_string),
                    ..Default::default()
                };
                store::save_cached_message(&db, "acc", folder, uid, &body).unwrap();
            }
            store::own_reactions(&db, "acc", "INBOX", 1, "m1@x").unwrap()
        };
        assert_eq!(target, HashSet::from(["👍".to_string()]));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime
            .block_on(prepare(&engine, "acc#INBOX#1", "🎉"))
            .unwrap();
        // Archived before its Undo passed: it is sent all the same.
        engine
            .db
            .lock()
            .unwrap()
            .execute("DELETE FROM messages WHERE folder = 'INBOX'", [])
            .unwrap();
        assert!(
            runtime
                .block_on(prepare(&engine, "acc#INBOX#1", "🎉"))
                .is_err()
        );
        let sent = runtime.block_on(send(&engine, "acc#INBOX#1", "🎉"));
        let error = sent.err().unwrap().to_string();
        assert!(!error.contains("not downloaded"), "{error}");
        let target = engine.reaction_targets.lock().unwrap()["acc#INBOX#1"]
            .1
            .clone();
        let claim = |emoji: &str| claim(&engine, &target, emoji);
        assert!(claim("👍").is_err(), "it was there when prepared");
        assert!(claim("🎉").is_ok(), "only Alice did");
        assert!(claim("🎉").is_err(), "another window is sending it");
        // With those two, up to the limit.
        for n in 0..18 {
            let emoji = char::from_u32(0x1F600 + n).unwrap().to_string();
            assert!(claim(&emoji).is_ok(), "{n}");
        }
        assert!(claim("🙏").is_err());
    }

    #[test]
    fn a_message_takes_only_so_many_reactions_of_ours() {
        let page = |count: u32| {
            let mut target = message("m1@x", "", "bob@example.com", false);
            target.can_react = true;
            let mut mails = vec![(target, None)];
            for n in 0..count {
                let mut mine = message(&format!("r{n}@x"), "m1@x", "me@example.com", false);
                mine.outgoing = true;
                let emoji = char::from_u32(0x1F600 + n).unwrap().to_string();
                mails.push((mine, Some(emoji)));
            }
            fold(mails)
        };
        assert!(page(19)[0].can_react);
        assert!(!page(20)[0].can_react);
    }
}
