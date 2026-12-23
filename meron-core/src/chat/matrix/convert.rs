//! From a room's events to changes in Meron's terms.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::crypto::gets_keys;
use super::html;
use super::room::*;
use crate::chat::adapter::{ChangeBatch, RecoveryJob};
use crate::chat::model::*;
use crate::chat::store::{ChatStore, MessagePlace};
use crate::chat::text::drop_invalid_entities;

/// Positions are times in microseconds, moved where the servers' clocks
/// disagree with the order they give.
const PER_MS: i64 = 1000;
/// Where messages are missing, room is left for them.
const ROOM_FOR_MISSING: i64 = 1_000_000;
/// How far ahead a sender's clock may be.
const AHEAD: i64 = 24 * 60 * 60 * 1000;

/// Asks the backup for a key, by its id.
pub(super) const KEY_JOB: &str = "key";

/// A message that couldn't be opened, for when its key comes.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Waiting {
    pub room: String,
    pub position: i64,
    pub event: Value,
}

/// Where a file is, and how to open it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Source {
    pub url: String,
    /// All that an encrypted one's event says of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Value>,
}

pub(super) fn message_ref(event: &str) -> RemoteRef {
    RemoteRef::new("", event)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// How an event relates to another.
fn relation(event: &Value) -> &Value {
    &event["content"]["m.relates_to"]
}

pub(super) struct Converter<'a> {
    me: &'a str,
    store: &'a ChatStore,
    now: i64,
    pub batch: ChangeBatch,
    /// Whether keys can be had from a backup.
    pub backup: bool,
    direct: BTreeMap<String, String>,
    names: HashMap<String, String>,
    /// The messages of this batch, by id, with who sent them where.
    messages: HashMap<String, (String, i64)>,
    reactions: HashMap<String, (String, String, String)>,
}

impl<'a> Converter<'a> {
    pub fn new(store: &'a ChatStore, me: &'a str, now: i64) -> Result<Self> {
        Ok(Self {
            me,
            store,
            now,
            batch: ChangeBatch::default(),
            backup: false,
            direct: load(store, LISTS, DIRECT)?.unwrap_or_default(),
            names: HashMap::new(),
            messages: HashMap::new(),
            reactions: HashMap::new(),
        })
    }

    fn push(&mut self, change: Change) {
        self.batch.changes.push(change);
    }

    pub fn keep(&mut self, id: &str, room: &Room) -> Result<()> {
        self.batch.private.push(write(ROOM, id, Some(room))?);
        Ok(())
    }

    fn known(&self, event: &str) -> Result<Option<MessagePlace>> {
        self.store.find_message(&message_ref(event))
    }

    fn name(&self, user: &str) -> Result<String> {
        if let Some(name) = self.names.get(user) {
            return Ok(name.clone());
        }
        Ok(self.store.actor_name(user)?.unwrap_or_else(|| user.into()))
    }

    /// The account's own lists: chats with one person, and what is muted.
    pub fn account_data(&mut self, events: &Value) -> Result<()> {
        for event in events.as_array().into_iter().flatten() {
            let content = &event["content"];
            match text(&event["type"]) {
                "m.direct" => {
                    let new: BTreeMap<_, _> = direct_rooms(content).into_iter().collect();
                    let old = std::mem::replace(&mut self.direct, new);
                    self.batch
                        .private
                        .push(write(LISTS, DIRECT, Some(&self.direct))?);
                    let rooms: BTreeSet<_> = old.keys().chain(self.direct.keys()).collect();
                    let changed = rooms
                        .into_iter()
                        .filter(|room| old.contains_key(*room) != self.direct.contains_key(*room));
                    for id in changed.cloned().collect::<Vec<_>>() {
                        let room = Room::load(self.store, &id)?;
                        let patch = self.describe(&id, &room)?;
                        self.push(Change::ConversationUpdated(patch));
                    }
                }
                "m.push_rules" => {
                    let new = muted_rooms(content);
                    let old = load::<BTreeSet<String>>(self.store, LISTS, MUTED)?;
                    for room in new.symmetric_difference(&old.unwrap_or_default()) {
                        self.batch
                            .changes
                            .push(Change::ConversationUpdated(ConversationPatch {
                                muted_until: Some(if new.contains(room) { i64::MAX } else { 0 }),
                                ..ConversationPatch::new(room)
                            }));
                    }
                    self.batch.private.push(write(LISTS, MUTED, Some(&new))?);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn describe(&self, id: &str, room: &Room) -> Result<ConversationPatch> {
        Ok(ConversationPatch {
            kind: Some(room.kind(self.direct.contains_key(id))),
            title: Some(self.title(id, room)?),
            capabilities: Some(room.capabilities(self.me)),
            ..ConversationPatch::new(id)
        })
    }

    fn title(&self, id: &str, room: &Room) -> Result<String> {
        for name in [&room.name, &room.alias] {
            if !name.is_empty() {
                return Ok(name.clone());
            }
        }
        let mut others: Vec<&String> = room.heroes.iter().collect();
        others.retain(|user| *user != self.me);
        if others.is_empty() {
            others.extend(self.direct.get(id));
        }
        let mut names = Vec::new();
        for user in &others {
            names.push(self.name(user)?);
        }
        let more = room.members - 1 - names.len() as i64;
        if more > 0 && names.len() > 1 {
            names.push(format!("+{more}"));
        }
        Ok(match names.is_empty() {
            true => id.into(),
            false => names.join(", "),
        })
    }

    /// Say what a room this account is in looks like.
    pub fn room(&mut self, id: &str, room: &Room) -> Result<()> {
        let patch = ConversationPatch {
            joined: Some(true),
            ..self.describe(id, room)?
        };
        self.push(Change::Conversation(patch));
        Ok(())
    }

    pub fn tags(&mut self, id: &str, events: &Value) {
        for event in events.as_array().into_iter().flatten() {
            if event["type"] == "m.tag" {
                let pinned = !event["content"]["tags"]["m.favourite"].is_null();
                self.push(Change::ConversationUpdated(ConversationPatch {
                    pinned: Some(pinned),
                    ..ConversationPatch::new(id)
                }));
            }
        }
    }

    /// Take in who people are.
    pub fn member(&mut self, event: &Value) {
        let Some(user) = event["state_key"].as_str() else {
            return;
        };
        // Those who left are no longer called anything.
        if event["type"] != "m.room.member"
            || !matches!(text(&event["content"]["membership"]), "join" | "invite")
        {
            return;
        }
        let name = text(&event["content"]["displayname"]).trim();
        let name = if name.is_empty() { user } else { name };
        if self.names.insert(user.into(), name.into()).as_deref() != Some(name) {
            self.push(Change::Actor(ActorPatch {
                name: Some(name.into()),
                username: Some(user.into()),
                is_self: (user == self.me).then_some(true),
                ..ActorPatch::new(user)
            }));
        }
    }

    /// Keep the list of an encrypted room's members, if there is one.
    pub fn membership(&self, room: &Room, members: &mut Option<BTreeSet<String>>, event: &Value) {
        if let Some(members) = members
            && event["type"] == "m.room.member"
            && let Some(user) = event["state_key"].as_str()
        {
            match gets_keys(room, &event["content"]) {
                true => members.insert(user.into()),
                false => members.remove(user),
            };
        }
    }

    fn time(&self, event: &Value) -> i64 {
        let time = event["origin_server_ts"].as_i64().unwrap_or(self.now);
        time.clamp(0, self.now + AHEAD)
    }

    /// The place of a new event, after all others.
    pub fn next_position(&self, room: &mut Room, event: &Value, after_missing: bool) -> i64 {
        let least = room.newest.map_or(0, |newest| match after_missing {
            true => newest + 2 * ROOM_FOR_MISSING,
            false => newest + 1,
        });
        let position = least.max(self.time(event) * PER_MS);
        room.newest = Some(position);
        position
    }

    /// The place of an older event, right before `before` and after `after`.
    pub fn position_before(&self, event: &Value, after: Option<i64>, before: i64) -> i64 {
        let time = self.time(event) * PER_MS;
        let after = after.map_or(i64::MIN, |after| after + ROOM_FOR_MISSING);
        match time > after && time < before {
            true => time,
            false => before - 1,
        }
    }

    /// Where an event is that was here before.
    pub fn place(&self, room: &Room, event: &str) -> Result<Option<i64>> {
        if let Some((_, position)) = self.messages.get(event) {
            return Ok(Some(*position));
        }
        if let Some(position) = room.noted(event) {
            return Ok(Some(position));
        }
        let place = self.known(event)?;
        Ok(place
            .filter(|place| place.synced)
            .map(|place| place.position))
    }

    /// Have the backup asked for a key, if there is one.
    pub fn ask_backup(&mut self, room: &str, session: &str) -> Result<()> {
        if self.backup {
            self.batch.jobs.push(RecoveryJob {
                key: pair(KEY_JOB, session),
                payload: serde_json::to_vec(&(room, session))?,
            });
        }
        Ok(())
    }

    /// A message that has no key yet.
    pub fn closed(&mut self, id: &str, event: &Value, position: i64, session: &str) -> Result<()> {
        let event_id = text(&event["event_id"]);
        let waiting = Waiting {
            room: id.into(),
            position,
            event: event.clone(),
        };
        let key = pair(session, event_id);
        self.batch
            .private
            .push(write(WAITING, key, Some(&waiting))?);
        self.ask_backup(id, session)?;
        // An edit is of another message, and says so in the open.
        if relation(event)["rel_type"] != "m.replace" {
            let mut message = self.message(id, event, position, Content::default());
            message.undecryptable = true;
            self.push(Change::Message(message));
        }
        Ok(())
    }

    fn message(
        &mut self,
        id: &str,
        event: &Value,
        position: i64,
        content: Content,
    ) -> RemoteMessage {
        let (event_id, sender) = (text(&event["event_id"]), text(&event["sender"]));
        self.messages
            .insert(event_id.into(), (sender.into(), position));
        let relation = relation(event);
        let thread = (relation["rel_type"] == "m.thread")
            .then(|| text(&relation["event_id"]).to_string())
            .filter(|thread| !thread.is_empty());
        let answered = relation["m.in_reply_to"]["event_id"].as_str();
        // In a thread it may only be the last message, for apps that don't
        // show threads.
        let answered = match &thread {
            Some(thread) if relation["is_falling_back"] == true => Some(thread.as_str()),
            Some(thread) => answered.or(Some(thread)),
            None => answered,
        };
        let outgoing = sender == self.me;
        let txn = event["unsigned"]["transaction_id"].as_str();
        RemoteMessage {
            refs: vec![message_ref(event_id)],
            txn: txn.filter(|_| outgoing).map(str::to_string),
            sender: Some(sender.into()),
            outgoing,
            thread: thread.clone(),
            reply_to: answered.map(message_ref),
            ..RemoteMessage::new(id, position, self.time(event), content)
        }
    }

    /// Take in an event that is open. `late` says that it is stored, but was
    /// closed. Says whether it is a message.
    pub fn event(&mut self, id: &str, event: &Value, position: i64, late: bool) -> Result<bool> {
        let event_id = text(&event["event_id"]);
        let sender = text(&event["sender"]);
        if event_id.is_empty() || sender.is_empty() {
            return Ok(false);
        }
        if !event["unsigned"]["redacted_because"].is_null() {
            self.push(Change::Deleted(vec![message_ref(event_id)]));
            return Ok(false);
        }
        let content = &event["content"];
        match text(&event["type"]) {
            "m.reaction" => self.reaction(event_id, sender, relation(event))?,
            "m.room.redaction" => {
                let target = event["redacts"].as_str().or(content["redacts"].as_str());
                if let Some(target) = target {
                    self.redaction(target)?;
                }
            }
            _ if relation(event)["rel_type"] == "m.replace" => {
                self.edit(id, event, sender)?;
            }
            _ => {
                let Some(content) = self.content(event, sender)? else {
                    return Ok(false);
                };
                let mut message = self.message(id, event, position, content);
                // The server adds the last edit to a message it is asked for.
                let edit = &event["unsigned"]["m.relations"]["m.replace"];
                if edit["sender"] == event["sender"]
                    && let Some(content) = self.edited(edit, sender)?
                {
                    let old = std::mem::replace(&mut message.content, content);
                    if message.content.media.is_empty() {
                        message.content.media = old.media;
                    }
                    message.revision = self.time(edit);
                    message.edited = true;
                }
                self.push(match late {
                    true => Change::MessageUpdated(message),
                    false => Change::Message(message),
                });
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn reaction(&mut self, event_id: &str, sender: &str, relation: &Value) -> Result<()> {
        let (target, key) = (text(&relation["event_id"]), text(&relation["key"]));
        if relation["rel_type"] != "m.annotation" || target.is_empty() || key.is_empty() {
            return Ok(());
        }
        let what = (target.to_string(), sender.to_string(), key.to_string());
        let private = &mut self.batch.private;
        private.push(write(REACTION, event_id, Some(&what))?);
        if sender == self.me {
            private.push(write(OURS, pair(target, key), Some(&event_id))?);
        }
        self.reactions.insert(event_id.into(), what);
        self.push(Change::Reacted {
            target: message_ref(target),
            actor: sender.into(),
            key: key.into(),
            added: true,
        });
        Ok(())
    }

    /// The server only passes on those that are allowed.
    fn redaction(&mut self, target: &str) -> Result<()> {
        let reaction = match self.reactions.remove(target) {
            Some(reaction) => Some(reaction),
            None => load(self.store, REACTION, target)?,
        };
        let Some((message, actor, key)) = reaction else {
            self.push(Change::Deleted(vec![message_ref(target)]));
            return Ok(());
        };
        let private = &mut self.batch.private;
        private.push(write::<()>(REACTION, target, None)?);
        if actor == self.me {
            private.push(write::<()>(OURS, pair(&message, &key), None)?);
        }
        self.push(Change::Reacted {
            target: message_ref(&message),
            actor,
            key,
            added: false,
        });
        Ok(())
    }

    /// Anybody can say to edit any message, so whose it is has to be known. Of
    /// one that isn't here, the server will know its last edit.
    fn edit(&mut self, id: &str, event: &Value, sender: &str) -> Result<()> {
        let target = text(&relation(event)["event_id"]);
        let author = match self.messages.get(target) {
            Some((author, _)) => Some(author.clone()),
            None => {
                let place = self.known(target)?;
                place
                    .filter(|place| place.conversation == id)
                    .and_then(|place| place.sender)
            }
        };
        if author.as_deref() != Some(sender) {
            return Ok(());
        }
        if let Some(content) = self.edited(event, sender)? {
            self.push(Change::Edited {
                target: message_ref(target),
                revision: self.time(event),
                content,
            });
        }
        Ok(())
    }

    fn edited(&self, edit: &Value, sender: &str) -> Result<Option<Content>> {
        let new = &edit["content"]["m.new_content"];
        if !new.is_object() {
            return Ok(None);
        }
        let event = serde_json::json!({ "type": edit["type"], "content": new });
        self.content(&event, sender)
    }

    /// What a message says. `None` for events that aren't any.
    fn content(&self, event: &Value, sender: &str) -> Result<Option<Content>> {
        let content = &event["content"];
        let notice = |kind: &str, detail: &str| Content {
            notice: Some(Notice {
                kind: kind.into(),
                detail: detail.into(),
                ..Notice::default()
            }),
            ..Content::default()
        };
        let unsupported = |kind: &str, words: &str| Content {
            unsupported: Some(kind.into()),
            ..Content::text(words)
        };
        let kind = text(&event["type"]);
        Ok(Some(match kind {
            "m.sticker" => Content {
                media: media(content, MediaKind::Sticker).into_iter().collect(),
                ..Content::default()
            },
            "m.room.message" => match text(&content["msgtype"]) {
                "m.image" => captioned(content, MediaKind::Photo),
                "m.video" => captioned(content, MediaKind::Video),
                "m.file" => captioned(content, MediaKind::File),
                "m.audio" => {
                    let voice = !content["org.matrix.msc3245.voice"].is_null()
                        || !content["m.voice"].is_null();
                    let kind = if voice {
                        MediaKind::Voice
                    } else {
                        MediaKind::Audio
                    };
                    captioned(content, kind)
                }
                "m.location" => unsupported("location", text(&content["body"])),
                "m.emote" => {
                    let mut said = words(content);
                    let start = format!("* {} ", self.name(sender)?);
                    for entity in &mut said.entities {
                        entity.start += start.len();
                        entity.end += start.len();
                    }
                    said.text.insert_str(0, &start);
                    said
                }
                // For comparing emoji, between apps that do so in a room.
                "m.key.verification.request" => return Ok(None),
                // Emptied by a server that didn't say why.
                "" => return Ok(None),
                _ => words(content),
            },
            "m.poll.start" | "org.matrix.msc3381.poll.start" => {
                let poll = [
                    &content["m.poll"],
                    &content["org.matrix.msc3381.poll.start"],
                ];
                let poll = poll.into_iter().find(|poll| poll.is_object());
                let question = &poll.unwrap_or(&Value::Null)["question"];
                let words = [
                    &question["m.text"][0]["body"],
                    &question["org.matrix.msc1767.text"],
                    &question["body"],
                ];
                let words = words.into_iter().find_map(|words| words.as_str());
                unsupported("poll", words.unwrap_or_default())
            }
            "m.call.invite" | "m.rtc.notification" => notice("call", ""),
            "m.room.name" if event["state_key"] == "" => notice("renamed", text(&content["name"])),
            "m.room.avatar" if event["state_key"] == "" => match text(&content["url"]) {
                "" => notice("photo_removed", ""),
                _ => notice("photo_changed", ""),
            },
            _ => return Ok(None),
        }))
    }

    /// Take in how far people have read, and who is writing. Says how far this
    /// account has: `Some(None)` if that is an event that isn't here.
    pub fn ephemeral(
        &mut self,
        id: &str,
        room: &Room,
        events: &Value,
    ) -> Result<(Option<Option<i64>>, Vec<String>)> {
        let (mut mine, mut typing) = (None, Vec::new());
        for event in events.as_array().into_iter().flatten() {
            match text(&event["type"]) {
                "m.typing" => {
                    let users = event["content"]["user_ids"].as_array();
                    let users = users.into_iter().flatten().filter_map(Value::as_str);
                    typing.extend(users.filter(|user| *user != self.me).map(str::to_string));
                }
                "m.receipt" => {
                    for (event_id, receipts) in event["content"].as_object().into_iter().flatten() {
                        let mut place = None;
                        for kind in ["m.read", "m.read.private"] {
                            for (user, receipt) in receipts[kind].as_object().into_iter().flatten()
                            {
                                // Reading a thread says nothing about the rest.
                                if !matches!(receipt["thread_id"].as_str(), None | Some("main")) {
                                    continue;
                                }
                                let place = match place {
                                    Some(place) => place,
                                    None => *place.insert(self.place(room, event_id)?),
                                };
                                if user == self.me {
                                    mine = mine.max(Some(place));
                                } else if let Some(position) = place {
                                    self.push(Change::Read {
                                        conversation: id.into(),
                                        reader: Some(user.clone()),
                                        position,
                                    });
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok((mine, typing))
    }
}

/// The words of a text message.
fn words(content: &Value) -> Content {
    let body = text(&content["body"]);
    let formatted = content["formatted_body"].as_str();
    let formatted = formatted.filter(|_| content["format"] == "org.matrix.custom.html");
    if let Some(read) = formatted.and_then(html::read)
        && !read.text.is_empty()
    {
        return read;
    }
    let mut content = Content::text(without_quote(body, content));
    drop_invalid_entities(&mut content);
    content
}

/// Answers used to begin with a quote of what they answer.
fn without_quote<'a>(body: &'a str, content: &Value) -> &'a str {
    let answers = !content["m.relates_to"]["m.in_reply_to"].is_null();
    if !answers || !(body.starts_with("> <@") || body.starts_with("> * <@")) {
        return body;
    }
    let mut rest = body;
    while rest.starts_with('>') {
        rest = rest.split_once('\n').map_or("", |(_, rest)| rest);
    }
    rest.trim_start_matches('\n')
}

fn captioned(content: &Value, kind: MediaKind) -> Content {
    let Some(media) = media(content, kind) else {
        return Content {
            unsupported: Some("expired".into()),
            ..Content::text(text(&content["body"]))
        };
    };
    // Without a name of its own, the words are the name.
    let has_words = content["filename"]
        .as_str()
        .is_some_and(|name| name != text(&content["body"]));
    let words = if has_words {
        words(content)
    } else {
        Content::default()
    };
    Content {
        media: vec![media],
        ..words
    }
}

fn media(content: &Value, kind: MediaKind) -> Option<Media> {
    let file = &content["file"];
    let source = match file["url"].as_str() {
        Some(url) => Source {
            url: url.into(),
            file: Some(file.clone()),
        },
        None => Source {
            url: content["url"].as_str()?.into(),
            file: None,
        },
    };
    let info = &content["info"];
    let number = |key: &str| info[key].as_f64().unwrap_or(0.0).max(0.0);
    let name = content["filename"].as_str().or(content["body"].as_str());
    let animated = kind == MediaKind::Photo && info["mimetype"] == "image/gif";
    Some(Media {
        kind: if animated { MediaKind::Animation } else { kind },
        source: serde_json::to_string(&source).ok()?,
        name: match kind {
            MediaKind::Sticker => String::new(),
            _ => name.unwrap_or_default().into(),
        },
        mime: text(&info["mimetype"]).into(),
        size: number("size") as i64,
        width: number("w") as i32,
        height: number("h") as i32,
        duration_ms: number("duration") as i64,
        spoiler: [
            &content["page.codeberg.everypizza.msc4193.spoiler"],
            &content["m.spoiler"],
        ]
        .into_iter()
        .any(|spoiler| *spoiler == true),
    })
}
