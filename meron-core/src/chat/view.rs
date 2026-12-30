//! Chats and messages as the frontends show them. What only the core needs
//! (positions, the services' own ids, where files are) stays out, and text
//! comes cut into runs, so no frontend has to count bytes.

use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeSet;

use super::adapter::Offers;
use super::markup;
use super::model::*;
use super::store::{
    ChatStore, ConversationRow, MessageRow, TimelineCursor, Want, file_name, source_id,
};
use super::text::{link_to_look_up, masked};
use crate::commands::ChatMention;

/// The chat accounts, and the services another can be added on.
#[derive(Debug, Default, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatAccounts {
    /// Empty where chat isn't available.
    pub services: Vec<String>,
    pub accounts: Vec<ChatAccount>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatAccount {
    pub id: String,
    /// `telegram`, `signal` or `matrix`.
    pub service: String,
    pub name: String,
    /// Unread messages, leaving out muted and archived chats. Only the mentions
    /// where only those are announced; an invitation counts as one.
    pub unread: i64,
    /// Why it isn't syncing, or empty.
    pub problem: String,
    /// Whether it needs signing in to again.
    pub signed_out: bool,
    /// Whether its messages come without notifications.
    pub muted: bool,
    /// Whether it is disconnected because the user wants that. Nothing can be
    /// done with it but reading.
    pub paused: bool,
    /// Whether Meron can get attachments from this service.
    pub can_download: bool,
    /// Whether `chat.join` works for it.
    pub can_join: bool,
    /// What `chat.set` can change.
    pub can_mute: bool,
    pub can_pin: bool,
    pub can_archive: bool,
    /// Whether `chat.leave` works for groups and channels, and for chats with
    /// one person.
    pub can_leave: bool,
    pub can_leave_direct: bool,
    /// Whether messages can have links under other words, and quotes, in them.
    pub can_quote: bool,
    /// Whether others can know that this device is the account's: `verified`,
    /// `unverified`, `asked` while another device of the account asks to
    /// compare, or empty where there is no such thing. See `chat.verify`.
    pub trust: String,
    /// Whether older messages stay closed until `chat.verify` gets the
    /// account's recovery key.
    pub locked: bool,
    /// Where its picture is, as with [`ChatMedia::file`], or empty.
    pub avatar: String,
    /// The background of its chats, if one was picked.
    pub wallpaper: Option<crate::store::ChatWallpaper>,
}

/// What signing in to a chat service asks for next.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatSignInStep {
    /// Names this attempt in the next request. The account's id once done.
    pub attempt: String,
    /// `qr`, `phone`, `code`, `password`, `server`, `username`, `browser` or
    /// `done`.
    pub kind: String,
    /// What to show with it: the code to scan, where a login code was sent, a
    /// password's hint, or the page to open.
    pub detail: String,
    /// Whether signing in on a web page is another way, for a `username` or
    /// `password`.
    pub browser: bool,
    /// For a `code`: in how many seconds `resend` may ask for another. Null
    /// where it can't.
    pub resend_after: Option<u32>,
}

/// Whom to mention.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatMembers {
    pub members: Vec<ChatMember>,
    /// Whether that is everybody, as far as was asked for all.
    pub complete: bool,
}

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatMember {
    /// As `mentions` takes it, or empty where the text is enough.
    pub id: String,
    pub name: String,
    /// What tells them from others of that name, or empty.
    pub handle: String,
    /// What to put in the message.
    pub text: String,
    /// As `chat.writeTo` takes it.
    pub actor: String,
    pub is_self: bool,
    /// As `ChatMessage::sender_avatar`, if it is here already.
    pub avatar: String,
}

/// How far having this device trusted has come.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatVerifyStep {
    /// `idle`, `waiting` for the other device, `compare`, `confirming` while
    /// the other device has yet to agree, `done`, `cancelled`, `wrong_key`, or
    /// `unlocked` where the key only opens older messages.
    pub kind: String,
    /// Why it was cancelled.
    pub detail: String,
    /// What the other device should show as well.
    pub emoji: Vec<ChatEmoji>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatEmoji {
    pub symbol: String,
    /// In English, the same in every app.
    pub name: String,
}

/// The chat an action led to.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatJoined {
    /// 0 if there is nothing to show, as for a space.
    pub chat_id: i64,
}

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatList {
    /// Invitations first, then pinned, then by newest message.
    pub chats: Vec<Chat>,
    pub folders: Vec<ChatFolder>,
}

/// A space or folder of one account.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatFolder {
    pub account_id: String,
    pub id: i64,
    pub title: String,
    /// The chats in it, some of which may not be in the list.
    pub chat_ids: Vec<i64>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Chat {
    pub account_id: String,
    pub id: i64,
    /// `direct`, `group` or `channel`.
    pub kind: String,
    pub title: String,
    /// Whether it is this account's chat with itself, which services have
    /// names of their own for.
    pub to_self: bool,
    /// Where its picture is, as with [`ChatMedia::file`], or empty. That of the
    /// other person in a chat with one.
    pub avatar: String,
    pub unread: i64,
    pub muted: bool,
    /// Whether only mentions of this account are announced.
    pub mentions_only: bool,
    /// How many of the unread messages mention this account.
    pub unread_mentions: i64,
    /// Whether this account was invited and hasn't answered: see
    /// `chat.answerInvitation`.
    pub invited: bool,
    /// Who invited it.
    pub invited_by: String,
    /// Whether a stranger began it, whom the user hasn't answered: see
    /// `chat.answerInvitation`. Until then it can only be read.
    pub request: bool,
    pub pinned: bool,
    pub archived: bool,
    /// When its newest message was sent, in milliseconds.
    pub last_date: i64,
    pub last_message: Option<ChatPreview>,
    /// The beginning of what was written in it and not sent, or empty. Threads
    /// have drafts of their own: see [`ChatPage::draft`].
    pub draft: String,
    pub can_send: bool,
    pub can_send_files: bool,
    pub can_reply: bool,
    pub can_react: bool,
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_delete_others: bool,
    pub can_delete_for_me: bool,
    /// Whether any message can begin a thread, for those who may write.
    pub can_start_threads: bool,
    /// Whether this account is in it, and not only was.
    pub joined: bool,
}

/// A chat's newest message, in a line.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatPreview {
    pub text: String,
    pub sender_name: String,
    pub outgoing: bool,
    /// See [`ChatMessage::state`].
    pub state: String,
    /// What it is when it has no words: a kind of attachment, of notice, or
    /// of message Meron can't show. Empty for text.
    pub kind: String,
}

/// A page of a chat's messages, newest first.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatPage {
    /// The chat itself, or null when it is gone.
    pub chat: Option<Chat>,
    pub messages: Vec<ChatMessage>,
    /// Asks for the next, older page; empty when nothing older is stored.
    pub next: String,
    /// Whether the service has newer messages than the newest one here.
    pub missing_newest: bool,
    /// What was being written here, with the newest messages only.
    pub draft: Option<ChatDraft>,
}

/// What was written and not sent: see `chat.saveDraft`.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatDraft {
    pub text: String,
    /// Who the names in the text are.
    pub mentions: Vec<ChatMention>,
    /// The message it answers.
    pub reply_to: Option<ChatMessage>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatMessage {
    pub id: i64,
    /// Tells senders apart; empty when unknown.
    pub sender_id: String,
    pub sender_name: String,
    /// Where the sender's picture is, as with [`ChatMedia::file`], or empty.
    pub sender_avatar: String,
    pub outgoing: bool,
    /// In milliseconds.
    pub date: i64,
    pub edited: bool,
    /// `ok`, `undecryptable`, or for this account's own: `pending`, `failed`
    /// or `uncertain`, when nobody can tell whether it was sent.
    pub state: String,
    /// Why sending failed, or empty.
    pub error: String,
    /// Whether anybody else has read it, for this account's own.
    pub seen: bool,
    pub runs: Vec<ChatTextRun>,
    /// What one would type for this text with its formatting, for this
    /// account's own. Empty where only the words themselves can be changed.
    pub source: String,
    pub media: Vec<ChatMedia>,
    /// What a link in it leads to.
    pub preview: Option<ChatLinkPreview>,
    pub notice: Option<ChatNotice>,
    /// A kind of message Meron can't show, or empty.
    pub unsupported: String,
    /// Whether it is from another chat.
    pub forwarded: bool,
    /// Who said it there first, or empty when that isn't known.
    pub forwarded_from: String,
    /// Whether `chat.forward` takes it.
    pub can_forward: bool,
    /// When the service stops taking edits of it, in milliseconds, or null when
    /// it never does. Whether it can be edited at all is up to
    /// [`Chat::can_edit`].
    pub edit_until: Option<i64>,
    /// The same for deleting it for everyone, if it is this account's own: see
    /// [`Chat::can_delete`].
    pub delete_until: Option<i64>,
    pub reply_to: Option<ChatQuote>,
    pub reactions: Vec<ChatReaction>,
    /// The thread it is in, or else the one it began or would begin: what to
    /// ask `chat.messages` for. Empty where there are none.
    pub thread: String,
    /// Whether it is an answer in that thread.
    pub in_thread: bool,
    /// How many answers the thread it began has.
    pub replies: i64,
    /// Whether the service has messages right before this one that aren't
    /// here.
    pub missing_before: bool,
}

/// What a link leads to. Any of the words can be empty.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatLinkPreview {
    pub url: String,
    pub site: String,
    pub title: String,
    pub description: String,
    /// `chat.download` has it after the message's attachments.
    pub picture: Option<ChatMedia>,
}

/// A piece of a message's text with one look.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatTextRun {
    pub text: String,
    /// `bold`, `italic`, `underline`, `strikethrough`, `spoiler`, `code`,
    /// `pre`, `quote`, `link` and `mention`.
    pub styles: Vec<String>,
    /// Where a link goes.
    pub url: String,
    /// Whom a mention means, as `chat.writeTo` takes it.
    pub actor: String,
}

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatMedia {
    /// Tells it from another that takes its place in an edit.
    pub id: String,
    /// `photo`, `video`, `audio`, `voice`, `sticker`, `animation` or `file`.
    pub kind: String,
    pub name: String,
    pub mime: String,
    pub size: i64,
    /// In pixels, or 0 when unknown.
    pub width: i32,
    pub height: i32,
    pub duration_ms: i64,
    /// Whether the sender covered it, to be shown only on request.
    pub spoiler: bool,
    /// What to ask for under `/media/`, or empty when the file isn't here:
    /// see `chat.download`.
    pub file: String,
}

/// A file that is here.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatFile {
    /// See [`ChatMedia::file`].
    pub file: String,
}

/// Something that happened in a chat.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatNotice {
    pub kind: String,
    /// Who it is about, besides the sender.
    pub names: Vec<String>,
    /// Such as a new title.
    pub detail: String,
}

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatQuote {
    /// 0 when the message isn't here.
    pub message_id: i64,
    /// The chat it is in, which can be another one.
    pub chat_id: i64,
    pub sender_name: String,
    pub outgoing: bool,
    pub text: String,
    /// As [`ChatPreview::kind`].
    pub kind: String,
    /// The first of its attachments: `chat.download` has it as number 0 of
    /// the quoted message.
    pub media: Option<ChatMedia>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatReaction {
    pub key: String,
    pub count: i64,
    pub mine: bool,
}

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatHits {
    pub hits: Vec<ChatHit>,
    /// Whether there are older ones that were left out.
    pub more: bool,
}

/// A message found by its words.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatHit {
    pub account_id: String,
    pub chat_id: i64,
    pub message_id: i64,
    pub chat_title: String,
    /// See [`Chat::to_self`].
    pub to_self: bool,
    pub sender_name: String,
    pub date: i64,
    pub text: String,
}

pub fn chat(store: &ChatStore, account: &str, row: ConversationRow, now: i64) -> Result<Chat> {
    let last = store.timeline_rows(row.id, None, 1)?.pop();
    // Those can be from anybody, with any picture.
    let avatar = match row.invited_by.is_some() || row.requested {
        true => String::new(),
        false => avatar(store, account, &row.remote_id, row.id, false)?,
    };
    let can = match row.requested {
        true => Capabilities::default(),
        false => row.capabilities,
    };
    Ok(Chat {
        account_id: account.into(),
        id: row.id,
        kind: row.kind.as_str().into(),
        title: row.title,
        to_self: row.to_self,
        avatar,
        unread: row.unread,
        muted: row.muted_until > now,
        mentions_only: row.mentions_only,
        unread_mentions: row.unread_mentions,
        invited: row.invited_by.is_some(),
        invited_by: row.invited_by.unwrap_or_default(),
        request: row.requested,
        pinned: row.pinned,
        archived: row.archived,
        last_date: row.last_date,
        last_message: last.map(preview),
        draft: row.draft,
        can_send: can.send && row.joined,
        can_send_files: can.send_media && row.joined,
        can_reply: can.reply,
        can_react: can.react,
        can_edit: can.edit_own,
        can_delete: can.delete_own,
        can_delete_others: can.delete_others,
        can_delete_for_me: can.delete_for_me,
        can_start_threads: can.start_threads,
        joined: row.joined,
    })
}

pub(super) fn preview(message: MessageRow) -> ChatPreview {
    let content = message.content;
    let kind = content_kind(&content);
    ChatPreview {
        // A line's worth: a message can be a book.
        text: masked(&content).chars().take(200).collect(),
        sender_name: message.sender_name,
        outgoing: message.outgoing,
        state: message.state.as_str().into(),
        kind,
    }
}

/// What a message is when it has no words.
fn content_kind(content: &Content) -> String {
    match (&content.notice, &content.unsupported, content.media.first()) {
        (Some(notice), ..) => notice.kind.clone(),
        (_, Some(unsupported), _) => unsupported.clone(),
        (.., Some(media)) => media_kind(media.kind).into(),
        _ => String::new(),
    }
}

pub(crate) fn media_kind(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Photo => "photo",
        MediaKind::Video => "video",
        MediaKind::Audio => "audio",
        MediaKind::Voice => "voice",
        MediaKind::Sticker => "sticker",
        MediaKind::Animation => "animation",
        MediaKind::File => "file",
    }
}

fn read_cursor(cursor: &str) -> Option<TimelineCursor> {
    let (position, id) = cursor.split_once(':')?;
    Some(TimelineCursor {
        position: position.parse().ok()?,
        id: id.parse().ok()?,
    })
}

/// Up to `limit` messages older than `cursor`, of one thread or of all.
#[allow(clippy::too_many_arguments)]
pub fn page(
    store: &ChatStore,
    account: &str,
    id: i64,
    thread: &str,
    cursor: &str,
    limit: u32,
    now: i64,
    offers: Offers,
    look_up_links: bool,
) -> Result<ChatPage> {
    let opened = thread;
    let row = store.conversation(id)?;
    let request = row.as_ref().is_some_and(|row| row.requested);
    let protected = row.as_ref().is_some_and(|row| row.capabilities.protected);
    let to_self = row.as_ref().is_some_and(|row| row.to_self);
    let edit_always = row.as_ref().is_some_and(|row| row.capabilities.edit_always);
    let edit_for = offers.edit_for.filter(|_| !to_self && !edit_always);
    let delete_for = offers.delete_for.filter(|_| !to_self);
    let blocks = offers.blocks;
    // Elsewhere it is clear who writes.
    let faces = row
        .as_ref()
        .is_some_and(|row| row.kind == ConversationKind::Group && !request);
    let info = row.map(|row| chat(store, account, row, now)).transpose()?;
    let before = read_cursor(cursor);
    // One more than asked for, to know what comes before the last.
    let mut rows = store.timeline_of(id, thread, before, limit + 1)?;
    let older = (rows.len() > limit as usize).then(|| rows.pop()).flatten();
    // What is missing of the chat needn't be missing of the thread.
    let gaps = match thread.is_empty() {
        true => store.gaps(id)?,
        false => Vec::new(),
    };
    let threads = info.as_ref().is_some_and(|chat| chat.can_start_threads);
    let missing = |after: i64, before: i64| {
        gaps.iter()
            .any(|(from, to)| after.max(*from) < before.min(*to))
    };
    let newest = rows
        .iter()
        .map(|row| row.position)
        .find(|at| *at < i64::MAX);
    let missing_newest = before.is_none() && missing(newest.unwrap_or(i64::MIN), i64::MAX);
    let next = match (&older, rows.last()) {
        (Some(_), Some(last)) => format!("{}:{}", last.position, last.id),
        _ => String::new(),
    };
    let seen_until = store.read_by_others(id)?;
    let positions: Vec<i64> = rows.iter().map(|row| row.position).collect();
    let oldest = older.map_or(i64::MIN, |row| row.position);
    let mut messages = Vec::new();
    for (index, row) in rows.into_iter().enumerate() {
        let after = positions.get(index + 1).copied().unwrap_or(oldest);
        // One not sent yet follows whatever comes.
        let missing_before = row.position < i64::MAX && missing(after, row.position);
        let seen = row.outgoing && seen_until.is_some_and(|until| row.position <= until);
        let (chat, own) = (row.conversation_id, row.refs.first().cloned());
        let in_thread = threads && !row.thread.is_empty();
        let thread = match (threads, own) {
            _ if in_thread => row.thread.clone(),
            (true, Some(own)) => own.id,
            _ => String::new(),
        };
        if look_up_links
            && row.state == MessageState::Ok
            && let Some(url) = link_to_look_up(&row.content)
        {
            let message = row.id;
            store.want(Want::Preview { message, url }, chat, true);
        }
        let mut message = message(store, account, row, seen, missing_before, blocks, faces)?;
        if !in_thread && !thread.is_empty() {
            message.replies = store.thread_size(chat, &thread)?;
        }
        message.can_forward &= !protected;
        message.edit_until = edit_for.map(|limit| message.date + limit);
        message.delete_until = delete_for.map(|limit| message.date + limit);
        // A stranger's pictures are not fetched, or shown, by themselves.
        if request && !message.outgoing {
            let picture = message.preview.as_mut();
            let picture = picture.and_then(|preview| preview.picture.as_mut());
            for media in message.media.iter_mut().chain(picture) {
                media.spoiler = true;
            }
        }
        message.in_thread = in_thread;
        message.thread = thread;
        messages.push(message);
    }
    let draft = match before {
        None => draft(store, account, id, opened, blocks, faces)?,
        Some(_) => None,
    };
    Ok(ChatPage {
        chat: info,
        messages,
        next,
        missing_newest,
        draft,
    })
}

fn draft(
    store: &ChatStore,
    account: &str,
    chat: i64,
    thread: &str,
    blocks: bool,
    faces: bool,
) -> Result<Option<ChatDraft>> {
    let Some(draft) = store.draft(chat, thread)? else {
        return Ok(None);
    };
    let answered = match draft.reply_to {
        Some(id) => store.message(id)?,
        None => None,
    };
    let reply_to = answered
        .map(|row| message(store, account, row, false, false, blocks, faces))
        .transpose()?;
    Ok(Some(ChatDraft {
        text: draft.text,
        mentions: serde_json::from_str(&draft.mentions).unwrap_or_default(),
        reply_to,
    }))
}

/// Where a window finds the account's own picture, or empty.
pub fn picture_key(store: &ChatStore, account: &str) -> Result<String> {
    let name = store.picture()?;
    Ok(name.map_or(String::new(), |name| format!("chats/{account}/{name}")))
}

/// Where a window finds the picture of a person or conversation. Empty until it
/// is here, which `chat` is told.
fn avatar(store: &ChatStore, account: &str, name: &str, chat: i64, soon: bool) -> Result<String> {
    let file = store.show_picture(name, chat, soon)?;
    Ok(file.map_or(String::new(), |file| format!("chats/{account}/{file}")))
}

/// As [`avatar`], for a list of more people than are worth fetching one for.
pub(super) fn known_avatar(store: &ChatStore, account: &str, name: &str) -> Result<String> {
    let file = store.picture_here(name)?;
    Ok(file.map_or(String::new(), |file| format!("chats/{account}/{file}")))
}

/// Where a window finds a message's file, if it is here.
pub fn file_key(store: &ChatStore, account: &str, message: i64, media: &Media) -> String {
    match store.file(message, media) {
        Some(_) => format!("chats/{account}/{}", file_name(message, media)),
        None => String::new(),
    }
}

fn chat_media(store: &ChatStore, account: &str, message: i64, media: Media) -> ChatMedia {
    ChatMedia {
        id: source_id(&media),
        kind: media_kind(media.kind).into(),
        file: file_key(store, account, message, &media),
        name: media.name,
        mime: media.mime,
        size: media.size,
        width: media.width,
        height: media.height,
        duration_ms: media.duration_ms,
        spoiler: media.spoiler,
    }
}

/// Whether a message can go to another chat, as far as it alone says.
pub fn can_forward(state: MessageState, content: &Content) -> bool {
    state == MessageState::Ok
        && !content.protected
        && content.notice.is_none()
        && content.unsupported.is_none()
        && !(content.text.is_empty() && content.media.is_empty())
}

fn message(
    store: &ChatStore,
    account: &str,
    row: MessageRow,
    seen: bool,
    missing_before: bool,
    blocks: bool,
    faces: bool,
) -> Result<ChatMessage> {
    let reply_to = match &row.reply_to {
        Some(target) => Some(match store.message_id(target)? {
            Some(id) => {
                let quoted = store.message(id)?;
                // As in its own chat, which may be a stranger's request, or
                // not be shown.
                let covered = match &quoted {
                    Some(quoted) if !quoted.outgoing && !quoted.content.media.is_empty() => store
                        .conversation(quoted.conversation_id)?
                        .is_none_or(|chat| chat.requested),
                    _ => false,
                };
                ChatQuote {
                    message_id: id,
                    chat_id: quoted
                        .as_ref()
                        .map_or(row.conversation_id, |quoted| quoted.conversation_id),
                    sender_name: quoted
                        .as_ref()
                        .map(|quoted| quoted.sender_name.clone())
                        .unwrap_or_default(),
                    outgoing: quoted.as_ref().is_some_and(|quoted| quoted.outgoing),
                    text: quoted
                        .as_ref()
                        .map(|quoted| masked(&quoted.content).chars().take(200).collect())
                        .unwrap_or_default(),
                    kind: quoted
                        .as_ref()
                        .map(|quoted| content_kind(&quoted.content))
                        .unwrap_or_default(),
                    media: quoted
                        .and_then(|quoted| quoted.content.media.into_iter().next())
                        .map(|media| {
                            let mut media = chat_media(store, account, id, media);
                            media.spoiler |= covered;
                            media
                        }),
                }
            }
            None => ChatQuote {
                message_id: 0,
                chat_id: 0,
                sender_name: String::new(),
                outgoing: false,
                text: String::new(),
                kind: String::new(),
                media: None,
            },
        }),
        None => None,
    };
    let error = match row.state {
        MessageState::Failed => store.send_error(row.id)?.unwrap_or_default(),
        _ => String::new(),
    };
    let sender_avatar = match &row.sender {
        // Nobody needs to see themselves.
        Some(sender) if faces && !row.outgoing && row.content.notice.is_none() => {
            avatar(store, account, sender, row.conversation_id, true)?
        }
        _ => String::new(),
    };
    let shown = |media: Media| chat_media(store, account, row.id, media);
    let can_forward = can_forward(row.state, &row.content);
    let mut content = row.content;
    let forwarded_from = match &content.forwarded {
        Some(before) => store
            .name_of(&before.author)?
            .unwrap_or_else(|| before.name.clone()),
        None => String::new(),
    };
    let preview = content.preview.take().filter(LinkPreview::says_any);
    let source = match row.outgoing {
        true => markup::write(&content, blocks).map(|(typed, _)| typed),
        false => None,
    };
    let notice = match content.notice {
        Some(notice) => {
            let mut names = Vec::new();
            for actor in &notice.actors {
                names.push(store.actor_name(actor)?.unwrap_or_default());
            }
            Some(ChatNotice {
                kind: notice.kind,
                names,
                detail: notice.detail,
            })
        }
        None => None,
    };
    Ok(ChatMessage {
        id: row.id,
        sender_id: row.sender.unwrap_or_default(),
        sender_name: row.sender_name,
        sender_avatar,
        outgoing: row.outgoing,
        date: row.date,
        edited: row.edited,
        state: row.state.as_str().into(),
        error,
        seen,
        runs: runs(&content.text, &content.entities),
        source: source.unwrap_or_default(),
        media: content.media.into_iter().map(shown).collect(),
        preview: preview.map(|preview| ChatLinkPreview {
            url: preview.url,
            site: preview.site,
            title: preview.title,
            description: preview.description,
            picture: preview.picture.map(shown),
        }),
        notice,
        unsupported: content.unsupported.unwrap_or_default(),
        forwarded: content.forwarded.is_some(),
        forwarded_from,
        can_forward,
        edit_until: None,
        delete_until: None,
        reply_to,
        reactions: row
            .reactions
            .into_iter()
            .map(|total| ChatReaction {
                key: total.key,
                count: total.count,
                mine: total.mine,
            })
            .collect(),
        thread: String::new(),
        in_thread: false,
        replies: 0,
        missing_before,
    })
}

/// Cut `text` wherever its formatting changes. Formatting that doesn't fit the
/// text is left out.
fn runs(text: &str, entities: &[Entity]) -> Vec<ChatTextRun> {
    let entities: Vec<_> = entities
        .iter()
        .filter(|entity| entity.start < entity.end && text.get(entity.start..entity.end).is_some())
        .collect();
    let mut cuts = BTreeSet::from([0, text.len()]);
    for entity in &entities {
        cuts.extend([entity.start, entity.end]);
    }
    let cuts: Vec<usize> = cuts.into_iter().collect();
    cuts.windows(2)
        .map(|cut| {
            let mut run = ChatTextRun {
                text: text[cut[0]..cut[1]].into(),
                ..ChatTextRun::default()
            };
            for entity in &entities {
                if entity.start > cut[0] || entity.end < cut[1] {
                    continue;
                }
                let style = match &entity.kind {
                    EntityKind::Bold => "bold",
                    EntityKind::Italic => "italic",
                    EntityKind::Underline => "underline",
                    EntityKind::Strikethrough => "strikethrough",
                    EntityKind::Spoiler => "spoiler",
                    EntityKind::Code => "code",
                    EntityKind::Pre { .. } => "pre",
                    EntityKind::Quote => "quote",
                    EntityKind::Link { url } => {
                        run.url = url.clone();
                        "link"
                    }
                    EntityKind::Mention { actor } => {
                        run.actor = actor.clone();
                        "mention"
                    }
                };
                if !run.styles.iter().any(|known| known == style) {
                    run.styles.push(style.into());
                }
            }
            run
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_where_its_look_changes() {
        let entity = |start, end, kind| Entity { start, end, kind };
        let text = "héllo wörld";
        let cut = runs(
            text,
            &[
                entity(0, 6, EntityKind::Bold),
                entity(3, 13, EntityKind::Italic),
                // Through the middle of a letter, and past the end.
                entity(2, 4, EntityKind::Code),
                entity(5, 99, EntityKind::Code),
            ],
        );
        let cut: Vec<_> = cut
            .iter()
            .map(|run| (&*run.text, run.styles.join(" ")))
            .collect();
        assert_eq!(
            cut,
            [
                ("hé", "bold".to_string()),
                ("llo", "bold italic".into()),
                (" wörld", "italic".into()),
            ]
        );
        assert!(runs("", &[]).is_empty());
        let link = entity(
            0,
            2,
            EntityKind::Link {
                url: "https://example.org".into(),
            },
        );
        assert_eq!(runs("go", &[link])[0].url, "https://example.org");
    }
}
