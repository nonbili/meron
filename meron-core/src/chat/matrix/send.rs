//! Carrying out what the user asked for.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;

use super::Shared;
use super::convert::{Source, message_ref};
use super::html;
use super::http::{Client, path, refused};
use super::room::*;
use crate::chat::adapter::{Delivery, Outcome, Prepared, Receipt};
use crate::chat::model::*;

/// When to try again if the server doesn't say.
const AGAIN: i64 = 5_000;
/// The same without a session, which signing in again brings.
const SIGNED_OUT: i64 = 60_000;
/// How long to wait for the rooms to be up to date before trying later.
const CATCH_UP: Duration = Duration::from_secs(10);

fn done() -> Outcome {
    Outcome::Confirmed(Receipt::default())
}

/// What an error leads to. One without an answer is passed on: the send may
/// have arrived, and trying again is safe.
fn failed(err: anyhow::Error) -> Result<Outcome> {
    let Some(refused) = refused(&err) else {
        return Err(err);
    };
    Ok(match refused.status {
        401 => Outcome::RetryAfter(SIGNED_OUT),
        429 => Outcome::RetryAfter(refused.retry_after.unwrap_or(AGAIN).max(100)),
        500.. => return Err(err),
        _ => Outcome::Rejected(refused.to_string()),
    })
}

impl Shared {
    /// The server knows a repeat by the send's name, from the same device.
    pub(super) fn prepare_send(&self, txn: &str, command: Command) -> Result<Prepared> {
        Ok(Prepared {
            txn: txn.into(),
            command,
            delivery: Delivery::Deduplicated,
            identity: self.session()?.device.into_bytes(),
        })
    }

    pub(super) async fn carry_out(&self, prepared: &Prepared) -> Result<Outcome> {
        let (session, client) = self.client()?;
        if prepared.identity != session.device.as_bytes() {
            // Tried before this account was signed in again: to the server
            // this is another device, and another message.
            let reason = "This may have been sent before you signed in again.";
            return Ok(Outcome::Rejected(reason.into()));
        }
        let id = prepared.command.conversation();
        if load::<Room>(&self.store, ROOM, id)?.is_none_or(|room| room.left) {
            // Whether it is encrypted isn't known, or was before.
            let is_read = matches!(prepared.command, Command::MarkRead { .. });
            let row = self.store.conversation_id(id)?;
            let row = row.map(|row| self.store.conversation(row)).transpose()?;
            return Ok(match row.flatten().is_some_and(|row| row.joined) {
                true => Outcome::RetryAfter(AGAIN),
                // Nobody there is told, but it needn't stay unread here.
                false if is_read => done(),
                false => Outcome::Rejected("You aren't in this room.".into()),
            });
        }
        let mut fresh = self.fresh.subscribe();
        let caught_up = async { fresh.wait_for(|fresh| *fresh).await.is_ok() };
        if !matches!(tokio::time::timeout(CATCH_UP, caught_up).await, Ok(true)) {
            return Ok(Outcome::RetryAfter(AGAIN));
        }
        let outcome = match &prepared.command {
            Command::Send { .. } => self.send_message(&client, prepared).await,
            Command::Edit {
                conversation,
                target,
                content,
            } => {
                self.edit(&client, prepared, conversation, target, content)
                    .await
            }
            Command::Delete {
                conversation,
                targets,
                ..
            } => self.delete(&client, prepared, conversation, targets).await,
            Command::React {
                conversation,
                target,
                key,
                added,
            } => {
                self.react(&client, prepared, conversation, target, key, *added)
                    .await
            }
            Command::MarkRead {
                conversation,
                position,
            } => self.mark_read(&client, conversation, *position).await,
        };
        outcome.or_else(failed)
    }

    async fn send_message(&self, client: &Client, prepared: &Prepared) -> Result<Outcome> {
        let Command::Send {
            conversation,
            content,
            reply_to,
            thread,
        } = &prepared.command
        else {
            anyhow::bail!("not a message");
        };
        let mut relation = Value::Null;
        let mut answers = None;
        if let Some(target) = reply_to {
            let answered = self.store.find_message(target)?;
            // An answer to a message in a thread belongs there.
            let root = answered.as_ref().and_then(|place| place.thread.clone());
            relation = json!({ "m.in_reply_to": { "event_id": target.id } });
            if let Some(root) = root.or(thread.clone()) {
                relation["rel_type"] = json!("m.thread");
                relation["event_id"] = json!(root);
                relation["is_falling_back"] = json!(false);
            }
            answers = answered.and_then(|place| place.sender);
        } else if let Some(root) = thread {
            relation = json!({ "rel_type": "m.thread", "event_id": root });
        }
        let room = Room::load(&self.store, conversation)?;
        let mut encrypted = room.encryption.is_some();
        let event = loop {
            let source = match self.upload(client, prepared, encrypted).await? {
                Ok(source) => source,
                Err(outcome) => return Ok(outcome),
            };
            let mut message = match (&source, content.media.first()) {
                (Some(source), Some(media)) => with_file(content, media, source),
                _ => with_words(content),
            };
            if !relation.is_null() {
                message["m.relates_to"] = relation.clone();
            }
            if let Some(author) = &answers {
                mention(&mut message, author);
            }
            let open_file = source.is_some() && !encrypted;
            let (txn, kind) = (&prepared.txn, "m.room.message");
            let posted = self
                .post(client, conversation, txn, kind, message, open_file)
                .await?;
            match posted {
                Some(event) => break event,
                // It can't go back.
                None => encrypted = true,
            }
        };
        Ok(Outcome::Confirmed(Receipt {
            refs: vec![message_ref(conversation, &event)],
            ..Receipt::default()
        }))
    }

    /// Send an event to a room, encrypted if the room is. Returns its id, or
    /// nothing if it is about a file just uploaded in the open, and the room
    /// became encrypted meanwhile.
    async fn post(
        &self,
        client: &Client,
        room_id: &str,
        txn: &str,
        kind: &str,
        mut content: Value,
        open_file: bool,
    ) -> Result<Option<String>> {
        // Nothing new is taken in meanwhile. What is known from before may be
        // out of date: the room can have become encrypted, or its keys be for
        // fewer people.
        let turn = self.turn(&self.session()?).await?;
        let room = Room::load(&self.store, room_id)?;
        if open_file && room.encryption.is_some() {
            turn.done();
            return Ok(None);
        }
        let mut kind = kind;
        // Reactions stay in the open, for the server to count.
        if room.encryption.is_some() && kind != "m.reaction" {
            let members: BTreeSet<String> = self.members(client, room_id, &room).await?;
            let relation = content["m.relates_to"].clone();
            content = turn
                .close(client, room_id, &room, &members, kind, &content)
                .await?;
            // The server has to know what it is to.
            if !relation.is_null() {
                content["m.relates_to"] = relation;
            }
            kind = "m.room.encrypted";
        }
        turn.done();
        let to = path(&["rooms", room_id, "send", kind, txn]);
        let answer = client.put(&to, &content).await?;
        let event = answer["event_id"].as_str();
        let event = event.context("the server didn't name the event")?;
        Ok(Some(event.into()))
    }

    async fn edit(
        &self,
        client: &Client,
        prepared: &Prepared,
        room: &str,
        target: &RemoteRef,
        content: &Content,
    ) -> Result<Outcome> {
        let Some(place) = self.store.find_message(target)? else {
            return Ok(Outcome::Rejected("The message is gone.".into()));
        };
        let media = place.content.media.first();
        let source = media.and_then(|media| serde_json::from_str::<Source>(&media.source).ok());
        let new = match (media, &source) {
            (Some(media), Some(source)) => with_file(content, media, source),
            _ => with_words(content),
        };
        // For those who don't know about edits.
        let mut message = new.clone();
        message["body"] = json!(format!("* {}", new["body"].as_str().unwrap_or_default()));
        if let Some(html) = new["formatted_body"].as_str() {
            message["formatted_body"] = json!(format!("* {html}"));
        }
        // Nobody is to be told again.
        message["m.mentions"] = json!({});
        message["m.new_content"] = new;
        message["m.relates_to"] = json!({ "rel_type": "m.replace", "event_id": target.id });
        self.post(
            client,
            room,
            &prepared.txn,
            "m.room.message",
            message,
            false,
        )
        .await?;
        Ok(done())
    }

    async fn delete(
        &self,
        client: &Client,
        prepared: &Prepared,
        room: &str,
        targets: &[RemoteRef],
    ) -> Result<Outcome> {
        for (i, target) in targets.iter().enumerate() {
            let txn = format!("{}.{i}", prepared.txn);
            self.redact(client, room, &target.id, &txn).await?;
        }
        Ok(done())
    }

    async fn redact(&self, client: &Client, room: &str, event: &str, txn: &str) -> Result<()> {
        let to = path(&["rooms", room, "redact", event, txn]);
        client.put(&to, &json!({})).await.map(drop)
    }

    async fn react(
        &self,
        client: &Client,
        prepared: &Prepared,
        room: &str,
        target: &RemoteRef,
        key: &str,
        added: bool,
    ) -> Result<Outcome> {
        let name = pair(&target.id, key);
        if !added {
            // Without one there is nothing to take back.
            if let Some(event) = load::<String>(&self.store, OURS, &name)? {
                self.redact(client, room, &event, &prepared.txn).await?;
            }
            return Ok(done());
        }
        let content = json!({ "m.relates_to": {
            "rel_type": "m.annotation", "event_id": target.id, "key": key,
        }});
        let sent = self
            .post(client, room, &prepared.txn, "m.reaction", content, false)
            .await;
        match sent {
            // To take it back before syncing has brought it.
            Ok(event) => self
                .store
                .write_private(&[write(OURS, name, Some(&event))?])?,
            Err(err) if refused(&err).is_some_and(|r| r.code == "M_DUPLICATE_ANNOTATION") => {}
            Err(err) => return Err(err),
        }
        Ok(done())
    }

    async fn mark_read(&self, client: &Client, room: &str, position: i64) -> Result<Outcome> {
        let unread = self.store.refs_until(room, position, true)?;
        if let Some(last) = unread.last() {
            let to = path(&["rooms", room, "receipt", "m.read", &last.id]);
            client.post(&to, &json!({})).await?;
        }
        Ok(done())
    }
}

fn mention(message: &mut Value, user: &str) {
    let users = &mut message["m.mentions"]["user_ids"];
    if !users.is_array() {
        *users = json!([]);
    }
    if let Some(users) = users.as_array_mut()
        && !users.iter().any(|other| other == user)
    {
        users.push(json!(user));
    }
}

fn with_words(content: &Content) -> Value {
    let mut message = json!({ "msgtype": "m.text", "body": content.text, "m.mentions": {} });
    format(&mut message, content);
    message
}

fn format(message: &mut Value, content: &Content) {
    let (html, mentions) = html::write(content);
    if let Some(html) = html {
        message["format"] = json!("org.matrix.custom.html");
        message["formatted_body"] = json!(html);
    }
    for user in mentions {
        mention(message, &user);
    }
}

fn with_file(content: &Content, media: &Media, source: &Source) -> Value {
    let kind = match media.kind {
        MediaKind::Photo | MediaKind::Animation | MediaKind::Sticker => "m.image",
        MediaKind::Video => "m.video",
        MediaKind::Audio | MediaKind::Voice => "m.audio",
        MediaKind::File => "m.file",
    };
    let mut message = json!({
        "msgtype": kind,
        "body": media.name,
        "filename": media.name,
        "info": { "mimetype": media.mime, "size": media.size },
        "m.mentions": {},
    });
    for (name, value) in [
        ("w", i64::from(media.width)),
        ("h", i64::from(media.height)),
        ("duration", media.duration_ms),
    ] {
        if value > 0 {
            message["info"][name] = json!(value);
        }
    }
    if media.kind == MediaKind::Voice {
        message["org.matrix.msc3245.voice"] = json!({});
        message["org.matrix.msc1767.audio"] = json!({ "duration": media.duration_ms });
    }
    match &source.file {
        Some(file) => message["file"] = file.clone(),
        None => message["url"] = json!(source.url),
    }
    if !content.text.is_empty() {
        message["body"] = json!(content.text);
        format(&mut message, content);
    }
    message
}
