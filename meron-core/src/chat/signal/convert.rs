//! Signal's messages in Meron's terms, and back.
//!
//! Signal names a message by who wrote it and when, to the millisecond. A
//! person's conversation goes by their account id (ACI), as they do; a
//! group's by its own id.

use anyhow::{Context, Result};
use libsignal_service::content::{
    AttachmentPointer, AttachmentPointerFlags, ContentBody, DataMessage, DataMessageFlags,
    Metadata, SyncMessage, sync_message,
};
use libsignal_service::prelude::{GroupMasterKey, GroupSecretParams};
use libsignal_service::proto::addressable_message::Author;
use libsignal_service::proto::body_range::{AssociatedValue, Style};
use libsignal_service::proto::conversation_identifier::Identifier;
use libsignal_service::proto::{
    AddressableMessage, BodyRange, ConversationIdentifier, receipt_message, typing_message,
};
use libsignal_service::protocol::{Aci, ServiceId};
use std::collections::BTreeSet;

use super::account::{self, ACCEPTED, Account, BLOCKED, Group, PROFILE_KEYS, SENT, TIMERS, Timer};
use super::files;
use super::keys::hex;
use super::library;
use crate::chat::adapter::{ChangeBatch, Ephemeral, RecoveryJob};
use crate::chat::model::*;
use crate::chat::runtime::now_ms;
use crate::chat::store::{ChatStore, PrivateWrite};
use crate::chat::text::{has_link, to_utf16, utf16_range};

/// The newest message format Meron reads. Senders mark messages that older
/// clients would misunderstand.
const PROTOCOL_VERSION: u32 = 8;
/// Stands in the text where a mention goes.
const PLACEHOLDER: &str = "\u{FFFC}";

pub(super) fn message_ref(author: &str, sent: u64) -> RemoteRef {
    RemoteRef::new("", format!("{author}:{sent}"))
}

/// Who wrote the message with this name, and when.
pub(super) fn parse_ref(target: &RemoteRef) -> Option<(&str, u64)> {
    let (author, sent) = target.id.rsplit_once(':')?;
    Some((author, sent.parse().ok()?))
}

pub(super) fn group_id(master_key: &[u8]) -> Result<String> {
    Ok(group_conversation(&group_bytes(master_key)?))
}

/// What Signal calls a group.
pub(super) fn group_bytes(master_key: &[u8]) -> Result<Vec<u8>> {
    let bytes: [u8; 32] = master_key.try_into().context("not a group key")?;
    let params = GroupSecretParams::derive_from_master_key(GroupMasterKey::new(bytes));
    Ok(params.get_group_identifier().to_vec())
}

fn group_conversation(id: &[u8]) -> String {
    format!("group:{}", hex(id))
}

/// Signal is moving ids from text to bytes, and sends either.
pub(super) fn aci(binary: Option<&[u8]>, text: Option<&str>) -> Option<String> {
    let id = binary
        .and_then(Aci::parse_from_service_id_binary)
        .or_else(|| text.and_then(Aci::parse_from_service_id_string))?;
    Some(id.service_id_string())
}

pub(super) fn capabilities() -> Capabilities {
    Capabilities {
        send: true,
        send_media: true,
        reply: true,
        edit_own: true,
        edit_always: false,
        delete_own: true,
        delete_others: false,
        delete_for_me: true,
        react: true,
        threads: false,
        start_threads: false,
        read_receipts: true,
        protected: false,
    }
}

/// Somebody got what was sent at these times. If one of them told them whose
/// phone number they wrote to, they needn't be told again.
pub(super) fn proof_arrived(
    store: &ChatStore,
    who: &str,
    times: &[u64],
) -> Result<Option<PrivateWrite>> {
    let told: Option<Vec<u64>> = account::load(store, account::BY_NUMBER, who)?;
    match told.is_some_and(|told| times.iter().any(|at| told.contains(at))) {
        true => account::write::<()>(account::BY_NUMBER, who, None).map(Some),
        false => Ok(None),
    }
}

pub(super) fn direct(aci: &str) -> ConversationPatch {
    ConversationPatch {
        kind: Some(ConversationKind::Direct),
        capabilities: Some(capabilities()),
        ..ConversationPatch::new(aci)
    }
}

/// What the user decided about somebody who began a chat, here or on another
/// device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Answer {
    pub accept: bool,
    pub block: bool,
    pub delete: bool,
}

/// For how long somebody blocked here stays so whatever the phone's list says:
/// it can be from before the phone knew. Not for ever, as they may be unblocked
/// there.
const LIST_IS_LATE: i64 = 10 * 60 * 1000;

/// What an answer does to what is stored.
pub(super) fn answered(
    store: &ChatStore,
    batch: &mut ChangeBatch,
    id: &str,
    answer: Answer,
) -> Result<()> {
    let mark = |space: &str, set: bool| PrivateWrite {
        space: space.into(),
        key: id.into(),
        value: set.then(Vec::new),
    };
    if answer.accept {
        let blocked = store.private(BLOCKED, id)?.is_some();
        batch.private.push(mark(ACCEPTED, true));
        batch.private.push(mark(BLOCKED, false));
        batch.changes.extend(taken_up(store, id)?);
        if blocked && let Some(group) = Group::load(store, id)? {
            // It may have been hidden, and changed since.
            batch.jobs.push(library::group_job(id, &group.master_key));
        }
        return Ok(());
    }
    if answer.block {
        batch.private.push(mark(BLOCKED, true));
    }
    if answer.delete {
        let gone = store.refs_until(id, i64::MAX, false)?;
        if !gone.is_empty() {
            batch.changes.push(Change::Deleted(gone));
        }
    }
    if answer.delete || store.is_request(id)? == Some(true) {
        batch.changes.push(Change::ConversationLeft(id.into()));
    }
    Ok(())
}

/// A conversation is no request any more, once the user has said something in it
/// or accepted it.
pub(super) fn taken_up(store: &ChatStore, id: &str) -> Result<Option<Change>> {
    let back = match store.is_request(id)? {
        Some(true) => None,
        Some(false) => return Ok(None),
        // Hidden while they were blocked.
        None if !id.starts_with("group:") && store.newest_position(id)?.is_some() => Some(true),
        None => return Ok(None),
    };
    Ok(Some(Change::ConversationUpdated(ConversationPatch {
        requested: Some(false),
        joined: back,
        ..ConversationPatch::new(id)
    })))
}

/// Who wrote something, and where.
struct Origin {
    sender: String,
    /// The other person, for messages outside of groups.
    peer: String,
    outgoing: bool,
    sent: u64,
    /// When this account first showed it to somebody, for messages from its
    /// other devices.
    shown: Option<u64>,
}

/// A group just looked up, and what to store of it.
pub(super) struct Fetched {
    pub id: String,
    pub group: Option<Group>,
    pub batch: ChangeBatch,
}

/// Where in a conversation something new goes: at the end, wherever this
/// device's clock has put what it sent. Something known stays.
pub(super) fn next_position(
    store: &ChatStore,
    name: &RemoteRef,
    conversation: &str,
    received: i64,
) -> Result<i64> {
    if let Some(found) = store.find_message(name)? {
        return Ok(found.position);
    }
    // The newest message may be gone, and still have been read.
    let read = match store.conversation_id(conversation)? {
        Some(id) => store.read_marker(id, "")?,
        None => None,
    };
    let newest = store.newest_position(conversation)?.max(read);
    Ok(newest.map_or(received, |newest| received.max(newest + 1)))
}

/// Turns one decrypted message into a batch.
pub(super) struct Converter<'a> {
    pub store: &'a ChatStore,
    pub account: Account,
    pub batch: ChangeBatch,
    pub ephemeral: Vec<Ephemeral>,
    /// The group the message is for, when that had to be looked up.
    pub fetched: Option<Fetched>,
    /// When the server got the message. Orders a conversation, because
    /// senders' clocks can say anything.
    position: i64,
}

impl<'a> Converter<'a> {
    pub fn new(store: &'a ChatStore, account: Account, received: i64) -> Self {
        Self {
            store,
            account,
            batch: ChangeBatch::default(),
            ephemeral: Vec::new(),
            fetched: None,
            position: received,
        }
    }

    fn push(&mut self, change: Change) {
        self.batch.changes.push(change);
    }

    fn write(&mut self, write: PrivateWrite) {
        self.batch.private.push(write);
    }

    fn save_account(&mut self) -> Result<()> {
        let write = self.account.write()?;
        self.write(write);
        Ok(())
    }

    pub fn blocked(&self, id: &str) -> Result<bool> {
        Ok(self.store.private(BLOCKED, id)?.is_some())
    }

    fn group(&self, id: &str) -> Result<Option<Group>> {
        match &self.fetched {
            Some(fetched) if fetched.id == id => Ok(fetched.group.clone()),
            _ => Group::load(self.store, id),
        }
    }

    /// The master key of the group a message is for, if it is one, or in a
    /// state, that isn't known here.
    pub fn unknown_group(
        &self,
        metadata: &Metadata,
        body: &ContentBody,
    ) -> Result<Option<Vec<u8>>> {
        let message = match body {
            ContentBody::DataMessage(message) => Some(message),
            ContentBody::EditMessage(edit) => edit.data_message.as_ref(),
            ContentBody::SynchronizeMessage(sync) => match &sync.content {
                Some(sync_message::Content::Sent(sent)) => said(sent),
                _ => None,
            },
            _ => None,
        };
        let Some(context) = message.and_then(|message| message.group_v2.as_ref()) else {
            return Ok(None);
        };
        let key = context.master_key();
        let Ok(id) = group_id(key) else {
            return Ok(None);
        };
        if self.blocked(&id)? || self.blocked(&metadata.sender.service_id_string())? {
            return Ok(None);
        }
        let known = Group::load(self.store, &id)?;
        let known = known.is_some_and(|group| group.revision >= context.revision());
        Ok((!known).then(|| key.to_vec()))
    }

    pub fn content(&mut self, metadata: &Metadata, body: ContentBody) -> Result<()> {
        // Only accounts write messages; a phone number's identity never does.
        let ServiceId::Aci(sender) = metadata.sender else {
            return Ok(());
        };
        let sender = sender.service_id_string();
        let me = self.account.me();
        if sender != me && self.blocked(&sender)? {
            return Ok(());
        }
        let origin = Origin {
            outgoing: sender == me,
            peer: sender.clone(),
            sent: metadata.client_timestamp.timestamp_millis() as u64,
            shown: None,
            sender,
        };
        match body {
            ContentBody::DataMessage(message) => self.data(&origin, &message),
            ContentBody::EditMessage(edit) => {
                self.edit(&origin, edit.target_sent_timestamp(), edit.data_message)
            }
            ContentBody::SynchronizeMessage(message) => self.sync(message),
            ContentBody::ReceiptMessage(receipt) => {
                let known = proof_arrived(self.store, &origin.sender, &receipt.timestamp)?;
                self.batch.private.extend(known);
                // Whether it reached them says nothing a user can act on.
                if receipt.r#type() != receipt_message::Type::Delivery {
                    let ours = receipt.timestamp.iter().map(|sent| message_ref(&me, *sent));
                    self.read(ours.collect(), Some(origin.sender))?;
                }
                Ok(())
            }
            ContentBody::TypingMessage(typing) => {
                let allowed = match &typing.group_id {
                    Some(id) => {
                        let id = group_conversation(id);
                        let group = self.group(&id)?;
                        !self.blocked(&id)? && group.is_some_and(|group| group.has(&origin.sender))
                    }
                    None => true,
                };
                if allowed && typing.action() == typing_message::Action::Started {
                    self.ephemeral.push(Ephemeral::Typing {
                        conversation: match &typing.group_id {
                            Some(id) => group_conversation(id),
                            None => origin.sender.clone(),
                        },
                        actor: origin.sender,
                    });
                }
                Ok(())
            }
            ContentBody::NullMessage(_)
            | ContentBody::CallMessage(_)
            | ContentBody::StoryMessage(_)
            // Answered where the keys are.
            | ContentBody::DecryptionErrorMessage(_) => Ok(()),
        }
    }

    /// The conversation a message belongs in. `None` when it isn't to be shown.
    fn conversation(&mut self, origin: &Origin, message: &DataMessage) -> Result<Option<String>> {
        let Some(context) = &message.group_v2 else {
            return Ok(Some(origin.peer.clone()));
        };
        let master_key = context.master_key();
        // Nothing of the kind exists.
        let Ok(id) = group_id(master_key) else {
            return Ok(None);
        };
        if self.blocked(&id)? {
            return Ok(None);
        }
        let mut current = false;
        if let Some(fetched) = &mut self.fetched
            && fetched.id == id
        {
            let ChangeBatch {
                changes, private, ..
            } = std::mem::take(&mut fetched.batch);
            self.batch.changes.extend(changes);
            self.batch.private.extend(private);
            current = true;
        }
        let known = self.group(&id)?;
        current |= known
            .as_ref()
            .is_some_and(|group| group.revision >= context.revision());
        if !current {
            // The server didn't say. Rather believe the sender than lose it.
            self.batch.jobs.push(library::group_job(&id, master_key));
        } else if !origin.outgoing && !known.is_some_and(|group| group.has(&origin.sender)) {
            return Ok(None);
        }
        // Being added to a group is the first thing one hears of it.
        if self.is_unasked(origin, &id)? {
            self.push(Change::ConversationUpdated(ConversationPatch {
                requested: Some(true),
                ..ConversationPatch::new(&id)
            }));
        }
        Ok(Some(id))
    }

    /// Whether somebody the user doesn't know begins a conversation with this.
    fn is_unasked(&self, origin: &Origin, conversation: &str) -> Result<bool> {
        let accepted = |id: &str| anyhow::Ok(self.store.private(ACCEPTED, id)?.is_some());
        // Until Signal's own list is here everybody looks like a stranger.
        if origin.outgoing
            || accepted(conversation)?
            || self.store.private(account::STORAGE, "version")?.is_none()
        {
            return Ok(false);
        }
        // In a group only who brought the user there counts, not everybody who
        // writes later.
        Ok(!conversation.starts_with("group:")
            || self.store.is_request(conversation)?.is_none() && !accepted(&origin.sender)?)
    }

    /// Whether the sender may do more in a conversation than react.
    fn may_write(&self, origin: &Origin, conversation: &str) -> Result<bool> {
        Ok(origin.outgoing
            || self
                .group(conversation)?
                .is_none_or(|group| group.may_write(&origin.sender)))
    }

    /// Whether a message is known to be in some other conversation.
    fn is_elsewhere(&self, conversation: &str, target: &RemoteRef) -> Result<bool> {
        let found = self.store.find_message(target)?;
        Ok(found.is_some_and(|found| found.conversation != conversation))
    }

    fn data(&mut self, origin: &Origin, message: &DataMessage) -> Result<()> {
        let Some(conversation) = self.conversation(origin, message)? else {
            return Ok(());
        };
        self.profile(origin, message)?;
        if let Some(delete) = &message.delete {
            let target = message_ref(&origin.sender, delete.target_sent_timestamp());
            if !self.is_elsewhere(&conversation, &target)? {
                self.push(Change::Deleted(vec![target]));
            }
        } else if let Some(delete) = &message.admin_delete {
            let admin = self
                .group(&conversation)?
                .is_some_and(|group| group.admins.contains(&origin.sender));
            if let Some(author) = aci(delete.target_author_aci_binary.as_deref(), None)
                && admin
                && self.is_in(&conversation, &author, delete.target_sent_timestamp())?
            {
                let target = message_ref(&author, delete.target_sent_timestamp());
                self.push(Change::Deleted(vec![target]));
            }
        } else if let Some(reaction) = &message.reaction {
            if message.story_context.is_none()
                && let Some(author) = aci(
                    reaction.target_author_aci_binary.as_deref(),
                    reaction.target_author_aci.as_deref(),
                )
            {
                let target = message_ref(&author, reaction.target_sent_timestamp());
                if !self.is_elsewhere(&conversation, &target)? {
                    self.push(Change::ReactionSet {
                        target,
                        actor: origin.sender.clone(),
                        key: (!reaction.remove()).then(|| reaction.emoji().to_string()),
                    });
                }
            }
        } else if message.poll_vote.is_some()
            || message.poll_terminate.is_some()
            || message.pin_message.is_some()
            || message.unpin_message.is_some()
            // Comments on a story, which Meron doesn't show.
            || message.story_context.is_some() && message.group_v2.is_some()
        {
        } else {
            self.message(origin, conversation, message)?;
        }
        Ok(())
    }

    /// Whether a message is known to be in a conversation.
    fn is_in(&self, conversation: &str, author: &str, sent: u64) -> Result<bool> {
        Ok(self
            .store
            .find_message(&message_ref(author, sent))?
            .is_some_and(|found| found.conversation == conversation))
    }

    fn message(
        &mut self,
        origin: &Origin,
        conversation: String,
        message: &DataMessage,
    ) -> Result<()> {
        let flag = message.flags() & DataMessageFlags::ExpirationTimerUpdate as u32 != 0;
        let content = if flag {
            Content {
                notice: Some(Notice {
                    kind: "timer".into(),
                    detail: message.expire_timer().to_string(),
                    ..Notice::default()
                }),
                ..Content::default()
            }
        } else {
            self.words(message)?
        };
        // Changes to a group and to profiles come as messages too, and don't
        // state the timer.
        if content == Content::default() || !self.may_write(origin, &conversation)? {
            return Ok(());
        }
        let timer = self.timer(&conversation, message)?;
        // Only a message starts a conversation, not a change to one.
        let requested = self.is_unasked(origin, &conversation)?.then_some(true);
        self.push(Change::Conversation(if message.group_v2.is_some() {
            ConversationPatch {
                kind: Some(ConversationKind::Group),
                requested,
                ..ConversationPatch::new(&conversation)
            }
        } else {
            ConversationPatch {
                // Back again, if it was deleted.
                joined: Some(true),
                requested,
                ..direct(&conversation)
            }
        }));
        let date = (origin.sent as i64).min(self.position);
        let expiry = if flag { None } else { timer.millis() };
        let shown = origin.shown.map_or(date, |shown| shown as i64);
        let name = message_ref(&origin.sender, origin.sent);
        let position = next_position(self.store, &name, &conversation, self.position)?;
        self.push(Change::Message(RemoteMessage {
            refs: vec![name],
            sender: Some(origin.sender.clone()),
            outgoing: origin.outgoing,
            reply_to: message.quote.as_ref().and_then(|quote| {
                let author = aci(
                    quote.author_aci_binary.as_deref(),
                    quote.author_aci.as_deref(),
                )?;
                Some(message_ref(&author, quote.id()))
            }),
            expires_at: expiry.filter(|_| origin.outgoing).map(|ms| shown + ms),
            expires_after: expiry.filter(|_| !origin.outgoing),
            live: true,
            ..RemoteMessage::new(conversation, position, date, content)
        }));
        Ok(())
    }

    fn edit(&mut self, origin: &Origin, target: u64, message: Option<DataMessage>) -> Result<()> {
        let Some(message) = message else {
            return Ok(());
        };
        let Some(conversation) = self.conversation(origin, &message)? else {
            return Ok(());
        };
        if !self.may_write(origin, &conversation)?
            || self.is_elsewhere(&conversation, &message_ref(&origin.sender, target))?
        {
            return Ok(());
        }
        let content = self.words(&message)?;
        self.batch
            .changes
            .extend(edited(&origin.sender, target, origin.sent, content));
        Ok(())
    }

    /// Learn how long messages in this conversation last from now on.
    fn timer(&mut self, conversation: &str, message: &DataMessage) -> Result<Timer> {
        let known = Timer::load(self.store, conversation)?;
        let stated = Timer {
            seconds: message.expire_timer(),
            version: message.expire_timer_version(),
        };
        let is_group = conversation.starts_with("group:");
        if !is_group && stated != known && stated.version >= known.version {
            self.write(account::write(TIMERS, conversation, Some(&stated))?);
        }
        Ok(stated)
    }

    /// Keep the key to the sender's profile, and look up a name we lack.
    fn profile(&mut self, origin: &Origin, message: &DataMessage) -> Result<()> {
        let sender = &origin.sender;
        let mut key = self.store.private(PROFILE_KEYS, sender)?;
        if let Some(new) = &message.profile_key
            && new.len() == 32
            && key.as_ref() != Some(new)
        {
            key = Some(new.clone());
            self.batch.changes.push(Change::Picture {
                of: sender.clone(),
                source: None,
            });
            self.write(PrivateWrite {
                space: PROFILE_KEYS.into(),
                key: sender.clone(),
                value: key.clone(),
            });
        }
        if key.is_some() && account::is_nameless(self.store, sender)? {
            self.batch.jobs.push(library::profile_job(sender));
        }
        Ok(())
    }

    fn words(&self, message: &DataMessage) -> Result<Content> {
        let unsupported = if message.is_view_once() {
            // To be seen on one device, once. Meron isn't it.
            return Ok(Content {
                unsupported: Some("view_once".into()),
                ..Content::default()
            });
        } else if message.poll_create.is_some() {
            Some("poll")
        } else if !message.contact.is_empty() {
            Some("contact")
        } else if message.payment.is_some() {
            Some("payment")
        } else if message.gift_badge.is_some() {
            Some("gift")
        } else if message.group_call_update.is_some() {
            Some("group_call")
        } else if message.required_protocol_version() > PROTOCOL_VERSION {
            Some("newer_version")
        } else {
            None
        };
        let mut content = self.formatted(message.body(), &message.body_ranges)?;
        if let Some(poll) = &message.poll_create {
            content = Content::text(poll.question());
        }
        content.unsupported = unsupported.map(str::to_string);
        content.media = message.attachments.iter().map(media).collect();
        if let Some(sticker) = &message.sticker
            && let Some(data) = &sticker.data
        {
            content.media.push(Media {
                kind: MediaKind::Sticker,
                name: sticker.emoji().to_string(),
                ..media(data)
            });
        }
        content.preview = message
            .preview
            .first()
            .filter(|preview| {
                // The sender's word: it has to be about what is there to see.
                preview.url().starts_with("https://") && has_link(&content, preview.url())
            })
            .map(|preview| LinkPreview {
                url: preview.url().into(),
                site: String::new(),
                title: preview.title().into(),
                description: preview.description().into(),
                picture: preview.image.as_ref().map(media),
                pending: false,
            });
        Ok(content)
    }

    fn formatted(&self, body: &str, ranges: &[BodyRange]) -> Result<Content> {
        let mut entities: Vec<Entity> = ranges
            .iter()
            .filter_map(|range| {
                let (start, end) =
                    utf16_range(body, range.start() as usize, range.length() as usize)?;
                let kind = match range.associated_value.as_ref()? {
                    AssociatedValue::Style(style) => match Style::try_from(*style).ok()? {
                        Style::None => return None,
                        Style::Bold => EntityKind::Bold,
                        Style::Italic => EntityKind::Italic,
                        Style::Spoiler => EntityKind::Spoiler,
                        Style::Strikethrough => EntityKind::Strikethrough,
                        Style::Monospace => EntityKind::Code,
                    },
                    AssociatedValue::MentionAci(id) => EntityKind::Mention {
                        actor: aci(None, Some(id))?,
                    },
                    AssociatedValue::MentionAciBinary(id) => EntityKind::Mention {
                        actor: aci(Some(id), None)?,
                    },
                };
                Some(Entity { start, end, kind })
            })
            .collect();
        let mut text = body.to_string();
        // From the end, so that earlier mentions stay where they are.
        entities.sort_by_key(|entity| (entity.start, entity.end));
        for index in (0..entities.len()).rev() {
            let Entity { start, end, kind } = entities[index].clone();
            if let EntityKind::Mention { actor } = kind
                && text[start..end] == *PLACEHOLDER
            {
                let name = self.store.actor_name(&actor)?;
                let name = format!("@{}", name.as_deref().unwrap_or("…"));
                replace(&mut text, &mut entities, start, end, &name);
            }
        }
        Ok(Content {
            entities,
            ..Content::text(text)
        })
    }

    /// Move the read marker of each conversation `refs` are in. `None` is this
    /// account, reading elsewhere.
    fn read(&mut self, refs: Vec<RemoteRef>, reader: Option<String>) -> Result<()> {
        let mut furthest = std::collections::BTreeMap::new();
        for target in refs {
            if let Some(found) = self.store.find_message(&target)? {
                let position = furthest.entry(found.conversation).or_insert(found.position);
                *position = found.position.max(*position);
            }
        }
        for (conversation, position) in furthest {
            // One who isn't in the group can't have read it.
            if let Some(reader) = &reader
                && *reader != conversation
                && !Group::load(self.store, &conversation)?
                    .is_some_and(|group| group.members.contains(reader))
            {
                continue;
            }
            self.push(Change::Read {
                conversation,
                reader: reader.clone(),
                position,
            });
        }
        Ok(())
    }

    /// What the account's other devices did.
    fn sync(&mut self, message: SyncMessage) -> Result<()> {
        let read: Vec<_> = message
            .read
            .iter()
            .map(|read| (&read.sender_aci_binary, &read.sender_aci, read.timestamp()))
            .filter_map(|(binary, text, sent)| {
                Some(message_ref(&aci(binary.as_deref(), text.as_deref())?, sent))
            })
            .collect();
        self.read(read, None)?;
        match message.content {
            Some(sync_message::Content::Sent(sent)) => self.sent(sent),
            Some(sync_message::Content::FetchLatest(latest)) => {
                use sync_message::fetch_latest::Type;
                match latest.r#type() {
                    Type::StorageManifest => self.batch.jobs.push(library::storage_job()),
                    Type::LocalProfile => {
                        let me = self.account.me();
                        self.push(Change::Actor(ActorPatch {
                            is_self: Some(true),
                            ..ActorPatch::new(&me)
                        }));
                        self.push(Change::Picture {
                            of: me,
                            source: None,
                        });
                    }
                    _ => {}
                }
                Ok(())
            }
            Some(sync_message::Content::Keys(keys)) => {
                let pool: Option<libsignal_service::libsignal_account_keys::AccountEntropyPool> =
                    keys.account_entropy_pool().parse().ok();
                if let Some(pool) = pool {
                    self.account.master_key = Some(pool.derive_svr_key());
                    self.save_account()?;
                    // Under a new key everything looks changed.
                    self.write(account::write::<u64>(account::STORAGE, "version", None)?);
                    self.batch.jobs.push(library::storage_job());
                }
                Ok(())
            }
            Some(sync_message::Content::Configuration(settings)) => {
                if let Some(read_receipts) = settings.read_receipts {
                    self.account.read_receipts = read_receipts;
                    self.save_account()?;
                }
                Ok(())
            }
            Some(sync_message::Content::Blocked(blocked)) => {
                let people = blocked
                    .acis_binary
                    .iter()
                    .filter_map(|id| aci(Some(id), None))
                    .chain(blocked.acis.iter().filter_map(|id| aci(None, Some(id))));
                let groups = blocked.group_ids.iter().map(|id| group_conversation(id));
                set_blocked(self.store, &mut self.batch, people.chain(groups).collect())
            }
            Some(sync_message::Content::MessageRequestResponse(response)) => self.answer(&response),
            Some(sync_message::Content::DeleteForMe(delete)) => self.delete_for_me(delete),
            _ => Ok(()),
        }
    }

    fn sent(&mut self, sent: sync_message::Sent) -> Result<()> {
        let me = self.account.me();
        let origin = Origin {
            sender: me.clone(),
            // Without a recipient it went to a group, which says so itself.
            peer: aci(
                sent.destination_service_id_binary.as_deref(),
                sent.destination_service_id.as_deref(),
            )
            .unwrap_or_default(),
            outgoing: true,
            sent: sent.timestamp(),
            shown: sent.expiration_start_timestamp.filter(|at| *at > 0),
        };
        let Some(content) = said(&sent) else {
            return Ok(());
        };
        let conversation = match &content.group_v2 {
            Some(context) => match group_id(context.master_key()) {
                Ok(id) => id,
                Err(_) => return Ok(()),
            },
            None if origin.peer.is_empty() => return Ok(()),
            None => origin.peer.clone(),
        };
        if content.group_v2.is_some() && sent.message.is_some() {
            // For an edit made here. More of them can follow in another.
            let at = origin.sent.to_string();
            let known: Option<BTreeSet<String>> = account::load(self.store, SENT, &at)?;
            let mut reached = known.unwrap_or_default();
            reached.extend(sent.unidentified_status.iter().filter_map(|to| {
                aci(
                    to.destination_service_id_binary.as_deref(),
                    to.destination_service_id.as_deref(),
                )
            }));
            if !reached.is_empty() {
                self.write(account::write(SENT, &at, Some(&reached))?);
            }
        }
        // Changing a group, as by leaving it, isn't taking it up.
        let changes_group = content.group_v2.as_ref();
        if !changes_group.is_some_and(|group| group.group_change.is_some()) {
            let taken_up = taken_up(self.store, &conversation)?;
            self.batch.changes.extend(taken_up);
            self.write(PrivateWrite {
                space: ACCEPTED.into(),
                key: conversation,
                value: Some(Vec::new()),
            });
        }
        match (sent.message, sent.edit_message) {
            (Some(message), _) => self.data(&origin, &message),
            (_, Some(edit)) => self.edit(&origin, edit.target_sent_timestamp(), edit.data_message),
            _ => Ok(()),
        }
    }

    /// The user answered a stranger on another device.
    fn answer(&mut self, response: &sync_message::MessageRequestResponse) -> Result<()> {
        use sync_message::message_request_response::Type;
        let id = match &response.group_id {
            Some(id) => Some(group_conversation(id)),
            None => aci(
                response.thread_aci_binary.as_deref(),
                response.thread_aci.as_deref(),
            ),
        };
        let (accept, block, delete) = match response.r#type() {
            Type::Accept => (true, false, false),
            Type::Delete => (false, false, true),
            Type::Block | Type::BlockAndSpam => (false, true, false),
            Type::BlockAndDelete => (false, true, true),
            Type::Unknown | Type::Spam => return Ok(()),
        };
        let answer = Answer {
            accept,
            block,
            delete,
        };
        match id {
            Some(id) if id != self.account.me() => {
                answered(self.store, &mut self.batch, &id, answer)
            }
            _ => Ok(()),
        }
    }

    fn delete_for_me(&mut self, delete: sync_message::DeleteForMe) -> Result<()> {
        let mut gone = BTreeSet::new();
        for messages in &delete.message_deletes {
            gone.extend(messages.messages.iter().filter_map(addressed));
        }
        for deleted in &delete.conversation_deletes {
            let Some(conversation) = deleted.conversation.as_ref().and_then(identified) else {
                continue;
            };
            // What came after the newest message the other device had stays.
            let mut newest = None;
            for message in deleted
                .most_recent_messages
                .iter()
                .chain(&deleted.most_recent_non_expiring_messages)
                .filter_map(addressed)
            {
                if let Some(found) = self.store.find_message(&message)?
                    && found.conversation == conversation
                {
                    newest = newest.max(Some(found.position));
                }
            }
            if let Some(newest) = newest {
                gone.extend(self.store.refs_until(&conversation, newest, false)?);
            }
        }
        if !gone.is_empty() {
            self.push(Change::Deleted(gone.into_iter().collect()));
        }
        Ok(())
    }
}

/// What another device of the account sent.
fn said(sent: &sync_message::Sent) -> Option<&DataMessage> {
    let edit = sent.edit_message.as_ref();
    let edited = edit.and_then(|edit| edit.data_message.as_ref());
    sent.message.as_ref().or(edited)
}

/// An edit is a message of its own, and what comes later may name either.
pub(super) fn edited(author: &str, target: u64, sent: u64, content: Content) -> [Change; 2] {
    let target = message_ref(author, target);
    [
        Change::AlsoNamed {
            target: target.clone(),
            name: message_ref(author, sent),
        },
        Change::Edited {
            target,
            revision: sent as i64,
            content,
        },
    ]
}

/// Block these and nobody else, but for those just blocked here.
pub(super) fn set_blocked(
    store: &ChatStore,
    batch: &mut ChangeBatch,
    blocked: BTreeSet<String>,
) -> Result<()> {
    let write = |key: &str, value| PrivateWrite {
        space: BLOCKED.into(),
        key: key.into(),
        value,
    };
    for (id, at) in store.private_all(BLOCKED)? {
        let at: Option<i64> = serde_json::from_slice(&at).ok();
        let just_now = at.is_some_and(|at| (0..LIST_IS_LATE).contains(&(now_ms() - at)));
        if !blocked.contains(&id) && !just_now {
            batch.private.push(write(&id, None));
        }
    }
    for id in &blocked {
        batch.private.push(write(id, Some(Vec::new())));
        // Blocking is an answer too.
        if store.is_request(id)? == Some(true) {
            batch.changes.push(Change::ConversationLeft(id.clone()));
        }
    }
    Ok(())
}

fn addressed(message: &AddressableMessage) -> Option<RemoteRef> {
    let author = match message.author.as_ref()? {
        Author::AuthorServiceId(id) => aci(None, Some(id)),
        Author::AuthorServiceIdBinary(id) => aci(Some(id), None),
        Author::AuthorE164(_) => None,
    }?;
    Some(message_ref(&author, message.sent_timestamp()))
}

fn identified(conversation: &ConversationIdentifier) -> Option<String> {
    match conversation.identifier.as_ref()? {
        Identifier::ThreadServiceId(id) => aci(None, Some(id)),
        Identifier::ThreadServiceIdBinary(id) => aci(Some(id), None),
        Identifier::ThreadGroupId(id) => Some(group_conversation(id)),
        Identifier::ThreadE164(_) => None,
    }
}

fn media(pointer: &AttachmentPointer) -> Media {
    let mime = pointer.content_type();
    // The whole of a message that is too long for one.
    let name = match (pointer.file_name(), mime) {
        ("", "text/x-signal-plain") => "message.txt".into(),
        (name, _) => name.to_string(),
    };
    let flag = |flag| pointer.flags() & flag as u32 != 0;
    let kind = if flag(AttachmentPointerFlags::VoiceMessage) {
        MediaKind::Voice
    } else if flag(AttachmentPointerFlags::Gif) {
        MediaKind::Animation
    } else {
        match mime.split('/').next() {
            Some("image") => MediaKind::Photo,
            Some("video") => MediaKind::Video,
            Some("audio") => MediaKind::Audio,
            _ => MediaKind::File,
        }
    };
    Media {
        kind,
        source: files::source(pointer),
        name,
        mime: mime.to_string(),
        size: pointer.size().into(),
        width: pointer.width().try_into().unwrap_or(0),
        height: pointer.height().try_into().unwrap_or(0),
        duration_ms: 0,
        spoiler: false,
    }
}

/// Put `new` in place of `text[start..end]`, moving entities along.
fn replace(text: &mut String, entities: &mut [Entity], start: usize, end: usize, new: &str) {
    text.replace_range(start..end, new);
    let moved = |at: usize| {
        if at >= end {
            at - (end - start) + new.len()
        } else {
            at
        }
    };
    for entity in entities {
        entity.start = moved(entity.start);
        entity.end = moved(entity.end);
    }
}

/// A message's text and formatting as Signal takes them. What Signal has no
/// style for stays plain.
pub(super) fn to_signal(content: &Content) -> (String, Vec<BodyRange>) {
    let mut text = content.text.clone();
    let mut entities = content.entities.clone();
    entities.sort_by_key(|entity| (entity.start, entity.end));
    // Two can't be in the same place.
    let mut free = text.len();
    for index in (0..entities.len()).rev() {
        let Entity { start, end, kind } = entities[index].clone();
        if matches!(kind, EntityKind::Mention { .. }) && end <= free {
            free = start;
            replace(&mut text, &mut entities, start, end, PLACEHOLDER);
        }
    }
    let ranges = entities
        .iter()
        .filter_map(|entity| {
            let style = |style: Style| Some(AssociatedValue::Style(style as i32));
            let value = match &entity.kind {
                EntityKind::Bold => style(Style::Bold),
                EntityKind::Italic => style(Style::Italic),
                EntityKind::Spoiler => style(Style::Spoiler),
                EntityKind::Strikethrough => style(Style::Strikethrough),
                EntityKind::Code | EntityKind::Pre { .. } => style(Style::Monospace),
                EntityKind::Mention { actor } => Aci::parse_from_service_id_string(actor)
                    .map(|aci| AssociatedValue::MentionAciBinary(aci.service_id_binary())),
                EntityKind::Underline | EntityKind::Quote | EntityKind::Link { .. } => None,
            }?;
            let (start, length) = to_utf16(&text, entity.start, entity.end)?;
            Some(BodyRange {
                start: Some(start as u32),
                length: Some(length as u32),
                associated_value: Some(value),
            })
        })
        .collect();
    (text, ranges)
}

pub(super) fn job(key: String, payload: impl Into<Vec<u8>>) -> RecoveryJob {
    RecoveryJob {
        key,
        payload: payload.into(),
    }
}
