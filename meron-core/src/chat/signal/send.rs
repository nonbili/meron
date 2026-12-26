//! Carrying out what the user asked for.
//!
//! The time a message is sent is its name, so a repeat with the same time is
//! recognized by everyone who already has it. This device is told nothing
//! about what it sent; the confirmation brings those changes itself.

use anyhow::{Context, Result, bail};
use libsignal_service::content::{
    ContentBody, DataMessage, EditMessage, GroupContextV2, Reaction, ReceiptMessage, SyncMessage,
    sync_message,
};
use libsignal_service::proto::addressable_message::Author;
use libsignal_service::proto::conversation_identifier::Identifier;
use libsignal_service::proto::data_message::{Delete, Quote};
use libsignal_service::proto::{AddressableMessage, ConversationIdentifier, receipt_message};
use libsignal_service::protocol::Aci;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::Shared;
use super::account::{
    self, ACCEPTED, ASKED, Account, BLOCKED, BY_NUMBER, DELIVERED, Group, SENT, Timer,
};
use super::convert::{edited, message_ref, parse_ref, taken_up, to_signal};
use super::files;
use super::keys::{Identity, Keys, unhex};
use super::network::{Link, SendError, Unlinked};
use crate::chat::adapter::{Delivery, Outcome, Prepared, Receipt};
use crate::chat::model::*;
use crate::chat::runtime::now_ms;
use crate::chat::store::{ChatStore, PrivateWrite};
use crate::log::Level;

/// Longer texts travel as an attachment, which Meron can't send yet.
const LONGEST_TEXT: usize = 2048;
/// Tries after which a group message has arrived if it reached anybody: one
/// member's trouble must not hold up the conversation for good.
const GROUP_TRIES: u32 = 5;
/// How many messages that told somebody whose phone number they wrote to are
/// remembered. Any of them arriving will do.
const PROOFS: usize = 100;
/// What to wait when the server doesn't say.
const WAIT: i64 = 5_000;
/// How long after a message Signal's own apps still offer to edit it, or delete
/// it for everyone. A day later they ignore both.
pub(super) const CHANGE_FOR: i64 = 24 * 60 * 60 * 1000;
/// The first format with reactions.
const REACTIONS: u32 = 4;

/// Whether it is too late to change a message sent then.
fn is_old(sent: u64) -> bool {
    now_ms() - sent as i64 >= CHANGE_FOR
}

/// How a try went, once nothing is left to doubt.
enum Posted {
    Sent,
    Again(i64),
    Refused(String),
}

impl Shared {
    /// The first of `count` moments that no message was or will be sent at.
    pub(super) fn timestamps(&self, count: u64) -> u64 {
        let mut last = self.last_sent.lock().unwrap_or_else(|err| err.into_inner());
        let first = (now_ms() as u64).max(*last + 1);
        *last = first + count - 1;
        first
    }

    pub(super) fn prepare(&self, txn: &str, command: Command) -> Result<Prepared> {
        let mut count = 1;
        match &command {
            Command::Send { content, .. } | Command::Edit { content, .. } => {
                content.media.iter().try_for_each(files::check)?;
                if content.text.trim().is_empty() && content.media.is_empty() {
                    bail!("There is nothing to send.");
                }
                if to_signal(content).0.len() > LONGEST_TEXT {
                    bail!("The message is too long for Signal.");
                }
            }
            Command::Delete {
                targets,
                for_everyone,
                ..
            } => {
                let me = self.account()?.me();
                let ours = |target| parse_ref(target).is_some_and(|(author, _)| author == me);
                if *for_everyone && !targets.iter().all(ours) {
                    bail!("Only your own messages can be deleted for everyone.");
                }
                count = targets.len().max(1) as u64;
            }
            Command::React { .. } | Command::MarkRead { .. } => {}
        }
        Ok(Prepared {
            txn: txn.into(),
            command,
            delivery: Delivery::Deduplicated,
            identity: self.timestamps(count).to_be_bytes().to_vec(),
        })
    }

    pub(super) async fn execute(&self, prepared: Prepared) -> Result<Outcome> {
        let Ok(link) = self.link() else {
            // Waiting can't help any more, and would hold up all behind it.
            if self.unlinked.load(Ordering::Relaxed) {
                return Ok(Outcome::Rejected(Unlinked.to_string()));
            }
            return Ok(Outcome::RetryAfter(WAIT));
        };
        let sent = u64::from_be_bytes(prepared.identity.as_slice().try_into()?);
        let _turn = self.store.private_turn.clone().lock_owned().await;
        let account = self.account()?;
        let me = account.me();
        let keys = Keys::direct(self.store.clone(), Identity::Aci, Some(account.own_aci()?));
        let txn = &prepared.txn;
        let mut receipt = Receipt::default();
        let posted = match &prepared.command {
            Command::Send {
                conversation,
                content,
                reply_to,
                ..
            } => {
                if !self.knows_members(conversation)? {
                    return Ok(Outcome::RetryAfter(WAIT));
                }
                let Some(content) = self.with_uploaded(txn, content)? else {
                    return Ok(Outcome::RetryAfter(WAIT));
                };
                let body = self.data_message(&account, conversation, sent)?;
                let body = self.with_words(body, &content, reply_to.as_ref())?;
                let newest = self.store.newest_position(conversation)?;
                receipt.refs = vec![message_ref(&me, sent)];
                receipt.date = Some(sent as i64);
                receipt.position = Some(newest.map_or(0, |newest| newest + 1).max(sent as i64));
                receipt.expires_at = Timer::load(&self.store, conversation)?
                    .millis()
                    .map(|ms| now_ms() + ms);
                if !content.media.is_empty() {
                    // Says where the files are, to name them in an edit or
                    // when somebody asks for the message again.
                    receipt.changes = vec![Change::MessageUpdated(RemoteMessage {
                        refs: receipt.refs.clone(),
                        sender: Some(me.clone()),
                        outgoing: true,
                        reply_to: reply_to.clone(),
                        ..RemoteMessage::new(
                            conversation.clone(),
                            receipt.position.unwrap_or_default(),
                            sent as i64,
                            content,
                        )
                    })];
                }
                self.post(&link, &keys, txn, conversation, body.into(), sent)
                    .await?
            }
            Command::Edit {
                conversation,
                target,
                content,
            } => {
                // Its files are part of it still.
                let old = self.store.find_message(target)?;
                let content = Content {
                    media: old.map(|old| old.content.media).unwrap_or_default(),
                    ..content.clone()
                };
                let (_, target) = parse_ref(target).context("not a Signal message")?;
                // Nobody would say so: others just ignore a late one.
                if *conversation != me && is_old(target) {
                    let reason = "Signal messages can only be edited for 24 hours";
                    return Ok(Outcome::Rejected(reason.into()));
                }
                // It says all of the message again, and where its files are,
                // which is not for somebody who joined the group since.
                let only: Option<BTreeSet<String>> =
                    account::load(&self.store, SENT, &target.to_string())?;
                if only.is_none() && conversation.starts_with("group:") {
                    let reason = "Meron doesn't know who got this message. Edit it on your phone";
                    return Ok(Outcome::Rejected(reason.into()));
                }
                let body = self.data_message(&account, conversation, sent)?;
                let body = EditMessage {
                    target_sent_timestamp: Some(target),
                    data_message: Some(self.with_words(body, &content, None)?),
                };
                receipt.changes = edited(&me, target, sent, content).into();
                self.post_to(&link, &keys, txn, conversation, body.into(), sent, only)
                    .await?
            }
            Command::React {
                conversation,
                target,
                key,
                added,
            } => {
                let (author, target_sent) = parse_ref(target).context("not a Signal message")?;
                let author = Aci::parse_from_service_id_string(author).context("no author")?;
                let mut body = self.data_message(&account, conversation, sent)?;
                body.required_protocol_version = Some(REACTIONS);
                body.reaction = Some(Reaction {
                    emoji: Some(key.clone()),
                    remove: Some(!added),
                    target_author_aci: Some(author.service_id_string()),
                    target_author_aci_binary: Some(author.service_id_binary()),
                    target_sent_timestamp: Some(target_sent),
                });
                receipt.changes = vec![Change::ReactionSet {
                    target: target.clone(),
                    actor: me.clone(),
                    key: added.then(|| key.clone()),
                }];
                self.post(&link, &keys, txn, conversation, body.into(), sent)
                    .await?
            }
            Command::Delete {
                conversation,
                targets,
                for_everyone: true,
            } => {
                let too_old = |target| parse_ref(target).is_some_and(|(_, sent)| is_old(sent));
                if *conversation != me && targets.iter().any(too_old) {
                    let reason = "Signal messages can only be deleted for everyone for 24 hours";
                    return Ok(Outcome::Rejected(reason.into()));
                }
                let mut posted = Posted::Sent;
                for (index, target) in targets.iter().enumerate() {
                    let (_, target) = parse_ref(target).context("not a Signal message")?;
                    let sent = sent + index as u64;
                    let mut body = self.data_message(&account, conversation, sent)?;
                    body.delete = Some(Delete {
                        target_sent_timestamp: Some(target),
                    });
                    posted = self
                        .post(&link, &keys, txn, conversation, body.into(), sent)
                        .await?;
                    if !matches!(posted, Posted::Sent) {
                        break;
                    }
                }
                posted
            }
            Command::Delete {
                conversation,
                targets,
                for_everyone: false,
            } => {
                let body = delete_for_me(conversation, targets)?;
                self.post(&link, &keys, txn, &me, body.into(), sent).await?
            }
            Command::MarkRead {
                conversation,
                position,
            } => {
                self.mark_read(&link, &keys, &account, txn, conversation, *position, sent)
                    .await?
            }
        };
        // Said again until something received settles it: this receipt may
        // not be kept. The same notice twice is one.
        receipt
            .changes
            .extend(identity_notices(&self.store, &keys, now_ms())?.0);
        // See `post_to`.
        if matches!(posted, Posted::Sent)
            && let Command::Send { conversation, .. }
            | Command::Edit { conversation, .. }
            | Command::React { conversation, .. } = &prepared.command
        {
            receipt.changes.extend(taken_up(&self.store, conversation)?);
        }
        Ok(match posted {
            Posted::Sent => Outcome::Confirmed(receipt),
            Posted::Again(wait) => Outcome::RetryAfter(wait),
            Posted::Refused(reason) => Outcome::Rejected(reason),
        })
    }

    /// Whether it is known who is in a group now. That is on the way otherwise:
    /// a job for it comes with the first mention of a group, and with linking.
    pub(super) fn knows_members(&self, conversation: &str) -> Result<bool> {
        Ok(!conversation.starts_with("group:")
            || Group::load(&self.store, conversation)?.is_some()
                && self.is_looked_up(conversation)?)
    }

    /// Whether the server has said what it knows of a group, if it is one.
    pub(super) fn is_looked_up(&self, conversation: &str) -> Result<bool> {
        Ok(!conversation.starts_with("group:")
            || self.store.private(ASKED, conversation)?.is_some())
    }

    /// Send to everyone in a conversation who doesn't have it yet.
    async fn post(
        &self,
        link: &Arc<dyn Link>,
        keys: &Keys,
        txn: &str,
        conversation: &str,
        body: ContentBody,
        sent: u64,
    ) -> Result<Posted> {
        self.post_to(link, keys, txn, conversation, body, sent, None)
            .await
    }

    /// Send to those of a group who are in `only`, if that is known.
    #[allow(clippy::too_many_arguments)]
    async fn post_to(
        &self,
        link: &Arc<dyn Link>,
        keys: &Keys,
        txn: &str,
        conversation: &str,
        body: ContentBody,
        sent: u64,
        only: Option<BTreeSet<String>>,
    ) -> Result<Posted> {
        if !self.knows_members(conversation)? {
            return Ok(Posted::Again(WAIT));
        }
        let group = Group::load(&self.store, conversation)?;
        let me = self.account()?.me();
        let is_group = group.is_some();
        let everyone = match group {
            Some(group) if !group.has(&me) => {
                return Ok(Posted::Refused("You are no longer in this group.".into()));
            }
            Some(group) if group.ended => {
                return Ok(Posted::Refused("This group has ended.".into()));
            }
            Some(group) if says_something(&body) && !group.may_write(&me) => {
                return Ok(Posted::Refused(
                    "Only admins may write in this group.".into(),
                ));
            }
            Some(group) => group.members.into_iter().filter(|id| *id != me).collect(),
            None => vec![conversation.to_string()],
        };
        let record = format!("{txn}:{sent}");
        let (tries, mut reached): (u32, BTreeSet<String>) =
            account::load(&self.store, DELIVERED, &record)?.unwrap_or_default();
        let left: Vec<String> = everyone
            .into_iter()
            .filter(|id| !reached.contains(id))
            .filter(|id| !is_group || only.as_ref().is_none_or(|only| only.contains(id)))
            .collect();
        let mut to = left
            .iter()
            .map(|id| self.recipient(id))
            .collect::<Result<Vec<_>>>()?;
        if !is_group {
            // This is the answer.
            for (id, to) in left.iter().zip(&mut to) {
                to.prove_number = self.may_prove(id)?;
            }
        }
        let is_message = matches!(body, ContentBody::DataMessage(_));
        let proved: Vec<bool> = to.iter().map(|to| to.prove_number).collect();
        let results = link.send(keys.clone(), to, body, sent, is_group).await?;
        let mut told = Vec::new();
        for ((id, proved), result) in left.iter().zip(proved).zip(&results) {
            if proved && result.is_ok() {
                let mut times: Vec<u64> =
                    account::load(&self.store, BY_NUMBER, id)?.unwrap_or_default();
                times.push(sent);
                let old = times.len().saturating_sub(PROOFS);
                times.drain(..old);
                told.push(account::write(BY_NUMBER, id, Some(&times))?);
            }
        }
        self.store.write_private(&told)?;
        let mut wait = None;
        let mut refused = None;
        for (id, result) in left.iter().zip(results) {
            match result {
                Ok(()) => {
                    reached.insert(id.clone());
                }
                Err(SendError::Gone) if is_group => {
                    reached.insert(id.clone());
                }
                Err(SendError::Gone) => {
                    refused = Some("They are no longer on Signal.".to_string());
                }
                Err(SendError::Refused(reason)) => refused = Some(reason),
                Err(SendError::Again(after)) => wait = wait.max(Some(after.unwrap_or(WAIT))),
            }
        }
        let enough = is_group && tries + 1 >= GROUP_TRIES && !reached.is_empty();
        if let Some(wait) = wait
            && !enough
        {
            self.store.write_private(&[account::write(
                DELIVERED,
                &record,
                Some(&(tries + 1, &reached)),
            )?])?;
            return Ok(Posted::Again(wait));
        }
        let mut writes = vec![account::write::<()>(DELIVERED, &record, None)?];
        if let Some(reason) = refused {
            self.store.write_private(&writes)?;
            return Ok(Posted::Refused(reason));
        }
        if is_message {
            writes.push(account::write(SENT, &sent.to_string(), Some(&reached))?);
        }
        // Whoever writes to somebody has taken up the conversation.
        writes.push(PrivateWrite {
            space: ACCEPTED.into(),
            key: conversation.into(),
            value: Some(Vec::new()),
        });
        self.store.write_private(&writes)?;
        Ok(Posted::Sent)
    }

    /// What every message to a conversation carries.
    pub(super) fn data_message(
        &self,
        account: &Account,
        conversation: &str,
        sent: u64,
    ) -> Result<DataMessage> {
        let timer = Timer::load(&self.store, conversation)?;
        let group = Group::load(&self.store, conversation)?;
        Ok(DataMessage {
            timestamp: Some(sent),
            profile_key: Some(account.profile_key.to_vec()),
            expire_timer: (timer.seconds > 0).then_some(timer.seconds),
            expire_timer_version: group.is_none().then_some(timer.version.max(1)),
            group_v2: group.map(|group| GroupContextV2 {
                master_key: Some(group.master_key),
                revision: Some(group.revision),
                group_change: None,
            }),
            required_protocol_version: Some(0),
            ..DataMessage::default()
        })
    }

    pub(super) fn with_words(
        &self,
        mut message: DataMessage,
        content: &Content,
        reply_to: Option<&RemoteRef>,
    ) -> Result<DataMessage> {
        let (text, ranges) = to_signal(content);
        message.attachments = files::pointers(content);
        message.body = (!text.is_empty() || message.attachments.is_empty()).then_some(text);
        message.body_ranges = ranges;
        if let Some(target) = reply_to
            && let Some((author, id)) = parse_ref(target)
            && let Some(author) = Aci::parse_from_service_id_string(author)
        {
            // For those who don't have the message.
            let quoted = self.store.find_message(target)?;
            message.quote = Some(Quote {
                id: Some(id),
                author_aci: Some(author.service_id_string()),
                author_aci_binary: Some(author.service_id_binary()),
                text: Some(quoted.map(|found| found.content.text).unwrap_or_default()),
                ..Quote::default()
            });
        }
        Ok(message)
    }

    #[allow(clippy::too_many_arguments)]
    async fn mark_read(
        &self,
        link: &Arc<dyn Link>,
        keys: &Keys,
        account: &Account,
        txn: &str,
        conversation: &str,
        position: i64,
        sent: u64,
    ) -> Result<Posted> {
        let unread = self.store.refs_until(conversation, position, true)?;
        let mut by_author: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
        for (author, sent) in unread.iter().filter_map(parse_ref) {
            by_author.entry(author).or_default().push(sent);
        }
        if by_author.is_empty() {
            return Ok(Posted::Sent);
        }
        let mut read = Vec::new();
        for (author, times) in &by_author {
            let Some(author) = Aci::parse_from_service_id_string(author) else {
                continue;
            };
            read.extend(times.iter().map(|time| sync_message::Read {
                sender_aci: Some(author.service_id_string()),
                sender_aci_binary: Some(author.service_id_binary()),
                timestamp: Some(*time),
            }));
        }
        let ours = SyncMessage {
            read,
            ..SyncMessage::with_padding(&mut rand_09::rng())
        };
        let posted = self
            .post(link, keys, txn, &account.me(), ours.into(), sent)
            .await?;
        // A stranger isn't told until the user has answered them.
        let accepted = self.store.private(ACCEPTED, conversation)?.is_some();
        if !matches!(posted, Posted::Sent) || !account.read_receipts || !accepted {
            return Ok(posted);
        }
        for (author, times) in by_author {
            if self.store.private(BLOCKED, author)?.is_some() {
                continue;
            }
            let receipt = ReceiptMessage {
                r#type: Some(receipt_message::Type::Read as i32),
                timestamp: times,
            };
            let to = vec![self.recipient(author)?];
            let result = link
                .send(keys.clone(), to, receipt.into(), sent, false)
                .await;
            // The mark itself is made. Not worth holding up messages for.
            if let Err(err) = result {
                crate::mlog!(Level::Warn, "chat", "signal: a read receipt: {err:#}");
            }
        }
        Ok(posted)
    }
}

/// Whether it is more than a reaction to a message, or taking one back.
fn says_something(body: &ContentBody) -> bool {
    match body {
        ContentBody::DataMessage(message) => message.reaction.is_none() && message.delete.is_none(),
        ContentBody::EditMessage(_) => true,
        _ => false,
    }
}

fn delete_for_me(conversation: &str, targets: &[RemoteRef]) -> Result<SyncMessage> {
    use sync_message::DeleteForMe;
    use sync_message::delete_for_me::MessageDeletes;
    let binary = |id: &str| Some(Aci::parse_from_service_id_string(id)?.service_id_binary());
    let identifier = match conversation.strip_prefix("group:") {
        Some(id) => Identifier::ThreadGroupId(unhex(id).context("not a group id")?),
        None => Identifier::ThreadServiceIdBinary(binary(conversation).context("not a person")?),
    };
    let messages = targets.iter().filter_map(|target| {
        let (author, sent) = parse_ref(target)?;
        Some(AddressableMessage {
            author: Some(Author::AuthorServiceIdBinary(binary(author)?)),
            sent_timestamp: Some(sent),
        })
    });
    Ok(DeleteForMe {
        message_deletes: vec![MessageDeletes {
            conversation: Some(ConversationIdentifier {
                identifier: Some(identifier),
            }),
            messages: messages.collect(),
        }],
        ..DeleteForMe::default()
    }
    .into())
}

/// Say in a conversation that the other side has new keys: a new phone, or
/// somebody in between. Not placed later than `latest`. With what to store
/// along with it.
pub(super) fn identity_notices(
    store: &ChatStore,
    keys: &Keys,
    latest: i64,
) -> Result<(Vec<Change>, Vec<PrivateWrite>)> {
    let (changed, told) = keys.changed()?;
    let mut people = Vec::new();
    for (id, at) in changed {
        // Only where there is a conversation to say it in.
        if Aci::parse_from_service_id_string(&id).is_some()
            && store.private(BLOCKED, &id)?.is_none()
            && store.newest_position(&id)?.is_some()
        {
            people.push((id, at));
        }
    }
    let notices = people
        .into_iter()
        .map(|(id, at)| {
            let shown = at.min(latest);
            let notice = Notice {
                kind: "identity_changed".into(),
                actors: vec![id.clone()],
                detail: String::new(),
            };
            Change::Message(RemoteMessage {
                // Not theirs to have written, so nothing counts it as unread.
                outgoing: true,
                refs: vec![RemoteRef::new("", format!("{id}:identity:{at}"))],
                ..RemoteMessage::new(
                    id,
                    shown,
                    shown,
                    Content {
                        notice: Some(notice),
                        ..Content::default()
                    },
                )
            })
        })
        .collect();
    Ok((notices, told))
}
