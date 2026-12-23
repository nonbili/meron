//! Receiving: what is new, what came before it, and keys that come late.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;

use super::convert::{Converter, KEY_JOB, Waiting};
use super::crypto::{Opened, Turn};
use super::http::{Client, escaped, path};
use super::room::*;
use super::{Session, Shared};
use crate::chat::adapter::{ChangeBatch, Ephemeral, RecoveryJob, Sink};
use crate::chat::model::{Change, ConversationPatch};
use crate::chat::runtime::now_ms;
use crate::chat::store::PrivateWrite;
use crate::log::Level;

/// How long the server may wait for something to happen.
const WAIT: Duration = Duration::from_secs(30);
/// The newest messages of each chat that come with a sync.
const TIMELINE: u32 = 30;
/// Pages of history to go through for one that has anything in it.
const PAGES: usize = 10;

impl Shared {
    pub(super) async fn receive(&self, checkpoint: Option<Vec<u8>>, sink: Sink) -> Result<()> {
        let (session, client) = self.client()?;
        let mut since = checkpoint.map(String::from_utf8).transpose()?;
        let turn = self.turn(&session).await?;
        turn.settle(&client).await?;
        back_up(&turn, &client).await;
        turn.done();
        let filter = json!({
            "presence": { "types": [] },
            "room": {
                "timeline": { "limit": TIMELINE },
                "state": { "lazy_load_members": true },
            },
        });
        let filter = escaped(&filter.to_string());
        loop {
            let from = path(&["sync"]);
            let from = match &since {
                Some(since) => {
                    let (since, wait) = (escaped(since), WAIT.as_millis());
                    format!("{from}?filter={filter}&since={since}&timeout={wait}")
                }
                // A large account's first one takes the server a while.
                None => format!("{from}?filter={filter}&timeout=0"),
            };
            let wait = if since.is_some() { WAIT } else { 10 * WAIT };
            let answer = client.wait_for(&from, wait).await?;
            let next = answer["next_batch"].as_str();
            let next = next.context("the server didn't say where to go on from")?;
            self.take_in(&session, &client, &answer, next, &sink)
                .await?;
            since = Some(next.into());
        }
    }

    async fn take_in(
        &self,
        session: &Session,
        client: &Client,
        answer: &Value,
        next: &str,
        sink: &Sink,
    ) -> Result<()> {
        let turn = self.turn(session).await?;
        turn.keys.hold();
        let keys = turn.receive(answer).await?;
        let mut converter = Converter::new(&self.store, &session.user, now_ms())?;
        converter.backup = turn.has_backup().await;
        // Whether a room is a chat with one person goes into what it is
        // called, and whether it is muted is noted on it once it is there.
        let of_kind = |kind: &str| {
            let events = answer["account_data"]["events"].as_array();
            let events = events.into_iter().flatten().cloned();
            Value::Array(events.filter(|event| event["type"] == kind).collect())
        };
        converter.account_data(&of_kind("m.direct"))?;
        let mut typing = Vec::new();
        for (kind, joined) in [("join", true), ("leave", false)] {
            for (id, data) in answer["rooms"][kind].as_object().into_iter().flatten() {
                let writing = self
                    .take_in_room(&mut converter, &turn, session, id, data, joined)
                    .await?;
                typing.extend(writing.into_iter().map(|actor| Ephemeral::Typing {
                    conversation: id.clone(),
                    actor,
                }));
            }
        }
        converter.account_data(&of_kind("m.push_rules"))?;
        for key in &keys {
            let closed = self
                .open_waiting(&mut converter, &turn, &key.session_id)
                .await?;
            if let Some(room) = closed {
                converter.ask_backup(&room, &key.session_id)?;
            }
        }
        let mut batch = converter.batch.checkpoint(next);
        batch.private.extend(turn.keys.take());
        sink.commit(batch).await?;
        for event in typing {
            sink.ephemeral(event);
        }
        turn.settle(client).await?;
        if !keys.is_empty() {
            back_up(&turn, client).await;
        }
        turn.done();
        Ok(())
    }

    /// Returns who is writing there.
    async fn take_in_room(
        &self,
        converter: &mut Converter<'_>,
        turn: &Turn,
        session: &Session,
        id: &str,
        data: &Value,
        joined: bool,
    ) -> Result<Vec<String>> {
        let me = &session.user;
        let known: Option<Room> = load(&self.store, ROOM, id)?;
        if !joined && known.is_none() {
            // An invitation that was turned down, for one.
            return Ok(Vec::new());
        }
        let first = known.is_none();
        let mut room = known.unwrap_or_default();
        let timeline = &data["timeline"];
        let events = timeline["events"].as_array();
        let events = events.map(Vec::as_slice).unwrap_or_default();
        let limited = timeline["limited"] == true;

        let mut members: Option<BTreeSet<String>> = load(&self.store, MEMBERS, id)?;
        let had_members = members.clone();
        if limited {
            // Not every change to it is told then.
            members = None;
        }
        for event in data["state"]["events"].as_array().into_iter().flatten() {
            room.state(event);
            converter.member(event);
            converter.membership(&room, &mut members, event);
        }
        let created = events.iter().find(|event| event["type"] == "m.room.create");
        created.inspect(|event| room.state(event));
        room.summary(&data["summary"]);
        if room.space {
            converter.keep(id, &room)?;
            return Ok(Vec::new());
        }

        let before = room.newest;
        let mut start = None;
        let (mut incoming, mut own) = (Vec::new(), None);
        if limited && events.is_empty() {
            start = Some(converter.next_position(&mut room, &Value::Null, before.is_some()));
        }
        for event in events {
            if event["state_key"].is_string() {
                room.state(event);
                converter.member(event);
                converter.membership(&room, &mut members, event);
            }
            let event_id = event["event_id"].as_str().unwrap_or_default();
            let position = match converter.place(&room, event_id)? {
                Some(position) => position,
                None => {
                    let after_missing = limited && start.is_none() && before.is_some();
                    converter.next_position(&mut room, event, after_missing)
                }
            };
            start = start.or(Some(position));
            let is_message = self
                .take_in_event(converter, turn, id, event, position)
                .await?;
            if !is_message {
                room.note(event_id, position);
            }
            if event["sender"] == me.as_str() {
                own = own.max(Some(position));
            } else if is_message {
                incoming.push(position);
            }
        }
        if limited
            && let Some(start) = start
            && let Some(token) = timeline["prev_batch"].as_str()
        {
            room.missing.push(Missing {
                after: before,
                before: start,
                token: token.into(),
            });
            converter.batch.changes.push(Change::Gap {
                conversation: id.into(),
                after: before,
                before: Some(start),
            });
        }

        let ephemeral = &data["ephemeral"]["events"];
        let (receipt, typing) = converter.ephemeral(id, &room, ephemeral)?;
        // Who writes has read what was there.
        let read = receipt.flatten().max(own);
        let counted = data["unread_notifications"]["notification_count"].as_i64();
        let counted = counted.unwrap_or(0);
        let changes = &mut converter.batch.changes;
        let reads = |position: i64| Change::Read {
            conversation: id.into(),
            reader: None,
            position,
        };
        if let Some(position) = read {
            changes.push(reads(position));
            room.read = room.read.max(read);
        } else if first && receipt.is_none() && counted == 0 {
            // Never read, as far as the server knows, and it has nothing to
            // announce: a room that was made just now, for one.
            changes.extend(room.newest.map(reads));
            room.read = room.newest;
        } else if (first || limited)
            && let Some(start) = start
        {
            // Of what is missing only the server knows how much is unread, and
            // that leaves out what it doesn't announce.
            let from = room.read.or(before).unwrap_or(start - 1);
            let here = incoming.iter().filter(|at| **at > from).count() as i64;
            changes.push(Change::Unread {
                conversation: id.into(),
                count: counted.max(here),
                read: from,
                until: room.newest,
            });
        }

        if joined {
            converter.room(id, &room)?;
            if first
                && load::<BTreeSet<String>>(&self.store, LISTS, MUTED)?
                    .is_some_and(|muted| muted.contains(id))
            {
                let muted = ConversationPatch {
                    muted_until: Some(i64::MAX),
                    ..ConversationPatch::new(id)
                };
                let changes = &mut converter.batch.changes;
                changes.push(Change::ConversationUpdated(muted));
            }
        } else {
            let left = ConversationPatch {
                joined: Some(false),
                ..ConversationPatch::new(id)
            };
            let changes = &mut converter.batch.changes;
            changes.push(Change::ConversationUpdated(left));
        }
        converter.tags(id, &data["account_data"]["events"]);
        if members != had_members {
            let write = write(MEMBERS, id, members.as_ref())?;
            converter.batch.private.push(write);
        }
        converter.keep(id, &room)?;
        Ok(typing)
    }

    /// Says whether it is a message.
    async fn take_in_event(
        &self,
        converter: &mut Converter<'_>,
        turn: &Turn,
        id: &str,
        event: &Value,
        position: i64,
    ) -> Result<bool> {
        match turn.open(id, event).await? {
            Opened::Event(event) => converter.event(id, &event, position, false),
            Opened::Closed(session) => {
                converter.closed(id, event, position, &session)?;
                Ok(true)
            }
        }
    }

    /// Open the messages that waited for a key. Returns the room if some
    /// couldn't be.
    async fn open_waiting(
        &self,
        converter: &mut Converter<'_>,
        turn: &Turn,
        session: &str,
    ) -> Result<Option<String>> {
        let mut closed = None;
        for (key, waiting) in self.store.private_under(WAITING, &pair(session, ""))? {
            let waiting: Waiting = serde_json::from_slice(&waiting)?;
            match turn.open(&waiting.room, &waiting.event).await? {
                Opened::Event(event) => {
                    converter.event(&waiting.room, &event, waiting.position, true)?;
                    converter.batch.private.push(PrivateWrite {
                        space: WAITING.into(),
                        key,
                        value: None,
                    });
                }
                // The key is good for later messages only.
                Opened::Closed(_) => closed = Some(waiting.room),
            }
        }
        Ok(closed)
    }

    /// Get a key from the backup for the messages that wait for it.
    pub(super) async fn find_key(&self, job: RecoveryJob, sink: Sink) -> Result<()> {
        if !job.key.starts_with(KEY_JOB) {
            bail!("no such job");
        }
        let (room, key): (String, String) = serde_json::from_slice(&job.payload)?;
        let (session, client) = self.client()?;
        let turn = self.turn(&session).await?;
        turn.keys.hold();
        let mut converter = Converter::new(&self.store, &session.user, now_ms())?;
        // If it isn't there, another device may still send it.
        if turn.restore(&client, &room, &key).await? {
            self.open_waiting(&mut converter, &turn, &key).await?;
        }
        let mut batch = converter.batch;
        batch.finished_jobs.push(job.key);
        batch.private.extend(turn.keys.take());
        sink.commit(batch).await?;
        turn.done();
        Ok(())
    }

    pub(super) async fn load_messages(
        &self,
        id: &str,
        before: Option<i64>,
        limit: u32,
        sink: Sink,
    ) -> Result<()> {
        let (session, client) = self.client()?;
        for _ in 0..PAGES {
            let room = Room::load(&self.store, id)?;
            let all = room.missing.iter();
            let place = before.unwrap_or(i64::MAX);
            let Some(missing) = all
                .filter(|missing| missing.before <= place)
                .max_by_key(|missing| missing.before)
                .cloned()
            else {
                // It was found meanwhile, or the account began anew.
                return fill(id, None, before.map(|before| before - 1), &sink).await;
            };
            let from = path(&["rooms", id, "messages"]);
            let filter = escaped(&json!({ "lazy_load_members": true }).to_string());
            let (token, limit) = (escaped(&missing.token), limit.clamp(1, 100));
            let from = format!("{from}?dir=b&from={token}&limit={limit}&filter={filter}");
            let page = client.get(&from).await?;
            if self
                .take_in_page(&session, id, &missing, &page, &sink)
                .await?
            {
                return Ok(());
            }
        }
        Ok(())
    }

    /// Says whether anything came of it.
    async fn take_in_page(
        &self,
        session: &Session,
        id: &str,
        missing: &Missing,
        page: &Value,
        sink: &Sink,
    ) -> Result<bool> {
        let turn = self.turn(session).await?;
        let mut room = Room::load(&self.store, id)?;
        let Some(index) = room.missing.iter().position(|other| other == missing) else {
            // Somebody else was faster.
            turn.done();
            return Ok(true);
        };
        turn.keys.hold();
        let mut converter = Converter::new(&self.store, &session.user, now_ms())?;
        converter.backup = turn.has_backup().await;
        for event in page["state"].as_array().into_iter().flatten() {
            converter.member(event);
        }
        let mut position = missing.before;
        // Whether it reached what is here, or the beginning.
        let mut complete = !page["end"].is_string();
        let mut any = false;
        for event in page["chunk"].as_array().into_iter().flatten() {
            let event_id = event["event_id"].as_str().unwrap_or_default();
            match converter.place(&room, event_id)? {
                Some(at) if missing.after.is_some_and(|after| at <= after) => {
                    complete = true;
                    break;
                }
                Some(_) => continue,
                None => {}
            }
            position = converter.position_before(event, missing.after, position);
            any |= self
                .take_in_event(&mut converter, &turn, id, event, position)
                .await?;
        }
        converter.batch.changes.push(Change::GapFilled {
            conversation: id.into(),
            from: match complete {
                true => missing.after,
                false => Some(position),
            },
            to: Some(missing.before - 1),
        });
        if complete {
            room.missing.remove(index);
        } else {
            room.missing[index].before = position;
            let end = page["end"].as_str().unwrap_or_default();
            room.missing[index].token = end.into();
        }
        converter.keep(id, &room)?;
        let mut batch = converter.batch;
        batch.private.extend(turn.keys.take());
        sink.commit(batch).await?;
        turn.done();
        Ok(any || complete)
    }
}

async fn fill(id: &str, from: Option<i64>, to: Option<i64>, sink: &Sink) -> Result<()> {
    let filled = Change::GapFilled {
        conversation: id.into(),
        from,
        to,
    };
    sink.commit(ChangeBatch::new(vec![filled])).await
}

/// The account goes on without it.
async fn back_up(turn: &Turn, client: &Client) {
    if let Err(err) = turn.back_up(client).await {
        crate::mlog!(Level::Warn, "chat", "matrix: backing up keys: {err:#}");
    }
}
