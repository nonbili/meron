//! Carrying out commands.
//!
//! A message goes out with a `random_id`, and Telegram refuses a second one
//! with the same. It is made from the transaction, so an update that names it
//! leads back to the outbox. The other commands do nothing the second time.

use anyhow::{Context, Result, bail};
use grammers_mtsender::InvocationError;
use grammers_tl_types as tl;
use serde::{Deserialize, Serialize};

use super::TelegramAdapter;
use super::convert::{Converter, PAID, entities, message_ref, peer_key, reaction};
use super::files;
use super::rpc::{call, fetch};
use crate::chat::adapter::*;
use crate::chat::model::{Change, Command, Content, Media, Original, RemoteRef};
use crate::chat::photo::Cleaned;
use crate::chat::store::ChatStore;

/// How many pages back to look for a message that was sent.
const FIND_PAGES: usize = 50;

/// Telegram's `edit_time_limit`.
pub(super) const EDIT_FOR: i64 = 48 * 60 * 60 * 1000;

fn random_id(txn: &str) -> Option<i64> {
    let digits = txn.get(..16)?;
    Some(u64::from_str_radix(digits, 16).ok()? as i64)
}

/// The conversation and transaction a `random_id` was made for, if it is still
/// in the outbox.
pub(super) fn transaction(store: &ChatStore, random_id: i64) -> Option<(String, String)> {
    let entries = store.outbox().ok()?;
    entries
        .into_iter()
        .find(|entry| self::random_id(&entry.txn) == Some(random_id))
        .map(|entry| (entry.command.conversation().to_string(), entry.txn))
}

/// What stays the same over every try.
#[derive(Serialize, Deserialize)]
struct Identity {
    random_id: i64,
    /// The newest message there was before the first try.
    after: i64,
}

pub(super) fn prepare(store: &ChatStore, txn: &str, command: Command) -> Result<Prepared> {
    if let Command::Delete {
        conversation,
        for_everyone: false,
        ..
    } = &command
        && conversation.starts_with('c')
    {
        bail!("Messages here can only be deleted for everyone.");
    }
    if let Command::Send { content, .. } = &command {
        if content.media.len() > 1 {
            bail!("a Telegram message has one attachment");
        }
        // Telegram has what it is to forward.
        if content.original().is_none() {
            content.media.iter().try_for_each(files::check_size)?;
        }
    }
    let identity = Identity {
        random_id: random_id(txn).context("a transaction that isn't a UUID")?,
        after: store
            .newest_position(command.conversation())?
            .unwrap_or_default(),
    };
    Ok(Prepared {
        txn: txn.into(),
        command,
        delivery: Delivery::Deduplicated,
        identity: serde_json::to_vec(&identity)?,
    })
}

pub(super) fn message_id(target: &RemoteRef) -> Result<i32> {
    target
        .id
        .parse()
        .context("not the id of a Telegram message")
}

/// What an error says about the request. `Err` when it says nothing.
fn failed(err: InvocationError) -> Result<Outcome> {
    let InvocationError::Rpc(rpc) = &err else {
        return Err(err.into());
    };
    Ok(match rpc.code {
        420 => Outcome::RetryAfter(i64::from(rpc.value.unwrap_or(60)) * 1000),
        // 401: signed out from another device. Trying again can't help, and the
        // user can send it again once signed in.
        400 | 401 | 403 | 404 | 406 => Outcome::Rejected(rpc.name.clone()),
        _ => return Err(err.into()),
    })
}

impl TelegramAdapter {
    pub(super) async fn send(&self, prepared: &Prepared) -> Result<Outcome> {
        let rpc = &*self.rpc;
        let conversation = prepared.command.conversation();
        let Some(peer) = self.peers.input_peer(conversation) else {
            return Ok(Outcome::Rejected("PEER_ID_INVALID".into()));
        };
        let channel = match &peer {
            tl::enums::InputPeer::Channel(peer) => self.peers.input_channel(peer.channel_id),
            _ => None,
        };
        let done = match &prepared.command {
            Command::Send { .. } => return self.send_message(prepared, peer).await,
            Command::Edit {
                target, content, ..
            } => {
                let request = tl::functions::messages::EditMessage {
                    no_webpage: false,
                    invert_media: false,
                    peer,
                    id: message_id(target)?,
                    message: Some(content.text.clone()),
                    media: None,
                    reply_markup: None,
                    entities: Some(entities(content, &self.peers)),
                    schedule_date: None,
                    schedule_repeat_period: None,
                    quick_reply_shortcut_id: None,
                    rich_message: None,
                };
                call(rpc, &request).await.map(drop)
            }
            Command::Delete {
                targets,
                for_everyone,
                ..
            } => {
                let id = targets.iter().map(message_id).collect::<Result<_>>()?;
                match channel {
                    // Always for everyone.
                    Some(channel) => {
                        let request = tl::functions::channels::DeleteMessages { channel, id };
                        call(rpc, &request).await.map(drop)
                    }
                    None => {
                        let request = tl::functions::messages::DeleteMessages {
                            revoke: *for_everyone,
                            id,
                        };
                        call(rpc, &request).await.map(drop)
                    }
                }
            }
            Command::React {
                target, key, added, ..
            } => {
                // Telegram takes all of this account's reactions to the message,
                // not one: subscribers can have several.
                let mut keys = self.store.my_reactions(target)?;
                keys.retain(|mine| mine != key && mine != PAID);
                if *added {
                    keys.push(key.clone());
                }
                let mut request = tl::functions::messages::SendReaction {
                    big: false,
                    add_to_recent: *added,
                    peer,
                    msg_id: message_id(target)?,
                    reaction: Some(keys.iter().map(|key| reaction(key)).collect()),
                };
                let mut answer = call(rpc, &request).await;
                if *added
                    && keys.len() > 1
                    && answer
                        .as_ref()
                        .is_err_and(|err| err.is("REACTIONS_TOO_MANY"))
                {
                    // One is all they may have, so it takes the other's place.
                    request.reaction = Some(vec![reaction(key)]);
                    answer = call(rpc, &request).await;
                }
                match answer {
                    // Stored with the answer: the next reaction starts from it.
                    Ok(updates) => {
                        let changes = self.reactions_in(updates)?;
                        return Ok(Outcome::Confirmed(Receipt {
                            changes,
                            ..Receipt::default()
                        }));
                    }
                    // Not every emoji is one, and a group can allow fewer.
                    Err(err) if err.is("REACTION_INVALID") => {
                        return Ok(Outcome::Rejected(
                            "Telegram doesn't allow this emoji as a reaction here.".into(),
                        ));
                    }
                    Err(err) => Err(err),
                }
            }
            Command::MarkRead { position, .. } => {
                let max_id = i32::try_from(*position).unwrap_or(i32::MAX);
                match channel {
                    Some(channel) => {
                        let request = tl::functions::channels::ReadHistory { channel, max_id };
                        call(rpc, &request).await.map(drop)
                    }
                    None => {
                        let request = tl::functions::messages::ReadHistory { peer, max_id };
                        call(rpc, &request).await.map(drop)
                    }
                }
            }
        };
        match done {
            Ok(()) => Ok(Outcome::Confirmed(Receipt::default())),
            Err(err) if err.is("MESSAGE_NOT_MODIFIED") => {
                Ok(Outcome::Confirmed(Receipt::default()))
            }
            Err(err) if err.is("MESSAGE_EDIT_TIME_EXPIRED") => Ok(Outcome::Rejected(
                "Telegram messages can only be edited for 48 hours".into(),
            )),
            Err(err) => failed(err),
        }
    }

    fn reactions_in(&self, updates: tl::enums::Updates) -> Result<Vec<Change>> {
        use tl::enums::{Update, Updates};
        let updates = match updates {
            Updates::Updates(updates) => updates.updates,
            Updates::Combined(updates) => updates.updates,
            Updates::UpdateShort(short) => vec![short.update],
            _ => Vec::new(),
        };
        let mut converter = Converter::new(self.self_id()?, &self.peers);
        for update in updates {
            if matches!(
                update,
                Update::MessageReactions(_)
                    | Update::EditMessage(_)
                    | Update::EditChannelMessage(_)
            ) {
                converter.update(update);
            }
        }
        Ok(converter.batch.changes)
    }

    async fn send_message(
        &self,
        prepared: &Prepared,
        peer: tl::enums::InputPeer,
    ) -> Result<Outcome> {
        let Command::Send {
            conversation,
            content,
            reply_to,
            thread,
        } = &prepared.command
        else {
            anyhow::bail!("not a message");
        };
        let Identity { random_id, after } = serde_json::from_slice(&prepared.identity)?;
        let topic: Option<i32> = thread.as_deref().map(str::parse).transpose()?;
        // A message goes into a topic by answering its first message.
        let answered = reply_to.as_ref().map(message_id).transpose()?.or(topic);
        let reply_to = answered.map(|reply_to_msg_id| {
            tl::types::InputReplyToMessage {
                reply_to_msg_id,
                top_msg_id: topic,
                reply_to_peer_id: None,
                quote_text: None,
                quote_entities: None,
                quote_offset: None,
                monoforum_peer_id: None,
                todo_item_id: None,
                poll_option: None,
                quote_rich: None,
            }
            .into()
        });
        if let Some(original) = content.original() {
            return self.forward(prepared, peer, content, original, topic).await;
        }
        if let Some(media) = content.media.first() {
            return self
                .send_file(prepared, peer, content, media, reply_to)
                .await;
        }
        let request = tl::functions::messages::SendMessage {
            no_webpage: false,
            silent: false,
            background: false,
            // It may be one from another device that Meron never showed.
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer: peer.clone(),
            reply_to,
            message: content.text.clone(),
            random_id,
            reply_markup: None,
            entities: Some(entities(content, &self.peers)),
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
            suggested_post: None,
            rich_message: None,
        };
        match call(&*self.rpc, &request).await {
            Ok(updates) => match sent_id(updates, random_id, conversation) {
                Some((id, date, ttl)) => {
                    let receipt = receipt(conversation, id, date, ttl);
                    Ok(Outcome::Confirmed(receipt))
                }
                None => {
                    self.find_sent(conversation, peer, content, None, after)
                        .await
                }
            },
            // An earlier try arrived.
            Err(err) if err.is("RANDOM_ID_DUPLICATE") => {
                self.find_sent(conversation, peer, content, None, after)
                    .await
            }
            Err(err) => failed(err),
        }
    }

    async fn forward(
        &self,
        prepared: &Prepared,
        peer: tl::enums::InputPeer,
        content: &Content,
        original: &Original,
        topic: Option<i32>,
    ) -> Result<Outcome> {
        let conversation = prepared.command.conversation();
        let Identity { random_id, after } = serde_json::from_slice(&prepared.identity)?;
        let size = content.media.first().map(|media| media.size);
        let Some(from_peer) = self.peers.input_peer(&original.conversation) else {
            return Ok(Outcome::Rejected("PEER_ID_INVALID".into()));
        };
        let request = tl::functions::messages::ForwardMessages {
            silent: false,
            background: false,
            with_my_score: false,
            drop_author: false,
            drop_media_captions: false,
            noforwards: false,
            allow_paid_floodskip: false,
            from_ephemeral: false,
            from_peer,
            id: vec![message_id(&original.message)?],
            random_id: vec![random_id],
            to_peer: peer.clone(),
            top_msg_id: topic,
            reply_to: None,
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            video_timestamp: None,
            allow_paid_stars: None,
            suggested_post: None,
        };
        match call(&*self.rpc, &request).await {
            Ok(updates) => match sent_id(updates.clone(), random_id, conversation) {
                Some((id, date, ttl)) => {
                    let mut receipt = receipt(conversation, id, date, ttl);
                    // Who said it first, and where its files are now.
                    receipt.changes = self.sent_file(new_messages(updates), id)?;
                    Ok(Outcome::Confirmed(receipt))
                }
                None => {
                    self.find_sent(conversation, peer, content, size, after)
                        .await
                }
            },
            Err(err) if err.is("RANDOM_ID_DUPLICATE") => {
                self.find_sent(conversation, peer, content, size, after)
                    .await
            }
            Err(err) if err.is("CHAT_FORWARDS_RESTRICTED") => Ok(Outcome::Rejected(
                "The chat it is from doesn't let its messages be forwarded.".into(),
            )),
            Err(err) => failed(err),
        }
    }

    async fn send_file(
        &self,
        prepared: &Prepared,
        peer: tl::enums::InputPeer,
        content: &Content,
        media: &Media,
        reply_to: Option<tl::enums::InputReplyTo>,
    ) -> Result<Outcome> {
        let conversation = prepared.command.conversation();
        let Identity { random_id, after } = serde_json::from_slice(&prepared.identity)?;
        let file = self.store.outgoing_file(media);
        // Also a photo sent as such: Telegram would see where it was taken.
        let file = match file.and_then(|path| Cleaned::open(&path)) {
            Ok(file) => file,
            Err(err) => return Ok(Outcome::Rejected(format!("{err:#}"))),
        };
        let size = file.len() as i64;
        let file = match self.upload_file(file, &media.name).await {
            Ok(file) => file,
            Err(err) => {
                return match err.downcast::<InvocationError>() {
                    Ok(err) => failed(err),
                    Err(err) => Err(err),
                };
            }
        };
        let mut as_photo = files::is_photo(media);
        loop {
            let request = tl::functions::messages::SendMedia {
                silent: false,
                background: false,
                clear_draft: false,
                noforwards: false,
                update_stickersets_order: false,
                invert_media: false,
                allow_paid_floodskip: false,
                peer: peer.clone(),
                reply_to: reply_to.clone(),
                media: files::input_media(media, file.clone(), as_photo),
                message: content.text.clone(),
                random_id,
                reply_markup: None,
                entities: Some(entities(content, &self.peers)),
                schedule_date: None,
                schedule_repeat_period: None,
                send_as: None,
                quick_reply_shortcut: None,
                effect: None,
                allow_paid_stars: None,
                suggested_post: None,
            };
            return match call(&*self.rpc, &request).await {
                Ok(updates) => match sent_id(updates.clone(), random_id, conversation) {
                    Some((id, date, ttl)) => {
                        let mut receipt = receipt(conversation, id, date, ttl);
                        receipt.changes = self.sent_file(new_messages(updates), id)?;
                        Ok(Outcome::Confirmed(receipt))
                    }
                    None => {
                        self.find_sent(conversation, peer, content, Some(size), after)
                            .await
                    }
                },
                Err(err) if err.is("RANDOM_ID_DUPLICATE") => {
                    self.find_sent(conversation, peer, content, Some(size), after)
                        .await
                }
                // Too long and thin, say. As a file it can be anything.
                Err(err) if as_photo && (err.is("PHOTO_*") || err.is("IMAGE_*")) => {
                    as_photo = false;
                    continue;
                }
                Err(err) => failed(err),
            };
        }
    }

    /// What Telegram made of a file: until syncing brings the message, nothing
    /// else says how to get it again.
    fn sent_file(&self, messages: Vec<tl::enums::Message>, id: i32) -> Result<Vec<Change>> {
        let mut converter = Converter::new(self.self_id()?, &self.peers);
        for message in messages {
            if message.id() == id {
                converter.message(message, true);
            }
        }
        Ok(converter.batch.changes)
    }

    /// Telegram has the message and won't say which it is: look for it. It is
    /// the first of ours with that text since before the first try. Should
    /// that be the same words from another device, then syncing brings ours,
    /// and there are two as there should be.
    ///
    /// Two files are not the same because their captions are. One is ours if it
    /// has the `size` that was handed over, or is the only one; Telegram makes
    /// photos and some videos anew.
    async fn find_sent(
        &self,
        conversation: &str,
        peer: tl::enums::InputPeer,
        content: &Content,
        size: Option<i64>,
        after: i64,
    ) -> Result<Outcome> {
        use tl::enums::messages::Messages;
        let mut request = tl::functions::messages::GetHistory {
            peer,
            offset_id: 0,
            offset_date: 0,
            add_offset: 0,
            limit: 100,
            max_id: 0,
            min_id: 0,
            hash: 0,
        };
        let mut found = Vec::new();
        for _ in 0..FIND_PAGES {
            let messages = match fetch(&*self.rpc, &request).await? {
                Messages::Messages(m) => m.messages,
                Messages::Slice(m) => m.messages,
                Messages::ChannelMessages(m) => m.messages,
                Messages::NotModified(_) => Vec::new(),
            };
            let Some(oldest) = messages.iter().map(|message| message.id()).min() else {
                break;
            };
            let matching = messages
                .into_iter()
                .filter_map(|message| match message {
                    tl::enums::Message::Message(message) if message.out => Some(message),
                    _ => None,
                })
                .filter(|message| {
                    // Telegram cuts off spaces at the ends.
                    message.message.trim() == content.text.trim()
                        && i64::from(message.id) > after
                        && has_file(message) == size.is_some()
                });
            found.extend(matching);
            if i64::from(oldest) <= after {
                break;
            }
            request.offset_id = oldest;
        }
        if size.is_some() && found.len() > 1 {
            found.retain(|message| file_size(message) == size);
            if found.len() != 1 {
                // Syncing brings them all. Trying again would end here again, and
                // hold up all that is to follow.
                return Ok(Outcome::Rejected(
                    "Telegram got a file like this. See if it is in the chat before sending it \
                     again"
                        .into(),
                ));
            }
        }
        Ok(match found.into_iter().min_by_key(|message| message.id) {
            Some(message) => {
                let mut receipt =
                    receipt(conversation, message.id, message.date, message.ttl_period);
                if !content.media.is_empty() || content.original().is_some() {
                    let id = message.id;
                    receipt.changes = self.sent_file(vec![message.into()], id)?;
                }
                Outcome::Confirmed(receipt)
            }
            // Deleted since, most likely. That is for the user to look into.
            None => Outcome::Rejected(
                "Telegram already got this message once, but it isn't in the chat".into(),
            ),
        })
    }
}

fn has_file(message: &tl::types::Message) -> bool {
    use tl::enums::MessageMedia;
    matches!(
        message.media,
        Some(MessageMedia::Photo(_) | MessageMedia::Document(_))
    )
}

fn file_size(message: &tl::types::Message) -> Option<i64> {
    use tl::enums::{Document, MessageMedia};
    match &message.media {
        Some(MessageMedia::Document(media)) => match &media.document {
            Some(Document::Document(document)) => Some(document.size),
            _ => None,
        },
        _ => None,
    }
}

fn new_messages(updates: tl::enums::Updates) -> Vec<tl::enums::Message> {
    use tl::enums::{Update, Updates};
    let updates = match updates {
        Updates::Updates(updates) => updates.updates,
        Updates::Combined(updates) => updates.updates,
        _ => Vec::new(),
    };
    updates
        .into_iter()
        .filter_map(|update| match update {
            Update::NewMessage(update) => Some(update.message),
            Update::NewChannelMessage(update) => Some(update.message),
            _ => None,
        })
        .collect()
}

fn receipt(conversation: &str, id: i32, date: i32, ttl: Option<i32>) -> Receipt {
    let millis = |seconds: i32| i64::from(seconds) * 1000;
    Receipt {
        refs: vec![message_ref(conversation, id)],
        position: Some(id.into()),
        date: Some(millis(date)),
        expires_at: ttl.map(|ttl| millis(date) + millis(ttl)),
        ..Receipt::default()
    }
}

/// The id, date and lifetime Telegram gave the message, from its answer.
fn sent_id(
    updates: tl::enums::Updates,
    random_id: i64,
    conversation: &str,
) -> Option<(i32, i32, Option<i32>)> {
    use tl::enums::{Message, Update, Updates};
    let (updates, date) = match updates {
        Updates::UpdateShortSentMessage(sent) => {
            return Some((sent.id, sent.date, sent.ttl_period));
        }
        Updates::Updates(updates) => (updates.updates, updates.date),
        Updates::Combined(updates) => (updates.updates, updates.date),
        _ => return None,
    };
    let id = updates.iter().find_map(|update| match update {
        Update::MessageId(update) if update.random_id == random_id => Some(update.id),
        _ => None,
    })?;
    let message = updates.iter().find_map(|update| match update {
        Update::NewMessage(tl::types::UpdateNewMessage { message, .. })
        | Update::NewChannelMessage(tl::types::UpdateNewChannelMessage { message, .. }) => {
            match message {
                Message::Message(message)
                    if message.id == id && peer_key(&message.peer_id) == conversation =>
                {
                    Some(message)
                }
                _ => None,
            }
        }
        _ => None,
    });
    Some(match message {
        Some(message) => (id, message.date, message.ttl_period),
        None => (id, date, None),
    })
}
