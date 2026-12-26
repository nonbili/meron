//! The update loop.
//!
//! Telegram numbers updates in several sequences: one for the account and one
//! per channel. grammers' [`MessageBoxes`] knows how to put them in order and
//! when a number is missing. Its own receiver isn't used, because it moves on
//! without saying so in the cases that lose messages. Here:
//!
//! - Updates and the position after them are stored in one transaction, and
//!   nothing further is received until that is done.
//! - When Telegram answers that too much was missed to list, or says a channel
//!   moved far ahead, that is recorded as gaps in the same transaction that
//!   moves on. The chat list then says where they end.
//! - grammers drops updates once the queue is full. Only this loop empties the
//!   queue, so a drop always leaves it full for the loop to see, and it then
//!   starts over from the stored position.

use anyhow::{Context, Result, bail};
use grammers_mtsender::InvocationError;
use grammers_session::types::{ChannelState, UpdatesState};
use grammers_session::updates::{MessageBoxes, PrematureEndReason, UpdateAndPeers, UpdatesLike};
use grammers_tl_types as tl;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::MutexGuard;
use std::time::Duration;
use tl::enums::Update;
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout_at};

use super::convert::{Converter, channel_key, peer_key, user_key};
use super::history::DIALOGS_JOB;
use super::rpc::{call, fetch, is_server_trouble};
use super::{TelegramAdapter, send};
use crate::chat::adapter::{ChangeBatch, RecoveryJob, Sink};
use crate::chat::model::Change;
use crate::chat::store::PrivateWrite;

/// Where a channel stood when the chat list was read, for channels the
/// checkpoint doesn't cover yet.
pub(super) const CHANNELS: &str = "channels";

const CHANNEL_DIFFERENCE_LIMIT: i32 = 100;
/// How long to leave a channel alone when Telegram has trouble with it.
const CHANNEL_REST: Duration = Duration::from_secs(60);

/// Grows when more is kept of each chat than before, to read the chat list
/// again: quiet chats don't come with updates. 1 brought
/// [`Capabilities::edit_always`].
///
/// [`Capabilities::edit_always`]: crate::chat::model::Capabilities::edit_always
pub(super) const CHATS_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
pub(super) struct Checkpoint {
    /// The [`CHATS_VERSION`] the chat list was last asked for with.
    #[serde(default)]
    chats_version: u32,
    pts: i32,
    qts: i32,
    date: i32,
    seq: i32,
    channels: BTreeMap<i64, i32>,
}

impl Checkpoint {
    fn of(boxes: &MessageBoxes) -> Self {
        let state = boxes.session_state();
        Self {
            chats_version: CHATS_VERSION,
            pts: state.pts,
            qts: state.qts,
            date: state.date,
            seq: state.seq,
            channels: state
                .channels
                .into_iter()
                .map(|channel| (channel.id, channel.pts))
                .collect(),
        }
    }

    fn state(&self) -> UpdatesState {
        UpdatesState {
            pts: self.pts,
            qts: self.qts,
            date: self.date,
            seq: self.seq,
            channels: self
                .channels
                .iter()
                .map(|(id, pts)| ChannelState { id: *id, pts: *pts })
                .collect(),
        }
    }
}

fn dialogs_job() -> RecoveryJob {
    RecoveryJob {
        key: DIALOGS_JOB.into(),
        payload: Vec::new(),
    }
}

impl TelegramAdapter {
    pub(super) async fn receive(&self, checkpoint: Option<Vec<u8>>, sink: Sink) -> Result<()> {
        let self_id = self.self_id()?;
        let mut updates = self.updates.lock().await;
        let mut channel_states = self.channel_states.receiver.lock().await;
        let boxes = match checkpoint {
            Some(saved) => {
                let mut saved: Checkpoint = serde_json::from_slice(&saved)?;
                if saved.chats_version < CHATS_VERSION {
                    saved.chats_version = CHATS_VERSION;
                    let batch = ChangeBatch {
                        jobs: vec![dialogs_job()],
                        ..ChangeBatch::default()
                    };
                    sink.commit(batch.checkpoint(serde_json::to_vec(&saved)?))
                        .await?;
                }
                // All at once: `MessageBoxes` only catches up on what it is
                // loaded with.
                for (id, pts) in self.store.private_all(CHANNELS)? {
                    let pts = pts.try_into().ok().context("a damaged channel position")?;
                    saved
                        .channels
                        .entry(id.parse()?)
                        .or_insert(i32::from_le_bytes(pts));
                }
                MessageBoxes::load(saved.state())
            }
            None => {
                let state = fetch(&*self.rpc, &tl::functions::updates::GetState {}).await?;
                let tl::enums::updates::State::State(state) = state;
                let mut boxes = MessageBoxes::new();
                boxes.set_state(state);
                // From here updates count. What came before is in the chat list.
                let batch = ChangeBatch {
                    jobs: vec![dialogs_job()],
                    ..ChangeBatch::default()
                };
                sink.commit(batch.checkpoint(serde_json::to_vec(&Checkpoint::of(&boxes))?))
                    .await?;
                boxes
            }
        };
        let mut receiver = Receiver {
            adapter: self,
            self_id,
            boxes,
            sink,
        };
        receiver.run(&mut updates, &mut channel_states).await
    }
}

struct Receiver<'a> {
    adapter: &'a TelegramAdapter,
    self_id: i64,
    boxes: MessageBoxes,
    sink: Sink,
}

impl Receiver<'_> {
    async fn run(
        &mut self,
        updates: &mut mpsc::Receiver<UpdatesLike>,
        channel_states: &mut mpsc::UnboundedReceiver<(i64, i32)>,
    ) -> Result<()> {
        loop {
            self.wake_channels();
            // First, as passing one can start a difference.
            let mut deadline = Instant::from(self.boxes.check_deadlines());
            deadline = self.resting().values().fold(deadline, |a, b| a.min(*b));
            if let Some(request) = self.boxes.get_difference() {
                self.difference(request).await?;
                continue;
            }
            if let Some(request) = self.boxes.get_channel_difference() {
                self.channel_difference(request).await?;
                continue;
            }
            tokio::select! {
                update = timeout_at(deadline, updates.recv()) => match update {
                    // Full until this one was taken, so more may have been
                    // dropped. Looking before taking it could miss that.
                    Ok(Some(_)) if updates.len() + 1 >= updates.max_capacity() => {
                        // Everything in the queue will come again.
                        while updates.try_recv().is_ok() {}
                        bail!("updates came faster than they could be stored; starting over");
                    }
                    Ok(Some(update)) => self.live(update).await?,
                    Ok(None) => bail!("the connection to Telegram is gone"),
                    Err(_) => {}
                },
                Some((id, pts)) = channel_states.recv() => {
                    self.boxes.try_set_channel_state(id, pts);
                }
            }
        }
    }

    fn resting(&self) -> MutexGuard<'_, HashMap<i64, Instant>> {
        let resting = self.adapter.resting.lock();
        resting.unwrap_or_else(|err| err.into_inner())
    }

    /// Ask again about channels that have rested.
    fn wake_channels(&mut self) {
        let now = Instant::now();
        let rested: Vec<i64> = self
            .resting()
            .extract_if(|_, until| *until <= now)
            .map(|(id, _)| id)
            .collect();
        for channel_id in rested {
            let update = tl::types::UpdateChannelTooLong {
                channel_id,
                pts: None,
            };
            let update = tl::enums::Updates::from(tl::types::UpdateShort {
                update: update.into(),
                date: 0,
            });
            // Begins a difference, and has nothing to return.
            let _ = self.boxes.process_updates(UpdatesLike::Updates(update));
        }
    }

    /// Leave the channel for now, keeping the position to go on from.
    fn rest_channel(&mut self, id: i64, rest: Duration) {
        self.boxes
            .end_channel_difference(PrematureEndReason::TemporaryServerIssues);
        self.resting().insert(id, Instant::now() + rest);
    }

    async fn live(&mut self, mut updates: UpdatesLike) -> Result<()> {
        let known = self.known_channels();
        let mut batch = ChangeBatch::default();
        if let UpdatesLike::Updates(updates) = &mut updates {
            if self.is_from_a_stranger(updates) {
                // The difference has the same message, and who sent it.
                *updates = tl::enums::Updates::TooLong;
            }
            use tl::enums::Updates;
            let list = match updates {
                Updates::Updates(updates) => updates.updates.as_mut_slice(),
                Updates::Combined(updates) => updates.updates.as_mut_slice(),
                Updates::UpdateShort(short) => std::slice::from_mut(&mut short.update),
                _ => &mut [],
            };
            self.keep_channel_positions(list, &known, &mut batch)?;
        }
        // An error is a gap: the next turn asks for the difference.
        match self.boxes.process_updates(updates) {
            Ok(received) => self.store(received, batch, &known).await,
            Err(_) if batch.jobs.is_empty() => Ok(()),
            Err(_) => self.store(Default::default(), batch, &known).await,
        }
    }

    /// Short updates leave out the people in them.
    fn is_from_a_stranger(&self, updates: &tl::enums::Updates) -> bool {
        use tl::enums::Updates;
        let user = match updates {
            Updates::UpdateShortMessage(message) => message.user_id,
            Updates::UpdateShortChatMessage(message) => message.from_id,
            _ => return false,
        };
        user != self.self_id && self.adapter.peers.hash(&user_key(user)).is_none()
    }

    fn known_channels(&self) -> HashSet<i64> {
        let state = self.boxes.session_state();
        state.channels.iter().map(|channel| channel.id).collect()
    }

    /// `updateChannelTooLong` may name the channel's newest position, and
    /// `MessageBoxes` then starts from there, skipping all it should fetch.
    /// Without the number it goes on from the position it has. For a channel
    /// without one, only the chat list can tell what is new.
    fn keep_channel_positions(
        &self,
        updates: &mut [Update],
        known: &HashSet<i64>,
        batch: &mut ChangeBatch,
    ) -> Result<()> {
        for update in updates {
            if let Update::ChannelTooLong(update) = update {
                if known.contains(&update.channel_id) {
                    update.pts = None;
                } else {
                    self.missing_since_newest(channel_key(update.channel_id), batch)?;
                }
            }
        }
        Ok(())
    }

    /// Record that anything after the newest stored message may be missing.
    fn missing_since_newest(&self, conversation: String, batch: &mut ChangeBatch) -> Result<()> {
        // One without messages gets its gap from the chat list or, if that is
        // sooner, with its first message.
        if let Some(newest) = self.adapter.store.synced_position(&conversation)? {
            batch.changes.push(Change::Gap {
                conversation,
                after: Some(newest),
                before: None,
            });
        }
        batch.jobs = vec![dialogs_job()];
        Ok(())
    }

    async fn difference(&mut self, request: tl::functions::updates::GetDifference) -> Result<()> {
        use tl::enums::updates::Difference;
        let mut difference = fetch(&*self.adapter.rpc, &request).await?;
        let known = self.known_channels();
        let mut batch = ChangeBatch::default();
        match &mut difference {
            Difference::Difference(difference) => {
                self.keep_channel_positions(&mut difference.other_updates, &known, &mut batch)?;
            }
            Difference::Slice(difference) => {
                self.keep_channel_positions(&mut difference.other_updates, &known, &mut batch)?;
            }
            // Too much to list. Channels aren't part of it.
            Difference::TooLong(_) => {
                batch.jobs = vec![dialogs_job()];
                for archived in [false, true] {
                    for conversation in self.adapter.store.conversations(archived)? {
                        if !conversation.remote_id.starts_with('c') {
                            self.missing_since_newest(conversation.remote_id, &mut batch)?;
                        }
                    }
                }
            }
            Difference::Empty(_) => {}
        }
        let received = self.boxes.apply_difference(difference);
        self.store(received, batch, &known).await
    }

    /// Without a hash or a good position the channel can't be asked about. The
    /// chat list brings both.
    async fn look_up_channel(&mut self, id: i64, known: &HashSet<i64>) -> Result<()> {
        self.boxes
            .end_channel_difference(PrematureEndReason::Banned);
        let mut batch = ChangeBatch {
            private: vec![forget_channel(id)],
            ..ChangeBatch::default()
        };
        self.missing_since_newest(channel_key(id), &mut batch)?;
        self.store(Default::default(), batch, known).await
    }

    async fn channel_difference(
        &mut self,
        mut request: tl::functions::updates::GetChannelDifference,
    ) -> Result<()> {
        use tl::enums::updates::ChannelDifference;
        let tl::enums::InputChannel::Channel(channel) = &request.channel else {
            bail!("a channel difference without a channel");
        };
        let channel_id = channel.channel_id;
        // Something new in it asks for a difference before its time.
        let until = self.resting().get(&channel_id).copied();
        if let Some(until) = until {
            let rest = until.saturating_duration_since(Instant::now());
            self.rest_channel(channel_id, rest);
            return Ok(());
        }
        let known = self.known_channels();
        let Some(channel) = self.adapter.peers.input_channel(channel_id) else {
            return self.look_up_channel(channel_id, &known).await;
        };
        request.channel = channel;
        request.limit = CHANNEL_DIFFERENCE_LIMIT;
        // Not `fetch`: one troubled channel must not hold up the others.
        let mut difference = match call(&*self.adapter.rpc, &request).await {
            Ok(difference) => difference,
            Err(err) if err.is("CHANNEL_PRIVATE") || err.is("CHANNEL_INVALID") => {
                self.boxes
                    .end_channel_difference(PrematureEndReason::Banned);
                let batch = ChangeBatch {
                    private: vec![forget_channel(channel_id)],
                    ..ChangeBatch::default()
                };
                return self.store(Default::default(), batch, &known).await;
            }
            Err(err)
                if err.is("PERSISTENT_TIMESTAMP_INVALID")
                    || err.is("PERSISTENT_TIMESTAMP_EMPTY") =>
            {
                return self.look_up_channel(channel_id, &known).await;
            }
            Err(err) if err.is("PERSISTENT_TIMESTAMP_OUTDATED") || is_server_trouble(&err) => {
                self.rest_channel(channel_id, CHANNEL_REST);
                return Ok(());
            }
            Err(InvocationError::Rpc(err)) if err.code == 420 => {
                let wait = err
                    .value
                    .map_or(CHANNEL_REST, |wait| Duration::from_secs(wait.max(1).into()));
                self.rest_channel(channel_id, wait);
                return Ok(());
            }
            Err(err) => return Err(err.into()),
        };
        let mut converter = Converter::new(self.self_id, &self.adapter.peers);
        match &mut difference {
            ChannelDifference::Difference(difference) => {
                self.keep_channel_positions(
                    &mut difference.other_updates,
                    &known,
                    &mut converter.batch,
                )?;
            }
            ChannelDifference::TooLong(difference) => {
                // `MessageBoxes` panics without a position.
                let tl::enums::Dialog::Dialog(dialog) = &difference.dialog else {
                    bail!("a channel difference about something else");
                };
                if dialog.pts.is_none() {
                    bail!("a channel difference without a position");
                }
                // Comes with the newest messages; the ones in between are
                // missing.
                let conversation = channel_key(channel_id);
                let newest = self.adapter.store.synced_position(&conversation)?;
                converter.users(difference.users.clone());
                converter.chats(difference.chats.clone());
                converter.push(Change::Gap {
                    conversation,
                    after: newest,
                    before: difference.messages.iter().map(|m| m.id().into()).min(),
                });
                for message in difference.messages.drain(..) {
                    converter.message(message, false);
                }
                // After the messages, for the unread count to be Telegram's.
                converter.dialog(dialog);
            }
            ChannelDifference::Empty(_) => {}
        }
        let batch = converter.batch;
        let received = self.boxes.apply_channel_difference(difference);
        self.store(received, batch, &known).await
    }

    /// Store what was received, on top of `batch`, and the position after it.
    /// `known` are the channels whose position was known before.
    async fn store(
        &mut self,
        (updates, users, chats): UpdateAndPeers,
        batch: ChangeBatch,
        known: &HashSet<i64>,
    ) -> Result<()> {
        let updates: Vec<Update> = updates.into_iter().map(|(update, _)| update).collect();
        let mut converter = Converter {
            batch,
            ..Converter::new(self.self_id, &self.adapter.peers)
        };
        converter.users(users);
        converter.chats(chats);
        converter.find_sent(updates.iter(), |random_id| {
            send::transaction(&self.adapter.store, random_id)
        });
        for update in updates {
            converter.update(update);
        }
        let Converter {
            mut batch,
            ephemeral,
            stranger,
            ..
        } = converter;
        if stranger && batch.jobs.is_empty() {
            batch.jobs.push(dialogs_job());
        }
        self.gaps_before_first_messages(&mut batch, known)?;
        let checkpoint = serde_json::to_vec(&Checkpoint::of(&self.boxes))?;
        if batch.jobs.is_empty() {
            let batch = batch.checkpoint(checkpoint);
            self.adapter.commit(&self.sink, batch).await?;
        } else {
            let mut missed = self.adapter.missed.lock().await;
            let batch = batch.checkpoint(checkpoint);
            self.adapter.commit(&self.sink, batch).await?;
            *missed += 1;
        }
        for event in ephemeral {
            self.sink.ephemeral(event);
        }
        Ok(())
    }

    /// Updates follow each other without holes only from a known position on.
    /// What came before a conversation's first message, or a channel's first
    /// one without a position, may be missing.
    fn gaps_before_first_messages(
        &self,
        batch: &mut ChangeBatch,
        known: &HashSet<i64>,
    ) -> Result<()> {
        let mut first: BTreeMap<&str, i64> = BTreeMap::new();
        for change in &batch.changes {
            if let Change::Message(message) = change {
                let position = first
                    .entry(&message.conversation)
                    .or_insert(message.position);
                *position = message.position.min(*position);
            }
        }
        let mut gaps = Vec::new();
        for (conversation, position) in first {
            let newest = self.adapter.store.synced_position(conversation)?;
            let follows = match conversation.strip_prefix('c') {
                Some(id) => known.contains(&id.parse()?),
                None => true,
            };
            if newest.is_none() || !follows {
                gaps.push(Change::Gap {
                    conversation: conversation.into(),
                    after: newest,
                    before: Some(position),
                });
            }
        }
        batch.changes.extend(gaps);
        Ok(())
    }
}

fn forget_channel(id: i64) -> PrivateWrite {
    PrivateWrite {
        space: CHANNELS.into(),
        key: id.to_string(),
        value: None,
    }
}

/// Remember where a channel stands, for the update loop to go on from.
pub(super) fn channel_position(peer: &tl::enums::Peer, pts: i32) -> Option<(i64, PrivateWrite)> {
    let tl::enums::Peer::Channel(channel) = peer else {
        return None;
    };
    debug_assert_eq!(peer_key(peer), channel_key(channel.channel_id));
    Some((
        channel.channel_id,
        PrivateWrite {
            space: CHANNELS.into(),
            key: channel.channel_id.to_string(),
            value: Some(pts.to_le_bytes().to_vec()),
        },
    ))
}
