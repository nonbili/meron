//! Telegram's types into Meron's.
//!
//! A conversation is named by kind and id: `u12` a user, `g12` a small group,
//! `c12` a channel or large group. Telegram numbers the messages of all users
//! and small groups together, and each channel's on its own, which is what a
//! message's scope says.

use grammers_tl_types as tl;
use std::collections::HashMap;
use tl::enums::{MessageEntity as TlEntity, Peer, Update};

use super::session::Peers;
use crate::chat::adapter::{ChangeBatch, Ephemeral};
use crate::chat::model::*;
use crate::chat::text::{first_link, has_link, to_utf16, utf16_range};

pub(super) fn user_key(id: i64) -> String {
    format!("u{id}")
}

pub(super) fn channel_key(id: i64) -> String {
    format!("c{id}")
}

pub(super) fn peer_key(peer: &Peer) -> String {
    match peer {
        Peer::User(peer) => user_key(peer.user_id),
        Peer::Chat(peer) => format!("g{}", peer.chat_id),
        Peer::Channel(peer) => channel_key(peer.channel_id),
    }
}

/// The message called `id` in `conversation`.
pub(super) fn message_ref(conversation: &str, id: i32) -> RemoteRef {
    let scope = if conversation.starts_with('c') {
        conversation
    } else {
        ""
    };
    RemoteRef::new(scope, id.to_string())
}

/// How a picture is named: Telegram's id for it, and which server has it.
pub(super) fn picture_name(photo_id: i64, dc_id: i32) -> String {
    format!("{photo_id}.{dc_id}")
}

/// Empty for someone without one.
pub(super) fn user_picture(photo: Option<&tl::enums::UserProfilePhoto>) -> String {
    match photo {
        Some(tl::enums::UserProfilePhoto::Photo(photo)) => {
            picture_name(photo.photo_id, photo.dc_id)
        }
        _ => String::new(),
    }
}

pub(super) fn chat_picture(photo: &tl::enums::ChatPhoto) -> String {
    match photo {
        tl::enums::ChatPhoto::Photo(photo) => picture_name(photo.photo_id, photo.dc_id),
        tl::enums::ChatPhoto::Empty => String::new(),
    }
}

fn millis(seconds: i32) -> i64 {
    i64::from(seconds) * 1000
}

fn muted_until(settings: &tl::enums::PeerNotifySettings) -> i64 {
    let tl::enums::PeerNotifySettings::Settings(settings) = settings;
    match settings.mute_until {
        Some(i32::MAX) => i64::MAX,
        Some(until) => millis(until),
        None => 0,
    }
}

/// Collects changes for one batch.
pub(super) struct Converter<'a> {
    pub self_id: i64,
    pub peers: &'a Peers,
    /// Our sends that Telegram just gave ids: conversation and message id to
    /// transaction.
    pub sent: HashMap<(String, i32), String>,
    pub batch: ChangeBatch,
    pub ephemeral: Vec<Ephemeral>,
    /// Somebody wrote whom we have no way to address yet.
    pub stranger: bool,
}

impl<'a> Converter<'a> {
    pub fn new(self_id: i64, peers: &'a Peers) -> Self {
        Self {
            self_id,
            peers,
            sent: HashMap::new(),
            batch: ChangeBatch::default(),
            ephemeral: Vec::new(),
            stranger: false,
        }
    }

    pub fn push(&mut self, change: Change) {
        self.batch.changes.push(change);
    }

    fn learn_hash(&mut self, key: &str, hash: Option<i64>) {
        let write = hash.and_then(|hash| self.peers.learn(key, hash));
        self.batch.private.extend(write);
    }

    fn picture(&mut self, of: &str, source: String) {
        self.push(Change::Picture {
            of: of.into(),
            source: Some(source),
        });
    }

    pub fn users(&mut self, users: Vec<tl::enums::User>) {
        for user in users {
            let tl::enums::User::User(user) = user else {
                continue;
            };
            let key = user_key(user.id);
            // A "min" user is as seen by somebody else, hash included.
            if !user.min {
                self.learn_hash(&key, user.access_hash);
            }
            // Others may see another picture than this account does.
            if !user.min || user.apply_min_photo {
                self.picture(&key, user_picture(user.photo.as_ref()));
            }
            let name = [user.first_name, user.last_name]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            self.push(Change::Actor(ActorPatch {
                remote_id: key.clone(),
                name: Some(name),
                username: (!user.min).then(|| user.username.unwrap_or_default()),
                is_self: Some(user.id == self.self_id),
                is_bot: Some(user.bot),
            }));
            let capabilities = Capabilities {
                send: !user.deleted,
                send_media: !user.deleted,
                reply: !user.deleted,
                edit_own: !user.deleted,
                edit_always: false,
                delete_own: true,
                delete_others: true,
                delete_for_me: true,
                react: !user.deleted,
                threads: false,
                start_threads: false,
                read_receipts: true,
                protected: false,
            };
            self.push(Change::ConversationUpdated(ConversationPatch {
                capabilities: Some(capabilities),
                ..ConversationPatch::new(key)
            }));
        }
    }

    pub fn chats(&mut self, chats: Vec<tl::enums::Chat>) {
        use tl::enums::Chat;
        for chat in chats {
            match chat {
                Chat::Chat(chat) => {
                    let key = format!("g{}", chat.id);
                    self.picture(&key, chat_picture(&chat.photo));
                    let joined = !chat.left && !chat.deactivated && !self.peers.just_left(&key);
                    let allowed = Allowed {
                        joined,
                        admin: chat.admin_rights.as_ref(),
                        creator: chat.creator,
                        banned: [chat.default_banned_rights.as_ref(), None],
                        shared: false,
                        broadcast: false,
                        forum: false,
                        protected: chat.noforwards,
                    };
                    let patch = ConversationPatch {
                        kind: Some(ConversationKind::Group),
                        title: Some(chat.title),
                        joined: Some(joined),
                        capabilities: Some(allowed.capabilities()),
                        ..ConversationPatch::new(key)
                    };
                    self.group(patch, joined);
                }
                Chat::Channel(chat) => {
                    let key = channel_key(chat.id);
                    if !chat.min {
                        self.learn_hash(&key, chat.access_hash);
                    }
                    self.picture(&key, chat_picture(&chat.photo));
                    let joined = !chat.left && !self.peers.just_left(&key);
                    let allowed = Allowed {
                        joined,
                        admin: chat.admin_rights.as_ref(),
                        creator: chat.creator,
                        banned: [
                            chat.default_banned_rights.as_ref(),
                            chat.banned_rights.as_ref(),
                        ],
                        shared: true,
                        broadcast: chat.broadcast,
                        forum: chat.forum,
                        protected: chat.noforwards,
                    };
                    let patch = ConversationPatch {
                        kind: Some(if chat.broadcast {
                            ConversationKind::Channel
                        } else {
                            ConversationKind::Group
                        }),
                        title: Some(chat.title),
                        // A "min" channel says nothing about our part in it.
                        joined: (!chat.min).then_some(joined),
                        capabilities: (!chat.min).then(|| allowed.capabilities()),
                        ..ConversationPatch::new(key)
                    };
                    self.group(patch, joined && !chat.min);
                }
                Chat::Forbidden(chat) => {
                    self.forbidden(format!("g{}", chat.id), chat.title);
                }
                Chat::ChannelForbidden(chat) => self.forbidden(channel_key(chat.id), chat.title),
                _ => {}
            }
        }
    }

    fn group(&mut self, patch: ConversationPatch, member: bool) {
        self.push(if member {
            Change::Conversation(patch)
        } else {
            Change::ConversationUpdated(patch)
        });
    }

    fn forbidden(&mut self, key: String, title: String) {
        self.push(Change::ConversationUpdated(ConversationPatch {
            title: Some(title),
            joined: Some(false),
            capabilities: Some(Capabilities::default()),
            ..ConversationPatch::new(key)
        }));
    }

    /// A chat list entry: everything but the messages missing before its
    /// newest one.
    pub fn dialog(&mut self, dialog: &tl::types::Dialog) {
        let key = peer_key(&dialog.peer);
        self.push(Change::Conversation(ConversationPatch {
            pinned: Some(dialog.pinned),
            archived: Some(dialog.folder_id == Some(1)),
            muted_until: Some(muted_until(&dialog.notify_settings)),
            ..ConversationPatch::new(key.clone())
        }));
        self.push(Change::Unread {
            conversation: key.clone(),
            count: dialog.unread_count.into(),
            read: dialog.read_inbox_max_id.into(),
            until: Some(dialog.top_message.into()),
        });
        self.read_by_others(key, dialog.read_outbox_max_id);
    }

    fn read_by_us(&mut self, conversation: String, max_id: i32, unread: i32) {
        // The chat list may have brought newer messages already.
        self.push(Change::Unread {
            conversation,
            count: unread.into(),
            read: max_id.into(),
            until: None,
        });
    }

    fn read_by_others(&mut self, conversation: String, max_id: i32) {
        self.push(Change::Read {
            reader: Some(conversation.clone()),
            conversation,
            position: max_id.into(),
        });
    }

    pub fn message(&mut self, message: tl::enums::Message, updated: bool) {
        let Some((message, reactions)) = self.convert(message) else {
            return;
        };
        let conversation = &message.conversation;
        if conversation.starts_with('u') && self.peers.hash(conversation).is_none() {
            self.stranger = true;
        }
        let target = message.refs[0].clone();
        self.push(if updated {
            Change::MessageUpdated(message)
        } else {
            Change::Message(message)
        });
        if let Some(reactions) = reactions {
            self.reactions(target, reactions);
        }
    }

    fn convert(
        &self,
        message: tl::enums::Message,
    ) -> Option<(RemoteMessage, Option<tl::enums::MessageReactions>)> {
        use tl::enums::Message;
        let (id, peer, from, out, date, reply, ttl) = match &message {
            Message::Empty(_) => return None,
            Message::Message(m) => (
                m.id,
                &m.peer_id,
                &m.from_id,
                m.out,
                m.date,
                &m.reply_to,
                m.ttl_period,
            ),
            Message::Service(m) => (
                m.id,
                &m.peer_id,
                &m.from_id,
                m.out,
                m.date,
                &m.reply_to,
                m.ttl_period,
            ),
        };
        let conversation = peer_key(peer);
        let sender = match from {
            Some(from) => peer_key(from),
            None if out => user_key(self.self_id),
            None => conversation.clone(),
        };
        let (reply_to, thread) = reply_and_thread(&conversation, reply.as_ref());
        let (revision, edited, content, reactions) = match message {
            Message::Message(m) => {
                let revision = m.edit_date.map_or(0, i64::from);
                let edited = revision > 0 && !m.edit_hide;
                let content = Content {
                    forwarded: m.fwd_from.map(forwarded),
                    protected: m.noforwards,
                    ..content(m.message, m.entities.unwrap_or_default(), m.media)
                };
                (revision, edited, content, m.reactions)
            }
            Message::Service(m) => {
                let content = Content {
                    notice: Some(notice(m.action)),
                    ..Content::default()
                };
                (0, false, content, m.reactions)
            }
            Message::Empty(_) => return None,
        };
        let message = RemoteMessage {
            refs: vec![message_ref(&conversation, id)],
            txn: self.sent.get(&(conversation.clone(), id)).cloned(),
            sender: Some(sender),
            outgoing: out,
            thread,
            reply_to,
            revision,
            edited,
            expires_at: ttl.map(|ttl| millis(date) + millis(ttl)),
            ..RemoteMessage::new(conversation, id.into(), millis(date), content)
        };
        Some((message, reactions))
    }

    fn reactions(&mut self, target: RemoteRef, reactions: tl::enums::MessageReactions) {
        let tl::enums::MessageReactions::Reactions(reactions) = reactions;
        let totals = reactions
            .results
            .into_iter()
            .filter_map(|count| {
                let tl::enums::ReactionCount::Count(count) = count;
                Some(ReactionTotal {
                    key: reaction_key(count.reaction)?,
                    count: count.count.into(),
                    mine: count.chosen_order.is_some(),
                })
            })
            .collect();
        self.push(Change::ReactionTotals {
            target,
            totals,
            mine_known: !reactions.min,
        });
    }

    /// Note which of our sends the updates carry ids for, before converting
    /// them.
    pub fn find_sent<'u>(
        &mut self,
        updates: impl Iterator<Item = &'u Update>,
        transaction: impl Fn(i64) -> Option<(String, String)>,
    ) {
        for update in updates {
            if let Update::MessageId(update) = update
                && let Some((conversation, txn)) = transaction(update.random_id)
            {
                self.sent.insert((conversation, update.id), txn);
            }
        }
    }

    pub fn update(&mut self, update: Update) {
        match update {
            Update::NewMessage(u) => self.message(u.message, false),
            Update::NewChannelMessage(u) => self.message(u.message, false),
            Update::EditMessage(u) => self.message(u.message, true),
            Update::EditChannelMessage(u) => self.message(u.message, true),
            Update::DeleteMessages(u) => self.deleted("", &u.messages),
            Update::DeleteChannelMessages(u) => {
                self.deleted(&channel_key(u.channel_id), &u.messages);
            }
            Update::ReadHistoryInbox(u) => {
                self.read_by_us(peer_key(&u.peer), u.max_id, u.still_unread_count);
            }
            Update::ReadChannelInbox(u) => {
                self.read_by_us(channel_key(u.channel_id), u.max_id, u.still_unread_count);
            }
            Update::ReadHistoryOutbox(u) => self.read_by_others(peer_key(&u.peer), u.max_id),
            Update::ReadChannelOutbox(u) => {
                self.read_by_others(channel_key(u.channel_id), u.max_id);
            }
            Update::MessageReactions(u) => {
                self.reactions(message_ref(&peer_key(&u.peer), u.msg_id), u.reactions);
            }
            Update::DialogPinned(u) => {
                if let tl::enums::DialogPeer::Peer(peer) = u.peer {
                    self.push(Change::ConversationUpdated(ConversationPatch {
                        pinned: Some(u.pinned),
                        ..ConversationPatch::new(peer_key(&peer.peer))
                    }));
                }
            }
            Update::FolderPeers(u) => {
                for peer in u.folder_peers {
                    let tl::enums::FolderPeer::Peer(peer) = peer;
                    self.push(Change::ConversationUpdated(ConversationPatch {
                        archived: Some(peer.folder_id == 1),
                        ..ConversationPatch::new(peer_key(&peer.peer))
                    }));
                }
            }
            Update::NotifySettings(u) => {
                if let tl::enums::NotifyPeer::Peer(peer) = u.peer {
                    self.push(Change::ConversationUpdated(ConversationPatch {
                        muted_until: Some(muted_until(&u.notify_settings)),
                        ..ConversationPatch::new(peer_key(&peer.peer))
                    }));
                }
            }
            // Something about them is another, without saying what.
            Update::User(u) => self.push(Change::Picture {
                of: user_key(u.user_id),
                source: None,
            }),
            Update::UserTyping(u) => {
                self.typing(user_key(u.user_id), user_key(u.user_id), &u.action);
            }
            Update::ChatUserTyping(u) => {
                self.typing(format!("g{}", u.chat_id), peer_key(&u.from_id), &u.action);
            }
            Update::ChannelUserTyping(u) => {
                self.typing(channel_key(u.channel_id), peer_key(&u.from_id), &u.action);
            }
            // The rest is about things Meron doesn't show.
            _ => {}
        }
    }

    fn deleted(&mut self, conversation: &str, ids: &[i32]) {
        if !ids.is_empty() {
            let refs = ids.iter().map(|id| message_ref(conversation, *id));
            self.push(Change::Deleted(refs.collect()));
        }
    }

    fn typing(
        &mut self,
        conversation: String,
        actor: String,
        action: &tl::enums::SendMessageAction,
    ) {
        if matches!(
            action,
            tl::enums::SendMessageAction::SendMessageTypingAction
        ) {
            self.ephemeral.push(Ephemeral::Typing {
                conversation,
                actor,
            });
        }
    }
}

/// What decides what the account may do in a group or channel.
struct Allowed<'a> {
    joined: bool,
    admin: Option<&'a tl::enums::ChatAdminRights>,
    creator: bool,
    /// For everyone, and for this account.
    banned: [Option<&'a tl::enums::ChatBannedRights>; 2],
    /// Everyone sees the same copy of its messages: channels, and the groups
    /// Telegram keeps like them.
    shared: bool,
    broadcast: bool,
    forum: bool,
    protected: bool,
}

impl Allowed<'_> {
    fn capabilities(&self) -> Capabilities {
        type Banned = tl::types::ChatBannedRights;
        let admin = self.admin.map(|rights| {
            let tl::enums::ChatAdminRights::Rights(rights) = rights;
            rights
        });
        let runs_it = self.creator || admin.is_some();
        // Rules for everyone don't bind those who run the group.
        let allowed = |is_banned: fn(&Banned) -> bool| {
            self.joined
                && (runs_it
                    || !self.banned.iter().flatten().any(|rights| {
                        let tl::enums::ChatBannedRights::Rights(rights) = rights;
                        is_banned(rights)
                    }))
        };
        let send = if self.broadcast {
            self.joined && (self.creator || admin.is_some_and(|rights| rights.post_messages))
        } else {
            allowed(|rights| rights.send_messages || rights.send_plain)
        };
        // As Telegram's own apps have it.
        let edit_always = match (self.broadcast, self.shared) {
            (true, _) => self.creator || admin.is_some_and(|rights| rights.edit_messages),
            (_, true) => {
                let [everyone, me] = self.banned.map(|rights| {
                    rights.is_some_and(|rights| {
                        let tl::enums::ChatBannedRights::Rights(rights) = rights;
                        rights.pin_messages
                    })
                });
                self.creator || admin.is_some_and(|rights| rights.pin_messages) || !(everyone || me)
            }
            _ => false,
        };
        Capabilities {
            send,
            send_media: send && allowed(|rights| rights.send_media),
            reply: send,
            edit_own: send,
            edit_always,
            delete_own: self.joined,
            delete_others: self.joined
                && (self.creator || admin.is_some_and(|rights| rights.delete_messages)),
            delete_for_me: !self.shared,
            react: allowed(|rights| rights.send_reactions),
            threads: self.forum,
            start_threads: false,
            read_receipts: !self.broadcast,
            protected: self.protected,
        }
    }
}

fn forwarded(header: tl::enums::MessageFwdHeader) -> Forwarded {
    let tl::enums::MessageFwdHeader::Header(header) = header;
    Forwarded {
        author: header.from_id.as_ref().map(peer_key).unwrap_or_default(),
        name: header.from_name.unwrap_or_default(),
        of: None,
    }
}

fn reply_and_thread(
    conversation: &str,
    reply: Option<&tl::enums::MessageReplyHeader>,
) -> (Option<RemoteRef>, Option<String>) {
    let Some(tl::enums::MessageReplyHeader::Header(reply)) = reply else {
        return (None, None);
    };
    let thread = reply
        .forum_topic
        .then_some(reply.reply_to_top_id.or(reply.reply_to_msg_id))
        .flatten()
        .map(|id| id.to_string());
    // A message in a topic "replies" to the topic's first message unless it
    // also names the topic, and then it answers something in it.
    if reply.forum_topic && reply.reply_to_top_id.is_none() {
        return (None, thread);
    }
    let answered = reply
        .reply_to_msg_id
        .map(|id| match &reply.reply_to_peer_id {
            Some(peer) => message_ref(&peer_key(peer), id),
            None => message_ref(conversation, id),
        });
    (answered, thread)
}

/// Costs money, so it is only shown.
pub(super) const PAID: &str = "paid";

fn reaction_key(reaction: tl::enums::Reaction) -> Option<String> {
    use tl::enums::Reaction;
    Some(match reaction {
        Reaction::Emoji(emoji) => emoji.emoticon,
        Reaction::CustomEmoji(emoji) => format!("custom:{}", emoji.document_id),
        Reaction::Paid => PAID.into(),
        Reaction::Empty => return None,
    })
}

pub(super) fn reaction(key: &str) -> tl::enums::Reaction {
    match key.strip_prefix("custom:").and_then(|id| id.parse().ok()) {
        Some(document_id) => tl::types::ReactionCustomEmoji { document_id }.into(),
        None => tl::types::ReactionEmoji {
            emoticon: key.into(),
        }
        .into(),
    }
}

pub(super) fn content(
    text: String,
    entities: Vec<TlEntity>,
    media: Option<tl::enums::MessageMedia>,
) -> Content {
    use tl::enums::MessageMedia;
    let mut content = Content {
        entities: entities
            .into_iter()
            .filter_map(|e| entity(&text, e))
            .collect(),
        ..Content::text(text)
    };
    let mut words = String::new();
    let unsupported = match media {
        None | Some(MessageMedia::Empty) => {
            content.preview = first_link(&content).map(LinkPreview::nothing);
            None
        }
        Some(MessageMedia::WebPage(media)) => {
            // One that is covered isn't to show by its preview.
            let covers = |entity: &Entity| entity.kind == EntityKind::Spoiler;
            let covered = content.entities.iter().any(covers);
            let shows = |url: &str| !covered || has_link(&content, url);
            content.preview = match media.webpage {
                tl::enums::WebPage::Page(page) if !shows(&page.url) => {
                    Some(LinkPreview::nothing(page.url))
                }
                tl::enums::WebPage::Page(page) => Some(preview(page)),
                tl::enums::WebPage::Pending(page) => Some(LinkPreview {
                    pending: true,
                    ..LinkPreview::nothing(page.url.unwrap_or_default())
                }),
                _ => first_link(&content).map(LinkPreview::nothing),
            };
            None
        }
        // Gone some seconds after it is opened, so not to be kept here.
        Some(MessageMedia::Photo(tl::types::MessageMediaPhoto {
            ttl_seconds: Some(_),
            ..
        }))
        | Some(MessageMedia::Document(tl::types::MessageMediaDocument {
            ttl_seconds: Some(_),
            ..
        })) => Some("view_once"),
        Some(MessageMedia::Photo(media)) => match media.photo {
            Some(tl::enums::Photo::Photo(photo)) => {
                content.media.push(Media {
                    spoiler: media.spoiler,
                    ..photo_media(&photo)
                });
                None
            }
            _ => Some("expired"),
        },
        Some(MessageMedia::Document(media)) => match media.document {
            Some(tl::enums::Document::Document(document)) => {
                content.media.push(Media {
                    spoiler: media.spoiler,
                    ..document_media(&document)
                });
                None
            }
            _ => Some("expired"),
        },
        Some(MessageMedia::Contact(contact)) => {
            words = format!("{} {}", contact.first_name, contact.last_name)
                .trim()
                .to_string();
            Some("contact")
        }
        Some(MessageMedia::Venue(venue)) => {
            words = venue.title;
            Some("location")
        }
        Some(MessageMedia::Geo(_) | MessageMedia::GeoLive(_)) => Some("location"),
        Some(MessageMedia::Poll(media)) => {
            let tl::enums::Poll::Poll(poll) = media.poll;
            let tl::enums::TextWithEntities::Entities(question) = poll.question;
            words = question.text;
            Some("poll")
        }
        Some(MessageMedia::Dice(dice)) => {
            words = dice.emoticon;
            Some("dice")
        }
        Some(MessageMedia::Story(_)) => Some("story"),
        Some(MessageMedia::Invoice(invoice)) => {
            words = invoice.title;
            Some("invoice")
        }
        Some(_) => Some("other"),
    };
    content.unsupported = unsupported.map(str::to_string);
    if content.text.is_empty() {
        content.text = words;
    }
    content
}

fn entity(text: &str, entity: TlEntity) -> Option<Entity> {
    let (offset, length, kind) = match entity {
        TlEntity::Bold(e) => (e.offset, e.length, EntityKind::Bold),
        TlEntity::Italic(e) => (e.offset, e.length, EntityKind::Italic),
        TlEntity::Underline(e) => (e.offset, e.length, EntityKind::Underline),
        TlEntity::Strike(e) => (e.offset, e.length, EntityKind::Strikethrough),
        TlEntity::Spoiler(e) => (e.offset, e.length, EntityKind::Spoiler),
        TlEntity::Code(e) => (e.offset, e.length, EntityKind::Code),
        TlEntity::Pre(e) => (
            e.offset,
            e.length,
            EntityKind::Pre {
                language: e.language,
            },
        ),
        TlEntity::Blockquote(e) => (e.offset, e.length, EntityKind::Quote),
        TlEntity::TextUrl(e) => (e.offset, e.length, EntityKind::Link { url: e.url }),
        TlEntity::MentionName(e) => (
            e.offset,
            e.length,
            EntityKind::Mention {
                actor: user_key(e.user_id),
            },
        ),
        // Links, @names and the like show in the text as they are.
        _ => return None,
    };
    let (start, end) = utf16_range(text, offset.try_into().ok()?, length.try_into().ok()?)?;
    Some(Entity { start, end, kind })
}

/// Entities as Telegram takes them. A mention of somebody it can't address
/// goes as plain text.
pub(super) fn entities(content: &Content, peers: &Peers) -> Vec<TlEntity> {
    content
        .entities
        .iter()
        .filter_map(|entity| {
            let (offset, length) = to_utf16(&content.text, entity.start, entity.end)?;
            let (offset, length) = (offset.try_into().ok()?, length.try_into().ok()?);
            use tl::types;
            Some(match &entity.kind {
                EntityKind::Bold => types::MessageEntityBold { offset, length }.into(),
                EntityKind::Italic => types::MessageEntityItalic { offset, length }.into(),
                EntityKind::Underline => types::MessageEntityUnderline { offset, length }.into(),
                EntityKind::Strikethrough => types::MessageEntityStrike { offset, length }.into(),
                EntityKind::Spoiler => types::MessageEntitySpoiler { offset, length }.into(),
                EntityKind::Code => types::MessageEntityCode { offset, length }.into(),
                EntityKind::Pre { language } => types::MessageEntityPre {
                    offset,
                    length,
                    language: language.clone(),
                }
                .into(),
                EntityKind::Quote => types::MessageEntityBlockquote {
                    collapsed: false,
                    offset,
                    length,
                }
                .into(),
                EntityKind::Link { url } => types::MessageEntityTextUrl {
                    offset,
                    length,
                    url: url.clone(),
                }
                .into(),
                EntityKind::Mention { actor } => types::InputMessageEntityMentionName {
                    offset,
                    length,
                    user_id: types::InputUser {
                        user_id: actor.strip_prefix('u')?.parse().ok()?,
                        access_hash: peers.hash(actor)?,
                    }
                    .into(),
                }
                .into(),
            })
        })
        .collect()
}

/// What finds a file again. Telegram's references to files expire, so a
/// download starts by fetching the message for a new one.
fn source(kind: &str, id: i64, access_hash: i64, dc_id: i32, size: &str) -> String {
    serde_json::json!({
        "kind": kind, "id": id, "access_hash": access_hash, "dc": dc_id, "size": size,
    })
    .to_string()
}

fn preview(page: tl::types::WebPage) -> LinkPreview {
    let picture = match &page.photo {
        Some(tl::enums::Photo::Photo(photo)) => Some(photo_media(photo)),
        _ => None,
    };
    LinkPreview {
        url: page.url,
        site: page.site_name.unwrap_or_default(),
        title: page.title.unwrap_or_default(),
        description: page.description.unwrap_or_default(),
        picture,
        pending: false,
    }
}

fn photo_media(photo: &tl::types::Photo) -> Media {
    use tl::enums::PhotoSize;
    let largest = photo
        .sizes
        .iter()
        .filter_map(|size| match size {
            PhotoSize::Size(s) => Some((s.w, s.h, s.size, &s.r#type)),
            PhotoSize::Progressive(s) => {
                Some((s.w, s.h, s.sizes.iter().max().copied()?, &s.r#type))
            }
            _ => None,
        })
        .max_by_key(|(width, height, ..)| i64::from(*width) * i64::from(*height));
    let (width, height, size, kind) = match largest {
        Some((width, height, size, kind)) => (width, height, size, kind.as_str()),
        None => (0, 0, 0, ""),
    };
    Media {
        kind: MediaKind::Photo,
        source: source("photo", photo.id, photo.access_hash, photo.dc_id, kind),
        name: String::new(),
        mime: "image/jpeg".into(),
        size: size.into(),
        width,
        height,
        duration_ms: 0,
        spoiler: false,
    }
}

fn document_media(document: &tl::types::Document) -> Media {
    use tl::enums::DocumentAttribute;
    let mut media = Media {
        kind: MediaKind::File,
        source: source(
            "document",
            document.id,
            document.access_hash,
            document.dc_id,
            "",
        ),
        name: String::new(),
        mime: document.mime_type.clone(),
        size: document.size,
        width: 0,
        height: 0,
        duration_ms: 0,
        spoiler: false,
    };
    let (mut sticker, mut animated) = (false, false);
    for attribute in &document.attributes {
        match attribute {
            DocumentAttribute::Filename(a) => media.name = a.file_name.clone(),
            DocumentAttribute::ImageSize(a) => (media.width, media.height) = (a.w, a.h),
            DocumentAttribute::Video(a) => {
                media.kind = MediaKind::Video;
                (media.width, media.height) = (a.w, a.h);
                media.duration_ms = (a.duration * 1000.0) as i64;
            }
            DocumentAttribute::Audio(a) => {
                media.kind = if a.voice {
                    MediaKind::Voice
                } else {
                    MediaKind::Audio
                };
                media.duration_ms = millis(a.duration);
            }
            DocumentAttribute::Sticker(_) => sticker = true,
            DocumentAttribute::Animated => animated = true,
            _ => {}
        }
    }
    // Stickers can be videos, and animations always are.
    if sticker {
        media.kind = MediaKind::Sticker;
    } else if animated {
        media.kind = MediaKind::Animation;
    }
    media
}

fn notice(action: tl::enums::MessageAction) -> Notice {
    use tl::enums::MessageAction as Action;
    let named = |kind: &str| Notice {
        kind: kind.into(),
        ..Notice::default()
    };
    let about = |kind: &str, users: Vec<i64>| Notice {
        actors: users.into_iter().map(user_key).collect(),
        ..named(kind)
    };
    let titled = |kind: &str, title: String| Notice {
        detail: title,
        ..named(kind)
    };
    match action {
        Action::ChatCreate(a) => titled("created", a.title),
        Action::ChannelCreate(a) => titled("created", a.title),
        Action::ChatEditTitle(a) => titled("renamed", a.title),
        Action::ChatEditPhoto(_) => named("photo_changed"),
        Action::ChatDeletePhoto => named("photo_removed"),
        Action::ChatAddUser(a) => about("joined", a.users),
        Action::ChatJoinedByLink(_) | Action::ChatJoinedByRequest => named("joined"),
        Action::ChatDeleteUser(a) => about("left", vec![a.user_id]),
        Action::ChatMigrateTo(_) | Action::ChannelMigrateFrom(_) => named("upgraded"),
        Action::PinMessage => named("pinned"),
        Action::HistoryClear => named("cleared"),
        Action::PhoneCall(_) => named("call"),
        Action::ScreenshotTaken => named("screenshot"),
        Action::CustomAction(a) => titled("custom", a.message),
        _ => named("other"),
    }
}
