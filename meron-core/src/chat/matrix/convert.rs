//! From a room's events to changes in Meron's terms.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::crypto::gets_keys;
use super::html;
use super::join::Invitation;
use super::room::*;
use crate::chat::adapter::{ChangeBatch, RecoveryJob};
use crate::chat::model::*;
use crate::chat::store::{ChatStore, MessagePlace};
use crate::chat::text::{drop_invalid_entities, first_link, has_link};

/// Positions are times in microseconds, moved where the servers' clocks
/// disagree with the order they give.
const PER_MS: i64 = 1000;
/// Where messages are missing, room is left for them.
const ROOM_FOR_MISSING: i64 = 1_000_000;
/// How far ahead a sender's clock may be.
const AHEAD: i64 = 24 * 60 * 60 * 1000;

/// Marks events that came encrypted, once they are open.
pub(super) const WAS_CLOSED: &str = "meron.was_closed";

/// Asks the backup for a key, by its id.
pub(super) const KEY_JOB: &str = "key";
/// Of jobs to find out what a message says without an edit that is gone.
pub(super) const EDIT_JOB: &str = "edit";

/// A message that couldn't be opened, for when its key comes.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Waiting {
    pub room: String,
    pub position: i64,
    pub event: Value,
}

/// What a preview says of its picture's size may be wrong.
const LARGEST_PREVIEW: u64 = 10 << 20;

/// Where a file is, and how to open it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Source {
    pub url: String,
    /// All that an encrypted one's event says of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Value>,
    /// How large it may be, for one that is fetched without being asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<u64>,
}

/// Within its room: nobody there has a say over what is in another, even if
/// they name it.
pub(super) fn message_ref(room: &str, event: &str) -> RemoteRef {
    RemoteRef::new(room, event)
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
    /// As it was before this batch.
    was_direct: BTreeMap<String, String>,
    names: HashMap<String, String>,
    /// The messages of this batch, by room and id, with who sent them where.
    messages: HashMap<String, (String, i64)>,
    reactions: HashMap<String, (String, String, String)>,
    /// Edits of this batch to messages that aren't here.
    edits: HashMap<String, Value>,
    /// What all edits of this batch are of, and who made them.
    edited: HashMap<String, (String, String)>,
    /// What this batch deletes, by room and id.
    gone: BTreeSet<String>,
    /// Rooms as this batch leaves them, or as they are while it is made.
    rooms: BTreeMap<String, Room>,
    /// Whether spaces may have other rooms in them now.
    pub regroup: bool,
}

impl<'a> Converter<'a> {
    pub fn new(store: &'a ChatStore, me: &'a str, now: i64) -> Result<Self> {
        let direct: BTreeMap<_, _> = load(store, LISTS, DIRECT)?.unwrap_or_default();
        Ok(Self {
            me,
            store,
            now,
            batch: ChangeBatch::default(),
            backup: false,
            was_direct: direct.clone(),
            direct,
            names: HashMap::new(),
            messages: HashMap::new(),
            reactions: HashMap::new(),
            edits: HashMap::new(),
            edited: HashMap::new(),
            gone: BTreeSet::new(),
            rooms: BTreeMap::new(),
            regroup: false,
        })
    }

    pub fn push(&mut self, change: Change) {
        self.batch.changes.push(change);
    }

    pub fn keep(&mut self, id: &str, room: &Room) -> Result<()> {
        self.batch.private.push(write(ROOM, id, Some(room))?);
        self.note_room(id, room);
        Ok(())
    }

    /// Have the room's events judged by how it is now.
    pub fn note_room(&mut self, id: &str, room: &Room) {
        self.rooms.insert(id.into(), room.clone());
    }

    /// Say anew which rooms are in which space, with those of spaces in it.
    pub fn spaces(&mut self) -> Result<()> {
        let mut all = BTreeMap::new();
        for (id, room) in self.store.private_all(ROOM)? {
            all.insert(id, serde_json::from_slice::<Room>(&room)?);
        }
        all.extend(self.rooms.clone());
        for (id, room) in all.iter().filter(|(_, room)| room.space) {
            if room.left {
                self.push(Change::ContainerRemoved(id.clone()));
                continue;
            }
            let (mut rooms, mut seen) = (Vec::new(), BTreeSet::from([id.clone()]));
            inside(&all, id, &mut seen, &mut rooms);
            let title = [&room.name, &room.alias, id];
            let title = title.into_iter().find(|name| !name.is_empty());
            self.push(Change::Container(Container {
                remote_id: id.clone(),
                kind: "space".into(),
                title: title.cloned().unwrap_or_default(),
                conversations: rooms,
            }));
        }
        Ok(())
    }

    /// This account was invited to a room.
    pub fn invited(&mut self, id: &str, events: &Value) -> Result<()> {
        let (mut room, mut invitation) = (Room::default(), Invitation::default());
        for event in events.as_array().into_iter().flatten() {
            room.state(event);
            self.named(event);
            if event["type"] == "m.room.member" && event["state_key"] == self.me {
                invitation.from = text(&event["sender"]).into();
                invitation.direct = event["content"]["is_direct"] == true;
            }
        }
        if invitation.from.is_empty() {
            // Somebody did, or it wouldn't be here.
            invitation.from = id.into();
        } else {
            room.heroes = vec![invitation.from.clone()];
            room.members = 2;
        }
        self.batch
            .private
            .push(write(INVITES, id, Some(&invitation))?);
        let patch = ConversationPatch {
            kind: Some(room.kind(invitation.direct)),
            title: Some(self.title(id, &room)?),
            joined: Some(false),
            invited_by: Some(invitation.from),
            ..ConversationPatch::new(id)
        };
        self.push(Change::Conversation(patch));
        Ok(())
    }

    /// There is no invitation to answer any more.
    pub fn uninvited(&mut self, id: &str) -> Result<()> {
        self.batch.private.push(write::<()>(INVITES, id, None)?);
        self.push(Change::InvitationEnded(id.into()));
        Ok(())
    }

    fn known(&self, room: &str, event: &str) -> Result<Option<MessagePlace>> {
        self.store.find_message(&message_ref(room, event))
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
                    let mut rooms = old;
                    rooms.extend(self.direct.clone());
                    for id in rooms.keys() {
                        self.other_person(id, &Room::load(self.store, id)?)?;
                    }
                }
                "m.push_rules" => {
                    let (muted, mentions) = muted_rooms(content);
                    for (list, new) in [(MUTED, muted), (MENTIONS, mentions)] {
                        let old = load::<BTreeSet<String>>(self.store, LISTS, list)?;
                        for room in new.symmetric_difference(&old.unwrap_or_default()) {
                            let patch = announced(room, list, new.contains(room));
                            self.batch.changes.push(Change::ConversationUpdated(patch));
                        }
                        self.batch.private.push(write(LISTS, list, Some(&new))?);
                    }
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
            invited_by: Some(String::new()),
            ..self.describe(id, room)?
        };
        self.push(Change::Conversation(patch));
        self.other_person(id, room)
    }

    /// Have a room's picture looked up again if it was that of somebody else
    /// than it would be now.
    fn other_person(&mut self, id: &str, room: &Room) -> Result<()> {
        if self.store.asked_picture(id)?.is_none() {
            return Ok(());
        }
        let before = Room::load(self.store, id)?;
        let before = before.other_person(self.me, self.was_direct.get(id));
        if before != room.other_person(self.me, self.direct.get(id)) {
            self.push(Change::Picture {
                of: id.into(),
                source: None,
            });
        }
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

    /// Take in who people in a room are.
    pub fn member(&mut self, id: &str, room: &Room, event: &Value) -> Result<()> {
        self.named(event);
        // Somebody else wrote what an invitation says of them.
        if event["type"] != "m.room.member" || event["content"]["membership"] != "join" {
            return Ok(());
        }
        let Some(user) = event["state_key"].as_str() else {
            return Ok(());
        };
        let url = picture_url(&event["content"]["avatar_url"]);
        // A chat without a picture shows that of the other person.
        if room.other_person(self.me, self.direct.get(id)) == Some(user)
            && match self.store.asked_picture(id)? {
                Some(shown) => shown != url,
                // It may be being looked up right now.
                None => {
                    self.store.picture_source(id)?.0.is_none()
                        && self.store.picture_source(user)?.0.as_ref() != Some(&url)
                }
            }
        {
            self.push(Change::Picture {
                of: id.into(),
                source: None,
            });
        }
        self.push(Change::Picture {
            of: user.into(),
            source: Some(url),
        });
        Ok(())
    }

    /// Take in what people are called.
    fn named(&mut self, event: &Value) {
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

    /// Take in what a room looks like. Without a picture of its own, it may be
    /// that of the other person: the adapter finds out when asked.
    pub fn room_picture(&mut self, id: &str, event: &Value) {
        if event["type"] == "m.room.avatar" && event["state_key"] == "" {
            let url = picture_url(&event["content"]["url"]);
            self.push(Change::Picture {
                of: id.into(),
                source: Some(url).filter(|url| !url.is_empty()),
            });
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

    /// Where an event would be if all clocks agreed.
    pub fn position_of(&self, event: &Value) -> i64 {
        self.time(event) * PER_MS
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
    pub fn place(&self, id: &str, room: &Room, event: &str) -> Result<Option<i64>> {
        if let Some((_, position)) = self.messages.get(&pair(id, event)) {
            return Ok(Some(*position));
        }
        if let Some(position) = room.noted(event) {
            return Ok(Some(position));
        }
        let place = self.known(id, event)?;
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

    /// A message that has no key yet. Says whether it is one, and no edit.
    pub fn closed(
        &mut self,
        id: &str,
        event: &Value,
        position: i64,
        session: &str,
    ) -> Result<bool> {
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
        if relation(event)["rel_type"] == "m.replace" {
            self.note_edit(id, event)?;
            return Ok(false);
        }
        let mut message = self.message(id, event, position, Content::default());
        message.undecryptable = true;
        self.push(Change::Message(message));
        Ok(true)
    }

    /// What was shown as one that has no key yet is something else.
    pub fn no_message(&mut self, id: &str, closed: &Value) {
        if relation(closed)["rel_type"] != "m.replace" {
            let event_id = text(&closed["event_id"]);
            self.push(Change::Deleted(vec![message_ref(id, event_id)]));
        }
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
            .insert(pair(id, event_id), (sender.into(), position));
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
        let mentions_me = !outgoing && self.mentioned(id, event, sender, &content);
        let txn = event["unsigned"]["transaction_id"].as_str();
        RemoteMessage {
            refs: vec![message_ref(id, event_id)],
            txn: txn.filter(|_| outgoing).map(str::to_string),
            sender: Some(sender.into()),
            outgoing,
            mentions_me,
            thread: thread.clone(),
            reply_to: answered.map(|answered| message_ref(id, answered)),
            ..RemoteMessage::new(id, position, self.time(event), content)
        }
    }

    fn mentioned(&self, id: &str, event: &Value, sender: &str, content: &Content) -> bool {
        let mentions = &event["content"]["m.mentions"];
        if !mentions.is_object() {
            // From before apps said so.
            let me = |entity: &Entity| matches!(&entity.kind, EntityKind::Mention { actor } if actor == self.me);
            return content.entities.iter().any(me) || content.text.contains(self.me);
        }
        let users = mentions["user_ids"].as_array();
        users.is_some_and(|users| users.iter().any(|user| user == self.me))
            || mentions["room"] == true
                && match self.rooms.get(id) {
                    Some(room) => room.may_mention_all(sender),
                    None => {
                        let room = Room::load(self.store, id);
                        room.is_ok_and(|room| room.may_mention_all(sender))
                    }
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
            self.push(Change::Deleted(vec![message_ref(id, event_id)]));
            return Ok(false);
        }
        let content = &event["content"];
        match text(&event["type"]) {
            "m.reaction" => self.reaction(id, event_id, sender, relation(event))?,
            "m.room.redaction" => {
                let target = event["redacts"].as_str().or(content["redacts"].as_str());
                if let Some(target) = target {
                    self.redaction(id, target, self.time(event))?;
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
                let bundled = &event["unsigned"]["m.relations"]["m.replace"];
                let bundled = Some(bundled.clone());
                let name = pair(&pair(id, event_id), sender);
                let waiting = self.waiting_edit(&name)?;
                if waiting.is_some() {
                    self.edits.remove(&name);
                    self.batch.private.push(write::<()>(EDITS, name, None)?);
                }
                for edit in [bundled, waiting].into_iter().flatten() {
                    let revision = self.time(&edit);
                    if edit["sender"] != event["sender"]
                        || message.edited && revision < message.revision
                    {
                        continue;
                    }
                    let Some(content) = self.edited(&edit, sender)? else {
                        continue;
                    };
                    let old = std::mem::replace(&mut message.content, content);
                    if message.content.media.is_empty() {
                        message.content.media = old.media;
                    }
                    self.note_edit(id, &edit)?;
                    message.revision = revision;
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

    fn reaction(&mut self, id: &str, event_id: &str, sender: &str, relation: &Value) -> Result<()> {
        let (target, key) = (text(&relation["event_id"]), text(&relation["key"]));
        if relation["rel_type"] != "m.annotation" || target.is_empty() || key.is_empty() {
            return Ok(());
        }
        let what = (target.to_string(), sender.to_string(), key.to_string());
        let private = &mut self.batch.private;
        private.push(write(REACTION, pair(id, event_id), Some(&what))?);
        if sender == self.me {
            private.push(write(OURS, pair(target, key), Some(&event_id))?);
        }
        self.reactions.insert(pair(id, event_id), what);
        self.push(Change::Reacted {
            target: message_ref(id, target),
            actor: sender.into(),
            key: key.into(),
            added: true,
        });
        Ok(())
    }

    /// The server only passes on those that are allowed, or whose target it
    /// doesn't know in this room.
    fn redaction(&mut self, id: &str, target: &str, revision: i64) -> Result<()> {
        let name = pair(id, target);
        let reaction = match self.reactions.remove(&name) {
            Some(reaction) => Some(reaction),
            None => load(self.store, REACTION, &name)?,
        };
        let Some((message, actor, key)) = reaction else {
            self.push(Change::Deleted(vec![message_ref(id, target)]));
            let edit = match self.edited.remove(&name) {
                Some(edit) => Some(edit),
                None => load(self.store, EDITED, &name)?,
            };
            if let Some((message, sender)) = edit {
                self.batch.private.push(write::<()>(EDITED, &*name, None)?);
                self.edit_is_gone(id, target, &message, &sender, revision)?;
            }
            // It may have been what gave the room its picture.
            let message = self.store.message_id(&message_ref(id, target))?;
            let message = message.map(|id| self.store.message(id)).transpose()?;
            let written = message
                .flatten()
                .is_some_and(|m| m.content.notice.is_none());
            if !written {
                self.push(Change::Picture {
                    of: id.into(),
                    source: None,
                });
            }
            self.gone.insert(name);
            return Ok(());
        };
        let private = &mut self.batch.private;
        private.push(write::<()>(REACTION, name, None)?);
        if actor == self.me {
            private.push(write::<()>(OURS, pair(&message, &key), None)?);
        }
        self.push(Change::Reacted {
            target: message_ref(id, &message),
            actor,
            key,
            added: false,
        });
        Ok(())
    }

    /// Anybody can say to edit any message, so whose it is has to be known.
    /// Until it is, the newest of each sender is kept: the server adds the last
    /// edit to a message, but not in a way that can be read if it is encrypted.
    fn edit(&mut self, id: &str, event: &Value, sender: &str) -> Result<()> {
        let target = text(&relation(event)["event_id"]);
        let event_id = text(&event["event_id"]);
        // One that was closed may only be opened after it was deleted.
        if self.gone.contains(&pair(id, event_id))
            || self.store.is_deleted(&message_ref(id, event_id))?
        {
            return Ok(());
        }
        self.note_edit(id, event)?;
        let author = match self.messages.get(&pair(id, target)) {
            Some((author, _)) => Some(author.clone()),
            None => self.known(id, target)?.and_then(|place| place.sender),
        };
        let Some(author) = author else {
            let name = pair(&pair(id, target), sender);
            let old = self.waiting_edit(&name)?;
            if old.is_none_or(|old| self.time(&old) <= self.time(event)) {
                let write = write(EDITS, &*name, Some(event))?;
                self.batch.private.push(write);
                self.edits.insert(name, event.clone());
            }
            return Ok(());
        };
        if author != sender {
            return Ok(());
        }
        if let Some(content) = self.edited(event, sender)? {
            self.push(Change::Edited {
                target: message_ref(id, target),
                revision: self.time(event),
                content,
            });
        }
        Ok(())
    }

    fn note_edit(&mut self, id: &str, edit: &Value) -> Result<()> {
        let name = pair(id, text(&edit["event_id"]));
        let what = (
            text(&relation(edit)["event_id"]).to_string(),
            text(&edit["sender"]).to_string(),
        );
        let write = write(EDITED, &*name, Some(&what))?;
        self.batch.private.push(write);
        self.edited.insert(name, what);
        Ok(())
    }

    /// An edit was deleted, and only the server knows what `message` says now.
    fn edit_is_gone(
        &mut self,
        id: &str,
        edit: &str,
        message: &str,
        sender: &str,
        revision: i64,
    ) -> Result<()> {
        let name = pair(&pair(id, message), sender);
        if self
            .waiting_edit(&name)?
            .is_some_and(|waiting| waiting["event_id"] == edit)
        {
            self.edits.remove(&name);
            self.batch.private.push(write::<()>(EDITS, name, None)?);
        }
        self.batch.jobs.push(RecoveryJob {
            key: pair(EDIT_JOB, &pair(id, message)),
            payload: serde_json::to_vec(&(id, message, revision))?,
        });
        Ok(())
    }

    /// Have a message say what it does by the last of its edits, all of which
    /// are among `events` with the message itself.
    pub fn restored(
        &mut self,
        id: &str,
        target: &str,
        events: &[Value],
        revision: i64,
    ) -> Result<()> {
        let original = events.iter().find(|event| event["event_id"] == target);
        let Some(original) =
            original.filter(|event| event["unsigned"]["redacted_because"].is_null())
        else {
            return Ok(());
        };
        let sender = text(&original["sender"]);
        let mut newest = None;
        for edit in events {
            let time = self.time(edit);
            if relation(edit)["rel_type"] == "m.replace"
                && edit["sender"] == original["sender"]
                && newest.as_ref().is_none_or(|(newest, _)| *newest < time)
                && let Some(content) = self.edited(edit, sender)?
            {
                newest = Some((time, content));
            }
        }
        let content = match newest {
            Some((_, content)) => Some(content),
            None => self.content(original, sender)?,
        };
        if let Some(content) = content {
            self.push(Change::Edited {
                target: message_ref(id, target),
                revision,
                content,
            });
        }
        Ok(())
    }

    fn waiting_edit(&self, name: &str) -> Result<Option<Value>> {
        match self.edits.get(name) {
            Some(edit) => Ok(Some(edit.clone())),
            None => load(self.store, EDITS, name),
        }
    }

    fn edited(&self, edit: &Value, sender: &str) -> Result<Option<Content>> {
        let new = &edit["content"]["m.new_content"];
        if !new.is_object() {
            return Ok(None);
        }
        let event = serde_json::json!({ "type": edit["type"], "content": new });
        let mut event = event;
        event[WAS_CLOSED] = edit[WAS_CLOSED].clone();
        self.content(&event, sender)
    }

    /// What a message says. `None` for events that aren't any.
    fn content(&self, event: &Value, sender: &str) -> Result<Option<Content>> {
        let mut content = self.read(event, sender)?;
        // The server isn't to know, so it can't be asked about the link.
        if event[WAS_CLOSED] == true
            && let Some(content) = &mut content
            && content.preview.is_none()
        {
            content.preview = first_link(content).map(LinkPreview::nothing);
        }
        Ok(content)
    }

    fn read(&self, event: &Value, sender: &str) -> Result<Option<Content>> {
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
                                    None => *place.insert(self.place(id, room, event_id)?),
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

/// Whether to announce what is written in a room, by the list it is on.
pub(super) fn announced(room: &str, list: &str, listed: bool) -> ConversationPatch {
    let patch = ConversationPatch::new(room);
    match list {
        MUTED => ConversationPatch {
            muted_until: Some(if listed { i64::MAX } else { 0 }),
            ..patch
        },
        _ => ConversationPatch {
            mentions_only: Some(listed),
            ..patch
        },
    }
}

/// The rooms in a space that this account is in, in order. Spaces can be in
/// one another, even in a circle.
fn inside(
    all: &BTreeMap<String, Room>,
    space: &str,
    seen: &mut BTreeSet<String>,
    rooms: &mut Vec<String>,
) {
    let Some(room) = all.get(space) else { return };
    let mut children: Vec<_> = room.children.iter().collect();
    children.sort_by_key(|(id, order)| (*order, *id));
    for (id, _) in children {
        if let Some(child) = all.get(id)
            && !child.left
            && seen.insert(id.clone())
        {
            if child.space {
                inside(all, id, seen, rooms);
            } else {
                rooms.push(id.clone());
            }
        }
    }
}

/// Where a picture is. Empty for anything that isn't on a Matrix server.
pub(super) fn picture_url(url: &Value) -> String {
    let url = text(url);
    let place = url.strip_prefix("mxc://");
    match place.and_then(|place| place.split_once('/')) {
        Some((server, id)) if !server.is_empty() && !id.is_empty() => url.into(),
        _ => String::new(),
    }
}

/// What a page says of itself, as a server or a sender's app read it.
pub(super) fn link_preview(url: &str, page: &Value) -> LinkPreview {
    let words = |key: &str| text(&page[key]).trim().to_string();
    let number = |keys: [&str; 2]| {
        let found = keys.iter().find_map(|key| match &page[*key] {
            Value::String(number) => number.parse().ok(),
            number => number.as_f64(),
        });
        found.unwrap_or(0.0).max(0.0)
    };
    let file = &page["beeper:image:encryption"];
    let place = match picture_url(&file["url"]) {
        url if url.is_empty() => picture_url(&page["og:image"]),
        url => url,
    };
    let source = Source {
        url: place,
        file: file.is_object().then(|| file.clone()),
        most: Some(LARGEST_PREVIEW),
    };
    let picture = match serde_json::to_string(&source) {
        Ok(written) if !source.url.is_empty() => Some(Media {
            kind: MediaKind::Photo,
            source: written,
            name: String::new(),
            mime: Some(words("og:image:type"))
                .filter(|mime| !mime.is_empty())
                .unwrap_or_else(|| "image/jpeg".into()),
            size: number(["matrix:image:size", "og:image:size"]) as i64,
            width: number(["og:image:width", "og:image:w"]) as i32,
            height: number(["og:image:height", "og:image:h"]) as i32,
            duration_ms: 0,
            spoiler: false,
        }),
        _ => None,
    };
    LinkPreview {
        url: url.into(),
        site: words("og:site_name"),
        title: words("og:title"),
        description: words("og:description"),
        picture,
        pending: false,
    }
}

/// What the sender's app found behind a link, if it says. An empty list says
/// that there is to be no preview.
fn sent_preview(content: &Value, words: &Content) -> Option<LinkPreview> {
    let previews = content["com.beeper.linkpreviews"].as_array()?;
    let found = previews.iter().find_map(|preview| {
        let url = [&preview["matched_url"], &preview["og:url"]];
        let url = url.into_iter().find_map(|url| url.as_str())?;
        // The sender's word: it has to be about what is there to see.
        has_link(words, url).then(|| link_preview(url, preview))
    });
    found.or_else(|| first_link(words).map(LinkPreview::nothing))
}

fn words(content: &Value) -> Content {
    let mut words = plain_words(content);
    words.preview = sent_preview(content, &words);
    words
}

/// The words of a text message.
fn plain_words(content: &Value) -> Content {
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
            most: None,
        },
        None => Source {
            url: content["url"].as_str()?.into(),
            file: None,
            most: None,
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
