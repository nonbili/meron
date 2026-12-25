//! The chat list, and messages from before the account's updates began.

use anyhow::{Context, Result, bail};
use grammers_tl_types as tl;
use std::collections::{HashMap, HashSet};

use super::TelegramAdapter;
use super::convert::{Converter, peer_key};
use super::receiver::channel_position;
use super::rpc::fetch;
use crate::chat::adapter::{ChangeBatch, Sink};
use crate::chat::model::Change;

/// Read the whole chat list, and note where messages are missing.
pub(super) const DIALOGS_JOB: &str = "dialogs";

const DIALOGS_PER_PAGE: i32 = 100;

impl TelegramAdapter {
    pub(super) async fn load_dialogs(&self, sink: Sink) -> Result<()> {
        use tl::enums::messages::Dialogs;
        let self_id = self.self_id()?;
        let mut request = tl::functions::messages::GetDialogs {
            exclude_pinned: false,
            folder_id: None,
            offset_date: 0,
            offset_id: 0,
            offset_peer: tl::enums::InputPeer::Empty,
            limit: DIALOGS_PER_PAGE,
            hash: 0,
        };
        let missed_at_start = *self.missed.lock().await;
        let mut seen = HashSet::new();
        loop {
            let missed_before = *self.missed.lock().await;
            let (dialogs, messages, chats, users, complete) =
                match fetch(&*self.rpc, &request).await? {
                    Dialogs::Dialogs(d) => (d.dialogs, d.messages, d.chats, d.users, true),
                    Dialogs::Slice(d) => (d.dialogs, d.messages, d.chats, d.users, false),
                    Dialogs::NotModified(_) => bail!("the chat list came back empty"),
                };
            let dialogs: Vec<_> = dialogs
                .into_iter()
                .filter_map(|dialog| match dialog {
                    tl::enums::Dialog::Dialog(dialog) => Some(dialog),
                    _ => None,
                })
                .collect();
            // Pinned chats come first, and again in their place by date.
            let new = dialogs
                .iter()
                .filter(|dialog| seen.insert(peer_key(&dialog.peer)))
                .count();

            let mut converter = Converter::new(self_id, &self.peers);
            converter.users(users);
            converter.chats(chats);
            let mut positions = Vec::new();
            for dialog in &dialogs {
                let conversation = peer_key(&dialog.peer);
                let newest = self.store.synced_position(&conversation)?;
                if newest.is_none_or(|newest| newest < dialog.top_message.into()) {
                    converter.push(Change::Gap {
                        conversation,
                        after: newest,
                        before: Some(dialog.top_message.into()),
                    });
                }
                if let Some(pts) = dialog.pts
                    && let Some((id, write)) = channel_position(&dialog.peer, pts)
                {
                    converter.batch.private.push(write);
                    positions.push((id, pts));
                }
            }
            let dates: HashMap<_, _> = messages
                .iter()
                .filter_map(|message| Some(((peer_of(message)?, message.id()), date_of(message)?)))
                .collect();
            for message in messages {
                converter.message(message, false);
            }
            // After the messages, for the unread count to be Telegram's.
            for dialog in &dialogs {
                converter.dialog(dialog);
            }

            let last = dialogs.iter().rev().find_map(|dialog| {
                let conversation = peer_key(&dialog.peer);
                let peer = self.peers.input_peer(&conversation)?;
                let date = *dates.get(&(conversation, dialog.top_message))?;
                Some((dialog.top_message, date, peer))
            });
            let done = complete || new == 0;

            let missed = self.missed.lock().await;
            if *missed == missed_before {
                // Whatever is newer than this comes as an update.
                for dialog in &dialogs {
                    converter.push(Change::GapFilled {
                        conversation: peer_key(&dialog.peer),
                        from: Some(dialog.top_message.into()),
                        to: None,
                    });
                }
            }
            let mut batch = converter.batch;
            // Otherwise the job was recorded again meanwhile, and stays.
            if done && *missed == missed_at_start {
                batch.finished_jobs.push(DIALOGS_JOB.into());
            }
            self.commit(&sink, batch).await?;
            drop(missed);
            for position in positions {
                // The loop reads them from the store when it isn't running.
                let _ = self.channel_states.sender.send(position);
            }
            if done {
                return Ok(());
            }
            let (id, date, peer) =
                last.context("nothing in the chat list says where to go on from")?;
            request.exclude_pinned = true;
            request.offset_id = id;
            request.offset_date = date;
            request.offset_peer = peer;
        }
    }

    pub(super) async fn load_messages(
        &self,
        conversation: &str,
        before: Option<i64>,
        limit: u32,
        sink: Sink,
    ) -> Result<()> {
        use tl::enums::messages::Messages;
        let peer = self
            .peers
            .input_peer(conversation)
            .context("the conversation can't be addressed yet")?;
        // Positions are message ids; anything past them means the newest.
        let before = before.and_then(|before| i32::try_from(before).ok());
        if before.is_some_and(|before| before <= 1) {
            let start = Change::GapFilled {
                conversation: conversation.into(),
                from: None,
                to: Some(0),
            };
            return sink.commit(ChangeBatch::new(vec![start])).await;
        }
        let missed_before = *self.missed.lock().await;
        let request = tl::functions::messages::GetHistory {
            peer,
            offset_id: before.unwrap_or(0),
            offset_date: 0,
            add_offset: 0,
            limit: limit.clamp(1, 100) as i32,
            max_id: 0,
            min_id: 0,
            hash: 0,
        };
        let (messages, chats, users) = match fetch(&*self.rpc, &request).await? {
            Messages::Messages(m) => (m.messages, m.chats, m.users),
            Messages::Slice(m) => (m.messages, m.chats, m.users),
            Messages::ChannelMessages(m) => (m.messages, m.chats, m.users),
            Messages::NotModified(_) => bail!("the history came back empty"),
        };
        let oldest = messages.iter().map(|message| message.id().into()).min();
        let mut converter = Converter::new(self.self_id()?, &self.peers);
        converter.users(users);
        converter.chats(chats);
        for message in messages {
            converter.message(message, false);
        }
        let missed = self.missed.lock().await;
        if before.is_none() && *missed != missed_before {
            bail!("more messages went missing meanwhile");
        }
        // Telegram may send fewer than asked for, so only an empty page means
        // the start was reached.
        converter.push(Change::GapFilled {
            conversation: conversation.into(),
            from: oldest,
            to: before.map(|before| i64::from(before) - 1),
        });
        self.commit(&sink, converter.batch).await
    }
}

fn peer_of(message: &tl::enums::Message) -> Option<String> {
    use tl::enums::Message;
    match message {
        Message::Message(message) => Some(peer_key(&message.peer_id)),
        Message::Service(message) => Some(peer_key(&message.peer_id)),
        Message::Empty(_) => None,
    }
}

fn date_of(message: &tl::enums::Message) -> Option<i32> {
    use tl::enums::Message;
    match message {
        Message::Message(message) => Some(message.date),
        Message::Service(message) => Some(message.date),
        Message::Empty(_) => None,
    }
}
