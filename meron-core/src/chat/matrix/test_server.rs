//! A homeserver in memory, with somebody on it who writes to Meron. Keys are
//! real: both sides use the library.

use anyhow::{Result, bail};
use async_trait::async_trait;
use matrix_sdk_crypto::OlmMachine;
use matrix_sdk_crypto::store::types::BackupDecryptionKey;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::Notify;

use super::convert::message_ref;
use super::crypto::{Crypto, Opened};
use super::http::{Answer, Body, Client, Network, Request, path};
use super::keys::Keys;
use super::room::{Room, write};
use super::{MatrixAdapter, ONE, SESSION, Session};
use crate::chat::adapter::ChatAdapter;
use crate::chat::conformance::{Account, Contents, KEY, SendFault, TestService};
use crate::chat::model::RemoteRef;
use crate::chat::store::ChatStore;

pub const ME: &str = "@me:example.org";
pub const ALICE: &str = "@alice:example.org";
/// Whom servers have never heard of.
pub const NOBODY: &str = "@nobody:example.org";
pub const DEVICE: &str = "MERON";
pub const ROOM: &str = "!room:example.org";
pub const LOBBY: &str = "!lobby:example.org";
pub const BASE: &str = "https://matrix.example.org";
/// The time between events, more than what is left for missing ones.
const STEP: i64 = 3_000;

#[derive(Default)]
pub struct State {
    /// Everything that happens has a number.
    seq: u64,
    pub rooms: BTreeMap<String, Vec<Event>>,
    /// Who was said to be writing where, as asked.
    pub typed: Vec<(String, Value)>,
    /// Syncs no longer have events up to here.
    floor: u64,
    pub fault: Option<SendFault>,
    /// By the send's name.
    sent: HashMap<String, String>,
    /// What encrypted messages say, by id.
    plain: HashMap<String, String>,
    to_device: Vec<(u64, String, Value)>,
    pub devices: BTreeMap<String, Map<String, Value>>,
    one_time: HashMap<String, BTreeMap<String, Value>>,
    /// Cross-signing keys, by kind and user.
    pub signing: BTreeMap<String, Map<String, Value>>,
    changed: Vec<(u64, String)>,
    pub account_data: BTreeMap<String, (u64, Value)>,
    room_data: Vec<(u64, String, &'static str, Value)>,
    pub backup: Option<Value>,
    pub backed_up: BTreeMap<(String, String), Value>,
    pub media: BTreeMap<String, Vec<u8>>,
    pub avatar: Option<String>,
    /// Of others.
    pub avatars: BTreeMap<String, String>,
    /// What the server finds behind links.
    pub pages: BTreeMap<String, Value>,
    /// What was asked, but for syncs.
    pub requests: Vec<(String, Value)>,
    pub signed_out: bool,
    pub password_only: bool,
    /// The next time somebody's name is asked for.
    pub profile_is_down: bool,
    /// The first upload has the lobby encrypted before it is done.
    pub encrypts_meanwhile: bool,
    pub unread: i64,
    /// Rooms this account was invited to, with what it is told of them.
    pub invites: BTreeMap<String, (u64, Vec<Value>)>,
}

#[derive(Clone)]
pub struct Event {
    seq: u64,
    pub event: Value,
    pub redacted: bool,
}

pub struct Server {
    state: Mutex<State>,
    news: Notify,
    encrypted: bool,
    alice: Alice,
}

struct Alice {
    _account: Account,
    crypto: tokio::sync::Mutex<Crypto>,
}

/// Nothing here waits for anything. Tokio would have it pause now and then for
/// others, which can't be while it blocks the thread.
pub fn now<T>(future: impl Future<Output = T>) -> T {
    futures::executor::block_on(tokio::task::unconstrained(future))
}

fn error(status: u16, code: &str) -> (u16, Value) {
    (
        status,
        json!({ "errcode": code, "error": format!("no: {code}") }),
    )
}

fn message(text: &str) -> Value {
    json!({ "msgtype": "m.text", "body": text })
}

impl Server {
    pub fn new(encrypted: bool) -> Arc<Self> {
        let account = Account::new();
        let keys = Arc::new(Keys::new(account.open()));
        let builder = matrix_sdk_crypto::OlmMachineBuilder::new(
            <&ruma::UserId>::try_from(ALICE).unwrap(),
            "PHONE".into(),
        );
        let machine: OlmMachine = now(builder.with_crypto_store(keys.clone()).build()).unwrap();
        let server = Arc::new(Self {
            state: Mutex::default(),
            news: Notify::new(),
            encrypted,
            alice: Alice {
                _account: account,
                crypto: tokio::sync::Mutex::new(Crypto { keys, machine }),
            },
        });
        for room in [ROOM, LOBBY] {
            server.create_room(room, room == ROOM && encrypted);
        }
        if encrypted {
            now(async {
                server.start_backup().await;
                server.alice_syncs(&*server.alice.crypto.lock().await).await;
            });
        }
        server
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub fn create_room(&self, room: &str, encrypted: bool) {
        self.set(
            room,
            ALICE,
            "m.room.create",
            "",
            json!({ "room_version": "11" }),
        );
        for (user, name) in [(ALICE, "Alice"), (ME, "Me")] {
            let content = json!({ "membership": "join", "displayname": name });
            self.set(room, user, "m.room.member", user, content);
        }
        if encrypted {
            let content = json!({ "algorithm": "m.megolm.v1.aes-sha2" });
            self.set(room, ALICE, "m.room.encryption", "", content);
        }
    }

    /// The account's keys are backed up, as another device of its would.
    async fn start_backup(self: &Arc<Self>) {
        let key = BackupDecryptionKey::new();
        let public = key.megolm_v1_public_key();
        let info = json!({
            "algorithm": "m.megolm_backup.v1.curve25519-aes-sha2",
            "auth_data": { "public_key": public.to_base64(), "signatures": {} },
            "version": "1", "etag": "0", "count": 0,
        });
        self.state().backup = Some(info);
        public.set_version("1".into());
        let crypto = self.alice.crypto.lock().await;
        let backup = crypto.machine.backup_machine();
        backup.enable_backup_v1(public).await.unwrap();
        let version = Some("1".to_string());
        backup
            .save_decryption_key(Some(key), version)
            .await
            .unwrap();
    }

    /// What opens the backup.
    pub fn backup_secret(&self) -> String {
        now(async {
            let crypto = self.alice.crypto.lock().await;
            let backup = crypto.machine.backup_machine();
            let known = backup.get_backup_keys().await.unwrap();
            known.decryption_key.unwrap().to_base64()
        })
    }

    /// As when somebody signs in to it: others look again.
    pub fn change_devices(&self, user: &str, devices: Option<Map<String, Value>>) {
        let mut state = self.state();
        match devices {
            Some(devices) => state.devices.insert(user.into(), devices),
            None => state.devices.remove(user),
        };
        state.seq += 1;
        let change = (state.seq, user.to_string());
        state.changed.push(change);
    }

    pub(super) fn client(self: &Arc<Self>, token: &str) -> Client {
        Client {
            network: self.clone(),
            base: BASE.into(),
            token: Some(token.into()),
        }
    }

    pub fn matrix_adapter(self: &Arc<Self>, store: &Arc<ChatStore>) -> MatrixAdapter {
        MatrixAdapter::with_network(store.clone(), self.clone())
    }

    fn happened(&self) {
        self.news.notify_waiters();
    }

    /// Something happens in a room. Returns its id.
    pub fn post(&self, room: &str, sender: &str, kind: &str, content: Value) -> String {
        self.add(room, sender, kind, None, content)
    }

    pub fn set(&self, room: &str, sender: &str, kind: &str, key: &str, content: Value) -> String {
        self.add(room, sender, kind, Some(key), content)
    }

    fn add(
        &self,
        room: &str,
        sender: &str,
        kind: &str,
        key: Option<&str>,
        content: Value,
    ) -> String {
        let id = {
            let mut state = self.state();
            state.seq += 1;
            let seq = state.seq;
            let id = format!("$e{seq}");
            let mut event = json!({
                "event_id": id, "sender": sender, "type": kind, "content": content,
                "origin_server_ts": 1_700_000_000_000 + seq as i64 * STEP,
                "unsigned": {},
            });
            if let Some(key) = key {
                event["state_key"] = json!(key);
            }
            let events = state.rooms.entry(room.into()).or_default();
            events.push(Event {
                seq,
                event,
                redacted: false,
            });
            id
        };
        self.happened();
        id
    }

    /// Alice writes, encrypted where that is on.
    pub fn alice_says(self: &Arc<Self>, room: &str, content: Value) -> String {
        self.alice_sends(room, "m.room.message", content)
    }

    pub fn alice_sends(self: &Arc<Self>, room: &str, kind: &str, content: Value) -> String {
        if !self.encrypted || room != ROOM {
            return self.post(room, ALICE, kind, content);
        }
        now(async {
            let client = self.client(ALICE);
            let crypto = self.alice.crypto.lock().await;
            self.alice_syncs(&crypto).await;
            let mut settings = Room::default();
            settings.encryption = Some(json!({ "algorithm": "m.megolm.v1.aes-sha2" }));
            let members = [ME.to_string(), ALICE.to_string()].into();
            let mut closed = crypto
                .close(&client, room, &settings, &members, kind, &content)
                .await
                .unwrap();
            if !content["m.relates_to"].is_null() {
                closed["m.relates_to"] = content["m.relates_to"].clone();
            }
            crypto.back_up(&self.client(ME)).await.unwrap();
            let id = self.post(room, ALICE, "m.room.encrypted", closed);
            let text = content["body"].as_str().unwrap_or_default();
            self.state().plain.insert(id.clone(), text.into());
            id
        })
    }

    async fn alice_syncs(self: &Arc<Self>, crypto: &Crypto) {
        let client = self.client(ALICE);
        let from = path(&["sync"]);
        let answer = client.get(&format!("{from}?timeout=0")).await.unwrap();
        // She has been told everything up to here.
        self.state()
            .to_device
            .retain(|(_, to, _)| !to.starts_with(ALICE));
        crypto.receive(&answer).await.unwrap();
        crypto.settle(&client).await.unwrap();
    }

    /// What an event says to Alice.
    pub fn alice_reads(self: &Arc<Self>, room: &str, event: &Value) -> Option<Value> {
        now(async {
            let crypto = self.alice.crypto.lock().await;
            self.alice_syncs(&crypto).await;
            match crypto.open(room, event).await.unwrap() {
                Opened::Event(event) => Some(event),
                Opened::Closed(_) => None,
            }
        })
    }

    pub fn last_event(&self, room: &str) -> Value {
        self.state().rooms[room].last().unwrap().event.clone()
    }

    /// Alice invites this account to a room that is there.
    pub fn invite(&self, room: &str, direct: bool) {
        let content = json!({ "membership": "invite", "is_direct": direct });
        self.set(room, ALICE, "m.room.member", ME, content);
        let mut state = self.state();
        let told = state.rooms[room].iter().map(|event| {
            let mut event = event.event.clone();
            event.as_object_mut().unwrap().remove("event_id");
            event
        });
        let told = told
            .filter(|event| event["state_key"].is_string())
            .collect();
        let seq = state.seq;
        state.invites.insert(room.into(), (seq, told));
        drop(state);
        self.happened();
    }

    /// A device of the account that has its keys, as another app would be.
    pub fn say_to_device(&self, kind: &str, messages: &Value, from: &str) {
        {
            let mut state = self.state();
            for (to, devices) in messages.as_object().unwrap() {
                for (device, content) in devices.as_object().unwrap() {
                    let known = state.devices.get(to).cloned().unwrap_or_default();
                    for device in known.keys().filter(|id| device == "*" || device == *id) {
                        state.seq += 1;
                        let event = json!({ "type": kind, "sender": from, "content": content });
                        let entry = (state.seq, format!("{to}/{device}"), event);
                        state.to_device.push(entry);
                    }
                }
            }
        }
        self.happened();
    }

    /// What came for a device since `after`, and up to where that goes.
    pub fn for_device(&self, address: &str, after: u64) -> (u64, Vec<Value>) {
        let state = self.state();
        let events = state.to_device.iter();
        let events = events.filter(|(seq, to, _)| *seq > after && to == address);
        (state.seq, events.map(|(.., event)| event.clone()).collect())
    }

    pub fn room_data(&self, room: &str, place: &'static str, kind: &str, content: Value) {
        {
            let mut state = self.state();
            state.seq += 1;
            let entry = (
                state.seq,
                room.to_string(),
                place,
                json!({ "type": kind, "content": content }),
            );
            state.room_data.push(entry);
        }
        self.happened();
    }

    pub fn account_data(&self, kind: &str, content: Value) {
        {
            let mut state = self.state();
            state.seq += 1;
            let seq = state.seq;
            state.account_data.insert(kind.into(), (seq, content));
        }
        self.happened();
    }

    /// Sign in without the steps: what is there to test elsewhere.
    pub(super) fn session(&self) -> Session {
        Session {
            user: ME.into(),
            device: DEVICE.into(),
            token: ME.into(),
            base: BASE.into(),
        }
    }

    fn sync(&self, user: &str, since: Option<u64>, limit: usize) -> (bool, Value) {
        let state = self.state();
        let after = since.unwrap_or(0);
        let (mut any, mut joined, mut left) = (since.is_none(), Map::new(), Map::new());
        for (id, events) in state.rooms.iter().filter(|_| user == ME) {
            // Of one it wasn't in before, everything is new.
            let was_in = events
                .iter()
                .rev()
                .find(|event| event.seq <= after && event.event["state_key"] == ME);
            let was_in = was_in.is_some_and(|m| m.event["content"]["membership"] == "join");
            let is_new = since.is_none() || !was_in;
            let full_from = after;
            let after = if is_new { 0 } else { after };
            let new: Vec<usize> = (0..events.len())
                .filter(|i| events[*i].seq > after)
                .collect();
            let mut shown: Vec<usize> = new.clone();
            shown.retain(|i| events[*i].seq > state.floor);
            let shown = shown.split_off(shown.len().saturating_sub(limit));
            let limited = shown.len() < new.len();
            let data = |place: &str| -> Vec<Value> {
                let data = state.room_data.iter();
                data.filter(|(seq, room, at, _)| *seq > full_from && room == id && *at == place)
                    .map(|(.., event)| event.clone())
                    .collect()
            };
            let (ephemeral, account) = (data("ephemeral"), data("account_data"));
            if new.is_empty() && ephemeral.is_empty() && account.is_empty() {
                continue;
            }
            let member = events
                .iter()
                .rev()
                .find(|event| event.event["state_key"] == ME);
            let member = member.map(|m| m.event["content"]["membership"].clone());
            if member.is_none() || member == Some(json!("invite")) {
                // Told of elsewhere, or not at all.
                continue;
            }
            any = true;
            let first = shown.first().copied().unwrap_or(events.len());
            let states = events[..first].iter().filter(|event| {
                let kind = event.event["type"].as_str().unwrap();
                event.event["state_key"].is_string()
                    && (is_new || limited && kind != "m.room.member")
            });
            let states: Vec<_> = states.map(|event| event.event.clone()).collect();
            let timeline: Vec<_> = shown.iter().map(|i| serve(events, *i)).collect();
            let is_in = member == Some(json!("join"));
            let room = json!({
                "timeline": {
                    "events": timeline, "limited": limited, "prev_batch": format!("p{first}"),
                },
                "state": { "events": states },
                "ephemeral": { "events": ephemeral },
                "account_data": { "events": account },
                "summary": { "m.heroes": [ALICE], "m.joined_member_count": 2 },
                "unread_notifications": { "notification_count": state.unread },
            });
            let kind = if is_in { &mut joined } else { &mut left };
            kind.insert(id.clone(), room);
        }
        let invites = state.invites.iter();
        let invited: Map<_, _> = invites
            .filter(|(_, (seq, _))| *seq > after && user == ME)
            .map(|(id, (_, told))| (id.clone(), json!({ "invite_state": { "events": told } })))
            .collect();
        any |= !invited.is_empty();
        let device = if user == ME { DEVICE } else { "PHONE" };
        let address = format!("{user}/{device}");
        let to_device = state.to_device.iter();
        let to_device = to_device.filter(|(seq, to, _)| *seq > after && *to == address);
        let to_device: Vec<_> = to_device.map(|(.., event)| event.clone()).collect();
        let changed = state.changed.iter().filter(|(seq, _)| *seq > after);
        let changed: Vec<_> = changed.map(|(_, user)| user.clone()).collect();
        let data = state
            .account_data
            .iter()
            .filter(|(_, (seq, _))| *seq > after);
        let data: Vec<_> = data
            .map(|(kind, (_, content))| json!({ "type": kind, "content": content }))
            .collect();
        any |= !to_device.is_empty() || !changed.is_empty() || !data.is_empty();
        let keys = state.one_time.get(&address).map_or(0, BTreeMap::len);
        let answer = json!({
            "next_batch": format!("s{}", state.seq),
            "rooms": { "join": joined, "leave": left, "invite": invited },
            "to_device": { "events": to_device },
            "device_lists": { "changed": changed },
            "account_data": { "events": data },
            "device_one_time_keys_count": { "signed_curve25519": keys },
            "device_unused_fallback_key_types": ["signed_curve25519"],
        });
        (any, answer)
    }

    fn handle(
        &self,
        user: &str,
        method: &str,
        parts: &[&str],
        query: &Query,
        body: Value,
    ) -> (u16, Value) {
        let mut state = self.state();
        let ok = |value: Value| (200, value);
        match (method, parts) {
            ("GET", ["login"]) => {
                let mut flows = vec![json!({ "type": "m.login.password" })];
                if !state.password_only {
                    flows.push(json!({ "type": "m.login.sso", "oauth_aware_preferred": true }));
                }
                ok(json!({ "flows": flows }))
            }
            ("POST", ["login"]) => {
                let right = match body["type"].as_str() {
                    Some("m.login.password") => {
                        body["password"] == "secret" && body["identifier"]["user"] == "me"
                    }
                    _ => body["token"] == "token",
                };
                if !right {
                    return error(403, "M_FORBIDDEN");
                }
                ok(json!({ "user_id": ME, "device_id": DEVICE, "access_token": ME }))
            }
            ("POST", ["logout"]) => {
                state.signed_out = true;
                ok(json!({}))
            }
            ("GET", ["profile", NOBODY, _]) => error(404, "M_NOT_FOUND"),
            ("GET", ["profile", _, "displayname"]) => {
                if std::mem::take(&mut state.profile_is_down) {
                    return error(502, "M_UNKNOWN");
                }
                ok(json!({ "displayname": "Me" }))
            }
            ("GET", ["profile", user, "avatar_url"]) => {
                let avatar = match *user {
                    ME => state.avatar.clone(),
                    user => state.avatars.get(user).cloned(),
                };
                ok(json!({ "avatar_url": avatar }))
            }
            ("GET", ["media", "preview_url"]) => match state.pages.get(&query["url"]) {
                Some(page) => ok(page.clone()),
                None => error(404, "M_NOT_FOUND"),
            },
            ("GET", ["user", _, "account_data", kind]) => match state.account_data.get(*kind) {
                Some((_, content)) => ok(content.clone()),
                None => error(404, "M_NOT_FOUND"),
            },
            ("PUT", ["user", _, "account_data", kind]) => {
                drop(state);
                self.account_data(kind, body);
                ok(json!({}))
            }
            ("PUT", ["user", _, "rooms", id, "tags", tag]) => {
                let tags = json!({ "tags": { *tag: body } });
                drop(state);
                self.room_data(id, "account_data", "m.tag", tags);
                ok(json!({}))
            }
            ("DELETE", ["user", _, "rooms", id, "tags", _]) => {
                drop(state);
                self.room_data(id, "account_data", "m.tag", json!({ "tags": {} }));
                ok(json!({}))
            }
            ("GET", ["pushrules", ""]) => {
                let rules = state.account_data.get("m.push_rules");
                ok(rules.map_or(json!({ "global": {} }), |(_, rules)| rules.clone()))
            }
            (_, ["pushrules", "global", "override", rule, rest @ ..]) => {
                let rules = state.account_data.get("m.push_rules");
                let rules = rules.and_then(|(_, rules)| rules["global"]["override"].as_array());
                let mut rules = rules.cloned().unwrap_or_default();
                let at = rules.iter().position(|one| one["rule_id"] == *rule);
                match (method, rest, at) {
                    ("PUT", ["enabled"], Some(at)) => {
                        rules[at]["enabled"] = body["enabled"].clone()
                    }
                    ("PUT", [], _) => {
                        let old = at.map(|at| rules.remove(at));
                        let enabled = old.map_or(json!(true), |old| old["enabled"].clone());
                        let mut new = body;
                        new["rule_id"] = json!(rule);
                        new["enabled"] = enabled;
                        rules.insert(0, new);
                    }
                    ("DELETE", [], Some(at)) => drop(rules.remove(at)),
                    _ => return error(404, "M_NOT_FOUND"),
                }
                drop(state);
                self.account_data("m.push_rules", json!({ "global": { "override": rules } }));
                ok(json!({}))
            }
            ("POST", ["createRoom"]) => {
                let id = format!("!new{}:example.org", state.rooms.len());
                state.rooms.insert(id.clone(), Vec::new());
                drop(state);
                self.set(
                    &id,
                    user,
                    "m.room.create",
                    "",
                    json!({ "room_version": "11" }),
                );
                let content = json!({ "membership": "join", "displayname": "Me" });
                self.set(&id, user, "m.room.member", user, content);
                for event in body["initial_state"].as_array().into_iter().flatten() {
                    let kind = event["type"].as_str().unwrap();
                    self.set(&id, user, kind, "", event["content"].clone());
                }
                for guest in body["invite"].as_array().into_iter().flatten() {
                    let guest = guest.as_str().unwrap();
                    let content = json!({ "membership": "invite", "displayname": "Alice" });
                    self.set(&id, user, "m.room.member", guest, content);
                }
                ok(json!({ "room_id": id }))
            }
            ("POST", ["join", room]) => {
                let known = if *room == "#lobby:example.org" {
                    LOBBY
                } else {
                    *room
                };
                if !state.rooms.contains_key(known) {
                    return error(404, "M_NOT_FOUND");
                }
                state.invites.remove(known);
                drop(state);
                let content = json!({ "membership": "join", "displayname": "Me" });
                self.set(known, user, "m.room.member", user, content);
                ok(json!({ "room_id": known }))
            }
            ("GET", ["joined_rooms"]) => {
                let joined = state.rooms.iter().filter(|(_, events)| {
                    let mut events = events.iter().rev();
                    let own = events.find(|event| {
                        event.event["type"] == "m.room.member" && event.event["state_key"] == user
                    });
                    own.is_some_and(|own| own.event["content"]["membership"] == "join")
                });
                let joined: Vec<_> = joined.map(|(id, _)| id).collect();
                ok(json!({ "joined_rooms": joined }))
            }
            ("POST", ["rooms", id, "leave"]) => {
                if state.invites.remove(*id).is_none() && !state.rooms.contains_key(*id) {
                    return error(403, "M_FORBIDDEN");
                }
                drop(state);
                let content = json!({ "membership": "leave" });
                self.set(id, user, "m.room.member", user, content);
                ok(json!({}))
            }
            ("GET", ["rooms", id, "state", kind, key @ ..]) => {
                let key = key.first().copied().unwrap_or_default();
                let mut events = state.rooms[*id].iter().rev();
                let event = events
                    .find(|event| event.event["type"] == *kind && event.event["state_key"] == key);
                match event {
                    Some(event) => ok(event.event["content"].clone()),
                    None => error(404, "M_NOT_FOUND"),
                }
            }
            ("GET", ["rooms", id, "event", event]) => {
                let events = &state.rooms[*id];
                let at = events.iter().position(|e| e.event["event_id"] == *event);
                ok(serve(events, at.unwrap()))
            }
            ("GET", ["rooms", id, "relations", root, kind]) => {
                let events = &state.rooms[*id];
                let all = (0..events.len()).rev().map(|i| serve(events, i));
                let of = all.filter(|event| {
                    let relation = &event["content"]["m.relates_to"];
                    relation["rel_type"] == *kind && relation["event_id"] == *root
                });
                ok(json!({ "chunk": of.collect::<Vec<_>>() }))
            }
            ("GET", ["rooms", id, "members"]) => {
                let mut members = BTreeMap::new();
                for event in &state.rooms[*id] {
                    if event.event["type"] == "m.room.member" {
                        let user = event.event["state_key"].to_string();
                        members.insert(user, event.event.clone());
                    }
                }
                ok(json!({ "chunk": members.into_values().collect::<Vec<_>>() }))
            }
            ("GET", ["rooms", id, "joined_members"]) if !state.rooms.contains_key(*id) => {
                error(403, "M_FORBIDDEN")
            }
            ("GET", ["rooms", id, "joined_members"]) => {
                let mut joined = serde_json::Map::new();
                for event in &state.rooms[*id] {
                    let (event, content) = (&event.event, &event.event["content"]);
                    if event["type"] == "m.room.member" {
                        let user = event["state_key"].as_str().unwrap();
                        joined.remove(user);
                        if content["membership"] == "join" {
                            let name = content["displayname"].clone();
                            joined.insert(user.into(), json!({ "display_name": name }));
                        }
                    }
                }
                ok(json!({ "joined": joined }))
            }
            ("GET", ["rooms", id, "messages"]) => {
                let from: usize = query["from"][1..].parse().unwrap();
                let to = from.saturating_sub(query["limit"].parse().unwrap());
                let events = &state.rooms[*id];
                let chunk: Vec<_> = (to..from).rev().map(|i| serve(events, i)).collect();
                // People as they were then.
                let people = events[..from].iter().map(|event| &event.event);
                let people: Vec<_> = people
                    .filter(|event| event["type"] == "m.room.member")
                    .collect();
                let mut answer = json!({ "chunk": chunk, "start": query["from"], "state": people });
                if to > 0 {
                    answer["end"] = json!(format!("p{to}"));
                }
                ok(answer)
            }
            ("PUT", ["rooms", id, "send", kind, txn]) => {
                if let Some(event) = state.sent.get(*txn) {
                    return ok(json!({ "event_id": event }));
                }
                if *kind != "m.reaction"
                    && let Some(SendFault::Refused) = state
                        .fault
                        .take_if(|fault| matches!(fault, SendFault::Refused))
                {
                    return error(403, "M_FORBIDDEN");
                }
                drop(state);
                let event = self.post(id, user, kind, body);
                let mut state = self.state();
                let events = state.rooms.get_mut(*id).unwrap();
                events.last_mut().unwrap().event["unsigned"]["transaction_id"] = json!(txn);
                state.sent.insert((*txn).into(), event.clone());
                ok(json!({ "event_id": event }))
            }
            ("PUT", ["rooms", id, "redact", target, txn]) => {
                if let Some(event) = state.sent.get(*txn) {
                    return ok(json!({ "event_id": event }));
                }
                drop(state);
                let event = self.redact(id, user, target);
                self.state().sent.insert((*txn).into(), event.clone());
                ok(json!({ "event_id": event }))
            }
            ("PUT", ["rooms", id, "typing", who]) => {
                assert_eq!(*who, user);
                state.typed.push((id.to_string(), body.clone()));
                ok(json!({}))
            }
            ("POST", ["rooms", id, "receipt", "m.read", event]) => {
                drop(state);
                self.reads(id, user, event);
                ok(json!({}))
            }
            ("POST", ["keys", "upload"]) => {
                let mut address = String::new();
                if let Some(device) = body["device_keys"]["device_id"].as_str() {
                    address = device.into();
                    let keys = body["device_keys"].clone();
                    let devices = state.devices.entry(user.into()).or_default();
                    devices.insert(device.into(), keys);
                    state.seq += 1;
                    let change = (state.seq, user.to_string());
                    state.changed.push(change);
                }
                if address.is_empty() {
                    let devices = &state.devices[user];
                    address = devices.keys().next().unwrap().clone();
                }
                let one_time = state
                    .one_time
                    .entry(format!("{user}/{address}"))
                    .or_default();
                for (id, key) in body["one_time_keys"].as_object().into_iter().flatten() {
                    one_time.insert(id.clone(), key.clone());
                }
                ok(json!({ "one_time_key_counts": { "signed_curve25519": one_time.len() } }))
            }
            ("POST", ["keys", "query"]) => {
                let mut answer = json!({ "device_keys": {} });
                for user in body["device_keys"].as_object().unwrap().keys() {
                    if let Some(devices) = state.devices.get(user) {
                        answer["device_keys"][user] = json!(devices);
                    }
                    for (kind, keys) in &state.signing {
                        if let Some(key) = keys.get(user) {
                            answer[kind][user] = key.clone();
                        }
                    }
                }
                ok(answer)
            }
            ("POST", ["keys", "claim"]) => {
                let mut keys = json!({});
                for (user, devices) in body["one_time_keys"].as_object().unwrap() {
                    for device in devices.as_object().unwrap().keys() {
                        let own = state.one_time.get_mut(&format!("{user}/{device}"));
                        if let Some((id, key)) = own.and_then(|own| own.pop_first()) {
                            keys[user][device] = json!({ id: key });
                        }
                    }
                }
                ok(json!({ "one_time_keys": keys }))
            }
            ("POST", ["keys", "signatures", "upload"]) => {
                state.seq += 1;
                let change = (state.seq, user.to_string());
                state.changed.push(change);
                for (user, signed) in body.as_object().unwrap() {
                    for (id, signed) in signed.as_object().unwrap() {
                        let devices = state.devices.get_mut(user);
                        if let Some(device) = devices.and_then(|all| all.get_mut(id)) {
                            for (signer, new) in signed["signatures"].as_object().unwrap() {
                                for (key, new) in new.as_object().unwrap() {
                                    device["signatures"][signer][key] = new.clone();
                                }
                            }
                        }
                    }
                }
                ok(json!({}))
            }
            ("PUT", ["sendToDevice", kind, _]) => {
                drop(state);
                self.say_to_device(kind, &body["messages"], user);
                ok(json!({}))
            }
            ("GET", ["room_keys", "version"]) => match &state.backup {
                Some(info) => ok(info.clone()),
                None => error(404, "M_NOT_FOUND"),
            },
            ("PUT", ["room_keys", "keys"]) => {
                for (room, keys) in body["rooms"].as_object().unwrap() {
                    for (session, key) in keys["sessions"].as_object().unwrap() {
                        let at = (room.clone(), session.clone());
                        // The one that opens more stays.
                        let from = |key: &Value| key["first_message_index"].as_u64();
                        let old = state.backed_up.get(&at);
                        if old.is_none_or(|old| from(key) < from(old)) {
                            state.backed_up.insert(at, key.clone());
                        }
                    }
                }
                ok(json!({ "etag": "1", "count": state.backed_up.len() }))
            }
            ("GET", ["room_keys", "keys", room, session]) => {
                let at = ((*room).to_string(), (*session).to_string());
                match state.backed_up.get(&at) {
                    Some(key) => ok(key.clone()),
                    None => error(404, "M_NOT_FOUND"),
                }
            }
            _ => panic!("nobody answers {method} {parts:?}"),
        }
    }

    pub fn reads(&self, room: &str, user: &str, event: &str) {
        let content = json!({ event: { "m.read": { user: { "ts": 1 } } } });
        self.room_data(room, "ephemeral", "m.receipt", content);
    }

    pub fn redact(&self, room: &str, sender: &str, target: &str) -> String {
        {
            let mut state = self.state();
            let events = state.rooms.get_mut(room).unwrap().iter_mut();
            for event in events.filter(|event| event.event["event_id"] == target) {
                event.redacted = true;
            }
        }
        self.post(
            room,
            sender,
            "m.room.redaction",
            json!({ "redacts": target }),
        )
    }
}

/// An event as the server gives it out: with its last edit, or emptied.
fn serve(events: &[Event], i: usize) -> Value {
    let mut event = events[i].event.clone();
    if events[i].redacted {
        event["content"] = json!({});
        event["unsigned"] = json!({ "redacted_because": { "type": "m.room.redaction" } });
        return event;
    }
    let edit = events.iter().rev().find(|edit| {
        let relation = &edit.event["content"]["m.relates_to"];
        relation["rel_type"] == "m.replace"
            && relation["event_id"] == event["event_id"]
            && edit.event["sender"] == event["sender"]
    });
    if let Some(edit) = edit {
        event["unsigned"]["m.relations"] = json!({ "m.replace": edit.event });
    }
    event
}

type Query = HashMap<String, String>;

#[async_trait]
impl Network for Server {
    async fn call(&self, request: Request) -> Result<Answer> {
        let url = url::Url::parse(&request.url).unwrap();
        let answer = |(status, body): (u16, Value)| {
            Ok(Answer {
                status,
                body: serde_json::to_vec(&body).unwrap(),
            })
        };
        if url.host_str() == Some("example.org") {
            assert_eq!(url.path(), "/.well-known/matrix/client");
            return answer((200, json!({ "m.homeserver": { "base_url": BASE } })));
        }
        if format!("https://{}", url.host_str().unwrap_or_default()) != BASE {
            bail!("no route to host");
        }
        let query: Query = url.query_pairs().into_owned().collect();
        if url.path().starts_with("/_matrix/media/v3/upload") {
            let Body::File(file, _) = &request.body else {
                panic!("not a file");
            };
            let bytes = std::fs::read(file)?;
            if bytes == b"too large" {
                return answer(error(413, "M_TOO_LARGE"));
            }
            if std::mem::take(&mut self.state().encrypts_meanwhile) {
                let how = json!({ "algorithm": "m.megolm.v1.aes-sha2" });
                self.set(LOBBY, ALICE, "m.room.encryption", "", how);
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            let mut state = self.state();
            let id = format!("m{}", state.media.len());
            state.media.insert(id.clone(), bytes);
            let url = format!("mxc://example.org/{id}");
            return answer((200, json!({ "content_uri": url })));
        }
        let body = match &request.body {
            Body::Json(body) => serde_json::from_slice(body).unwrap(),
            _ => Value::Null,
        };
        let parts = url.path().strip_prefix("/_matrix/client/v").unwrap();
        let parts = parts.trim_start_matches(['1', '3']).trim_start_matches('/');
        let parts: Vec<String> = parts
            .split('/')
            .map(|part| {
                percent_encoding::percent_decode_str(part)
                    .decode_utf8()
                    .unwrap()
                    .into()
            })
            .collect();
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let user = request.token.clone().unwrap_or_default();
        if parts == ["sync"] {
            let since = query.get("since").map(|since| since[1..].parse().unwrap());
            let filter = query
                .get("filter")
                .map(|text| serde_json::from_str::<Value>(text).unwrap());
            let limit = filter.and_then(|f| f["room"]["timeline"]["limit"].as_u64());
            let wait: u64 = query["timeout"].parse().unwrap();
            let end = tokio::time::Instant::now() + Duration::from_millis(wait);
            loop {
                let news = self.news.notified();
                tokio::pin!(news);
                news.as_mut().enable();
                if self.state().signed_out && user == ME {
                    return answer(error(401, "M_UNKNOWN_TOKEN"));
                }
                let (any, body) = self.sync(&user, since, limit.unwrap_or(10) as usize);
                if any || wait == 0 || tokio::time::timeout_at(end, news).await.is_err() {
                    return answer((200, body));
                }
            }
        }
        self.state().requests.push((
            format!("{} {}", request.method, parts.join("/")),
            body.clone(),
        ));
        let is_message = parts.get(2) == Some(&"send") && parts.get(3) != Some(&"m.reaction");
        let fault = match is_message {
            true => self
                .state()
                .fault
                .take_if(|fault| !matches!(fault, SendFault::Refused)),
            false => None,
        };
        if let Some(SendFault::LostSend) = fault {
            bail!("the connection broke");
        }
        let given = self.handle(&user, request.method, &parts, &query, body);
        if fault.is_some() {
            bail!("the connection broke");
        }
        answer(given)
    }

    async fn fetch(&self, request: Request, to: &Path, most: u64) -> Result<Answer> {
        let id = request
            .url
            .split('?')
            .next()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap();
        let bytes = self.state().media.get(id).cloned();
        let old = request.url.contains("/_matrix/media/");
        // As a server from before files needed a session.
        let (status, body) = match bytes {
            _ if !old && id == "m0" => error(404, "M_UNRECOGNIZED"),
            None => error(404, "M_NOT_FOUND"),
            Some(bytes) if bytes.len() as u64 > most => bail!("too large"),
            Some(bytes) => {
                std::fs::write(to, bytes)?;
                (200, Value::Null)
            }
        };
        Ok(Answer {
            status,
            body: serde_json::to_vec(&body)?,
        })
    }
}

impl TestService for Arc<Server> {
    fn sign_in(&self, store: &ChatStore) {
        // The store is only borrowed.
        let store = Arc::new(ChatStore::open(store.path(), KEY).unwrap());
        let session = self.session();
        store
            .write_private(&[write(SESSION, ONE, Some(&session)).unwrap()])
            .unwrap();
        let adapter = self.matrix_adapter(&store);
        now(async {
            // Others can write to the device from here on.
            let turn = adapter.shared.turn(&session).await.unwrap();
            turn.settle(&self.client(ME)).await.unwrap();
            if self.encrypted {
                let alice = self.alice.crypto.lock().await;
                let known = alice.machine.backup_machine().get_backup_keys();
                let known = known.await.unwrap();
                let backup = turn.machine.backup_machine();
                backup
                    .save_decryption_key(known.decryption_key, known.backup_version)
                    .await
                    .unwrap();
            }
            turn.done();
        });
    }

    fn adapter(&self, store: &Arc<ChatStore>) -> Arc<dyn ChatAdapter> {
        Arc::new(self.matrix_adapter(store))
    }

    fn conversation(&self, name: &'static str) -> &'static str {
        if name == "room" { ROOM } else { LOBBY }
    }

    fn say(&self, conversation: &str, text: &str) -> RemoteRef {
        message_ref(conversation, &self.alice_says(conversation, message(text)))
    }

    fn edit(&self, target: &RemoteRef, text: &str) {
        let room = {
            let state = self.state();
            let mut rooms = state.rooms.iter();
            let room = rooms.find(|(_, events)| {
                events
                    .iter()
                    .any(|event| event.event["event_id"] == *target.id)
            });
            room.unwrap().0.clone()
        };
        let content = json!({
            "msgtype": "m.text", "body": text, "m.new_content": message(text),
            "m.relates_to": { "rel_type": "m.replace", "event_id": target.id },
        });
        self.alice_says(&room, content);
    }

    fn delete(&self, target: &RemoteRef) {
        for room in [ROOM, LOBBY] {
            let here = self.state().rooms[room]
                .iter()
                .any(|event| event.event["event_id"] == *target.id);
            if here {
                self.redact(room, ALICE, &target.id);
            }
        }
    }

    fn forget_updates(&self) {
        let mut state = self.state();
        state.floor = state.seq;
    }

    fn fail_next_send(&self, fault: SendFault) {
        self.state().fault = Some(fault);
    }

    fn contents(&self) -> Contents {
        let rooms = self.state().rooms.clone();
        let mut contents = Contents::new();
        for (id, events) in rooms {
            let mut messages: Vec<(String, i64, String)> = Vec::new();
            for event in events.iter().filter(|event| !event.redacted) {
                let value = &event.event;
                let event_id = value["event_id"].as_str().unwrap().to_string();
                let text = match value["type"].as_str().unwrap() {
                    "m.room.message" => value["content"]["body"].as_str().unwrap().to_string(),
                    "m.room.encrypted" => {
                        let known = self.state().plain.get(&event_id).cloned();
                        known.unwrap_or_else(|| {
                            let read = self.alice_reads(&id, value).expect("Alice can't read it");
                            let text = read["content"]["body"].as_str().unwrap().to_string();
                            self.state().plain.insert(event_id.clone(), text.clone());
                            text
                        })
                    }
                    _ => continue,
                };
                let relation = &value["content"]["m.relates_to"];
                if relation["rel_type"] == "m.replace" {
                    let edited = messages
                        .iter_mut()
                        .find(|(id, ..)| relation["event_id"] == **id);
                    if let Some((.., old)) = edited {
                        *old = text;
                    }
                    continue;
                }
                let at = value["origin_server_ts"].as_i64().unwrap() * 1000;
                messages.push((event_id, at, text));
            }
            let messages = messages.into_iter().map(|(_, at, text)| (at, text));
            contents.insert(id, messages.collect());
        }
        contents
    }
}
