//! What is known of a room besides its messages, in the account's private
//! state.

use anyhow::Result;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::chat::model::{Capabilities, ConversationKind};
use crate::chat::store::{ChatStore, PrivateWrite};

/// By room.
pub(super) const ROOM: &str = "room";
/// Everybody in an encrypted room, once a message was sent there.
pub(super) const MEMBERS: &str = "members";
/// Whose reaction to what, by the reaction's own id.
pub(super) const REACTION: &str = "reaction";
/// The id of our reaction, by message and emoji.
pub(super) const OURS: &str = "our_reaction";
/// Edits to messages that aren't here, by room, message and sender.
pub(super) const EDITS: &str = "edit";
/// What each edit is of and who made it, by room and the edit's id.
pub(super) const EDITED: &str = "edited";
/// Messages that couldn't be opened, by the key's id and theirs.
pub(super) const WAITING: &str = "waiting";
/// Files that are on the server, by the send they are for. The store removes
/// one as its send is settled.
pub(super) const UPLOADED: &str = "uploaded";
/// Of the whole account, by name.
pub(super) const LISTS: &str = "lists";
pub(super) const DIRECT: &str = "direct";
pub(super) const MUTED: &str = "muted";
/// Those where only mentions are announced.
pub(super) const MENTIONS: &str = "mentions";
/// Invitations that wait for an answer, by room.
pub(super) const INVITES: &str = "invite";

/// How many events that aren't messages to remember the places of. What
/// somebody read last may be one.
const OTHERS: usize = 30;

pub(super) fn load<T: DeserializeOwned>(
    store: &ChatStore,
    space: &str,
    key: &str,
) -> Result<Option<T>> {
    let value = store.private(space, key)?;
    Ok(value
        .map(|value| serde_json::from_slice(&value))
        .transpose()?)
}

pub(super) fn write<T: Serialize>(
    space: &str,
    key: impl Into<String>,
    value: Option<&T>,
) -> Result<PrivateWrite> {
    Ok(PrivateWrite {
        space: space.into(),
        key: key.into(),
        value: value.map(serde_json::to_vec).transpose()?,
    })
}

/// No id has a line break in it.
pub(super) fn pair(first: &str, second: &str) -> String {
    format!("{first}\n{second}")
}

/// Messages strictly between the positions are missing, and `token` says where
/// to go on from towards the older ones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Missing {
    pub after: Option<i64>,
    pub before: i64,
    pub token: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Room {
    pub name: String,
    pub alias: String,
    /// Some of the others in it, to name it after.
    pub heroes: Vec<String>,
    pub members: i64,
    /// Holds other rooms, and no messages.
    pub space: bool,
    /// Which, by id, and what to sort them by.
    pub children: BTreeMap<String, String>,
    /// Whether this account is in it no longer.
    pub left: bool,
    /// How to encrypt, if it is encrypted. That can't be turned off again.
    pub encryption: Option<Value>,
    pub visibility: String,
    pub powers: Option<Value>,
    /// Those who may do anything, in rooms that have such.
    pub creators: Vec<String>,
    pub missing: Vec<Missing>,
    /// The last position given out by syncing.
    pub newest: Option<i64>,
    /// How far this account has read.
    pub read: Option<i64>,
    pub others: VecDeque<(String, i64)>,
}

impl Room {
    pub fn load(store: &ChatStore, id: &str) -> Result<Self> {
        Ok(load(store, ROOM, id)?.unwrap_or_default())
    }

    /// Take in a state event.
    pub fn state(&mut self, event: &Value) {
        let content = &event["content"];
        let text = |key: &str| content[key].as_str().unwrap_or_default().to_string();
        if event["type"] == "m.space.child"
            && let Some(child) = event["state_key"].as_str()
        {
            // Without servers that know it, it was taken out.
            if content["via"].as_array().is_some_and(|via| !via.is_empty()) {
                // Those without an order come last.
                let order = content["order"].as_str().unwrap_or("\u{7f}");
                self.children.insert(child.into(), order.into());
            } else {
                self.children.remove(child);
            }
            return;
        }
        // An empty key is that of all but members and children.
        if event["state_key"].as_str() != Some("") {
            return;
        }
        match event["type"].as_str().unwrap_or_default() {
            "m.room.name" => self.name = text("name"),
            "m.room.canonical_alias" => self.alias = text("alias"),
            "m.room.create" => {
                self.space = content["type"] == "m.space";
                self.creators.clear();
                let version = content["room_version"].as_str().unwrap_or("1");
                // The numbered ones before 12 have the creator in the levels.
                if version.parse().is_ok_and(|version: u32| version >= 12) {
                    let more = content["additional_creators"].as_array();
                    let more = more.into_iter().flatten();
                    let all = std::iter::once(&event["sender"]).chain(more);
                    let all = all.filter_map(|creator| creator.as_str().map(str::to_string));
                    self.creators.extend(all);
                }
            }
            "m.room.encryption" if content["algorithm"].is_string() => {
                self.encryption = Some(content.clone());
            }
            "m.room.history_visibility" => self.visibility = text("history_visibility"),
            "m.room.power_levels" => self.powers = Some(content.clone()),
            _ => {}
        }
    }

    pub fn summary(&mut self, summary: &Value) {
        if let Some(heroes) = summary["m.heroes"].as_array() {
            let heroes = heroes.iter().filter_map(|hero| hero.as_str());
            self.heroes = heroes.map(str::to_string).collect();
        }
        if let Some(joined) = summary["m.joined_member_count"].as_i64() {
            self.members = joined;
        }
    }

    fn power(&self, user: &str) -> i64 {
        if self.creators.iter().any(|creator| creator == user) {
            return i64::MAX;
        }
        let powers = self.powers.as_ref().unwrap_or(&Value::Null);
        let own = number(&powers["users"][user]);
        own.or(number(&powers["users_default"])).unwrap_or(0)
    }

    /// Whether somebody may address everyone at once.
    pub fn may_mention_all(&self, user: &str) -> bool {
        let powers = self.powers.as_ref().unwrap_or(&Value::Null);
        self.power(user) >= number(&powers["notifications"]["room"]).unwrap_or(50)
    }

    fn needed(&self, event: &str) -> i64 {
        let powers = self.powers.as_ref().unwrap_or(&Value::Null);
        let own = number(&powers["events"][event]);
        own.or(number(&powers["events_default"])).unwrap_or(0)
    }

    pub fn capabilities(&self, me: &str) -> Capabilities {
        let may = |event: &str| self.power(me) >= self.needed(event);
        let kind = match self.encryption {
            Some(_) => "m.room.encrypted",
            None => "m.room.message",
        };
        let powers = self.powers.as_ref().unwrap_or(&Value::Null);
        let redact = may("m.room.redaction");
        Capabilities {
            send: may(kind),
            send_media: may(kind),
            reply: may(kind),
            edit_own: may(kind),
            edit_always: false,
            delete_own: redact,
            delete_others: redact && self.power(me) >= number(&powers["redact"]).unwrap_or(50),
            delete_for_me: false,
            react: may("m.reaction"),
            threads: may(kind),
            start_threads: true,
            read_receipts: true,
            protected: false,
        }
    }

    /// Whose picture stands for a room that has none. `direct` is who the
    /// account's list of direct chats has for it.
    pub fn other_person<'a>(&'a self, me: &str, direct: Option<&'a String>) -> Option<&'a str> {
        let named = !self.name.is_empty() || !self.alias.is_empty();
        let mut others = self.heroes.iter().filter(|user| *user != me);
        match (direct, others.next(), others.next()) {
            (Some(user), ..) => Some(user),
            (None, Some(user), None) if !named && self.members <= 2 => Some(user),
            _ => None,
        }
    }

    pub fn kind(&self, direct: bool) -> ConversationKind {
        if direct {
            ConversationKind::Direct
        } else if self.needed("m.room.message") > self.default_power() && self.members > 2 {
            // Most in it can only read.
            ConversationKind::Channel
        } else {
            ConversationKind::Group
        }
    }

    fn default_power(&self) -> i64 {
        let powers = self.powers.as_ref().unwrap_or(&Value::Null);
        number(&powers["users_default"]).unwrap_or(0)
    }

    /// Remember where an event is that isn't stored as a message.
    pub fn note(&mut self, event: &str, position: i64) {
        self.others.push_back((event.into(), position));
        while self.others.len() > OTHERS {
            self.others.pop_front();
        }
    }

    pub fn noted(&self, event: &str) -> Option<i64> {
        let mut others = self.others.iter();
        others.find(|(id, _)| id == event).map(|(_, at)| *at)
    }
}

/// Levels were allowed to be text once.
fn number(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse().ok())
}

/// The rooms that are chats with one person, from the account's `m.direct`,
/// with who that is.
pub(super) fn direct_rooms(content: &Value) -> Vec<(String, String)> {
    let mut rooms = Vec::new();
    for (user, theirs) in content.as_object().into_iter().flatten() {
        for room in theirs.as_array().into_iter().flatten() {
            if let Some(room) = room.as_str() {
                rooms.push((room.to_string(), user.clone()));
            }
        }
    }
    rooms
}

fn silent(rule: &Value) -> bool {
    let actions = rule["actions"].as_array();
    rule["enabled"] != Value::Bool(false)
        && actions.is_some_and(|all| !all.iter().any(|action| action == "notify"))
}

/// The room that an override rule keeps silent. Only one that is about nothing
/// but the room.
pub(super) fn muted_by(rule: &Value) -> Option<&str> {
    let [condition] = rule["conditions"].as_array()?.as_slice() else {
        return None;
    };
    let is_room = condition["kind"] == "event_match" && condition["key"] == "room_id";
    condition["pattern"]
        .as_str()
        .filter(|_| is_room && silent(rule))
}

/// The rooms whose messages aren't to be announced, and those where only
/// mentions are, from the account's `m.push_rules`.
pub(super) fn muted_rooms(content: &Value) -> (BTreeSet<String>, BTreeSet<String>) {
    let rules = |kind: &str| {
        content["global"][kind]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let muting = rules("override");
    let muted: BTreeSet<String> = muting
        .iter()
        .filter_map(|rule| Some(muted_by(rule)?.to_string()))
        .collect();
    // The rules about mentions come before these.
    let mut mentions = BTreeSet::new();
    for rule in rules("room").iter().filter(|rule| silent(rule)) {
        let room = rule["rule_id"].as_str().map(str::to_string);
        mentions.extend(room.filter(|room| !muted.contains(room)));
    }
    (muted, mentions)
}
