//! Getting into rooms and out of them, and what the account keeps about them.

use anyhow::{Context, Result, bail};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

use super::Shared;
use super::convert::announced;
use super::http::{Client, Refused, escaped, found, path, refused};
use super::room::{INVITES, MUTED, ROOM, Room, load, muted_by, write};
use crate::chat::adapter::{Action, ChangeBatch, Sink};
use crate::chat::model::{Capabilities, Change, ConversationKind, ConversationPatch};

/// An invitation without an answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Invitation {
    pub from: String,
    /// Whether it is to a chat with only them.
    pub direct: bool,
}

/// Where a room is: its id or alias, and servers that know it.
#[derive(Debug, PartialEq)]
struct Address {
    room: String,
    via: Vec<String>,
}

impl Address {
    /// Reads an alias, an id, or a link with either.
    fn read(typed: &str) -> Option<Self> {
        let typed = typed.trim();
        let after = |starts: &[&str]| {
            let mut starts = starts.iter();
            starts.find_map(|start| typed.strip_prefix(start))
        };
        let (room, query) = if let Some(link) = after(&[
            "https://matrix.to/#/",
            "http://matrix.to/#/",
            "matrix.to/#/",
        ]) {
            let (room, query) = link.split_once('?').unwrap_or((link, ""));
            // One to a message has that after it.
            (room.split('/').next()?.to_string(), query)
        } else if let Some(link) = after(&["matrix:"]) {
            let (room, query) = link.split_once('?').unwrap_or((link, ""));
            let mut parts = room.split('/');
            let sigil = match parts.next()? {
                "r" => "#",
                "roomid" => "!",
                _ => return None,
            };
            (format!("{sigil}{}", parts.next()?), query)
        } else {
            (typed.to_string(), "")
        };
        let mut room = percent_decode_str(&room).decode_utf8().ok()?.into_owned();
        if !room.starts_with(['#', '!']) {
            if room.starts_with(['@', '+', '$']) {
                return None;
            }
            room.insert(0, '#');
        }
        let server = room.split_once(':').map(|(_, server)| server.to_string());
        // Newer rooms have an id without a server in it.
        let named = server.as_ref().is_some_and(|server| !server.is_empty());
        if room.contains(char::is_whitespace) || room.len() < 3 || room.starts_with('#') && !named {
            return None;
        }
        let query = url::form_urlencoded::parse(query.as_bytes());
        let mut via: Vec<String> = query
            .filter(|(key, _)| key == "via")
            .map(|(_, server)| server.into_owned())
            .collect();
        if via.is_empty() && room.starts_with('!') {
            via.extend(server);
        }
        Some(Self { room, via })
    }
}

/// Reads the id of a user, or a link to one.
fn person(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let user = if let Some((_, link)) = typed.split_once("matrix.to/#/") {
        link.split('?').next()?.to_string()
    } else if let Some(link) = typed.strip_prefix("matrix:u/") {
        format!("@{}", link.split('?').next()?)
    } else {
        typed.to_string()
    };
    let user = percent_decode_str(&user).decode_utf8().ok()?.into_owned();
    let (name, server) = user.strip_prefix('@')?.split_once(':')?;
    let plain = !name.is_empty() && !server.is_empty() && !user.contains(char::is_whitespace);
    plain.then_some(user)
}

impl Shared {
    pub(super) async fn do_action(&self, action: Action, sink: Sink) -> Result<Option<String>> {
        let (session, client) = self.client()?;
        match action {
            Action::Join { address } => {
                if let Some(user) = person(&address) {
                    return self.write_to(&session.user, &client, &user, &sink).await;
                }
                let address = Address::read(&address).context(
                    "That isn't an address. A room's looks like #room:example.org, and a \
                     person's like @name:example.org.",
                )?;
                self.join(&client, &address, &sink).await
            }
            Action::WriteTo { actor } => {
                let user = person(&actor).context("not somebody on Matrix")?;
                self.write_to(&session.user, &client, &user, &sink).await
            }
            Action::Accept { conversation } => {
                let invitation = load::<Invitation>(&self.store, INVITES, &conversation)?;
                let invitation = invitation.context("The invitation is gone")?;
                let server = invitation.from.split_once(':');
                let address = Address {
                    room: conversation.clone(),
                    via: server
                        .map(|(_, server)| server.into())
                        .into_iter()
                        .collect(),
                };
                let joined = self.join(&client, &address, &sink).await?;
                if invitation.direct {
                    // It is in already, and only looks like a group without.
                    let marked = mark_direct(&client, &session.user, &invitation, &conversation);
                    if let Err(err) = marked.await {
                        let level = crate::log::Level::Warn;
                        crate::mlog!(level, "chat", "matrix: a direct chat: {err:#}");
                    }
                }
                Ok(joined)
            }
            Action::Decline { conversation, .. } => {
                // It may have been accepted elsewhere since.
                load::<Invitation>(&self.store, INVITES, &conversation)?
                    .context("The invitation is gone")?;
                // That would leave the room, and syncing brings it.
                let joined = client.get(&path(&["joined_rooms"])).await?;
                let mut joined = joined["joined_rooms"].as_array().into_iter().flatten();
                if joined.any(|room| *room == *conversation) {
                    bail!("You accepted this invitation on another device.");
                }
                let to = path(&["rooms", &conversation, "leave"]);
                if let Err(err) = client.post(&to, &json!({})).await
                    // It was taken back.
                    && !refused(&err).is_some_and(|refused| matches!(refused.status, 403 | 404))
                {
                    return Err(err);
                }
                sink.commit(ended(&conversation)?).await?;
                Ok(None)
            }
            Action::Mute {
                conversation,
                muted,
            } => {
                let of = |rule: &str| path(&["pushrules", "global", "override", rule]);
                if muted {
                    let rule = json!({ "actions": [], "conditions": [
                        { "kind": "event_match", "key": "room_id", "pattern": conversation },
                    ]});
                    client.put(&of(&conversation), &rule).await?;
                    // One that was turned off stays so.
                    let on = format!("{}/enabled", of(&conversation));
                    client.put(&on, &json!({ "enabled": true })).await?;
                } else {
                    // Whatever the app that made it called it.
                    let rules = client.get(&path(&["pushrules", ""])).await?;
                    let rules = rules["global"]["override"].as_array().into_iter().flatten();
                    for rule in rules.filter(|rule| muted_by(rule) == Some(&conversation)) {
                        let name = rule["rule_id"].as_str().context("a rule without a name")?;
                        found(client.delete(&of(name)).await)?;
                    }
                }
                let patch = announced(&conversation, MUTED, muted);
                sink.commit(ChangeBatch::new(vec![Change::ConversationUpdated(patch)]))
                    .await?;
                Ok(None)
            }
            Action::Pin {
                conversation,
                pinned,
            } => {
                let user = &session.user;
                let of = ["user", user, "rooms", &conversation, "tags", "m.favourite"];
                match pinned {
                    true => drop(client.put(&path(&of), &json!({})).await?),
                    false => drop(found(client.delete(&path(&of)).await)?),
                }
                let patch = ConversationPatch {
                    pinned: Some(pinned),
                    ..ConversationPatch::new(conversation)
                };
                sink.commit(ChangeBatch::new(vec![Change::ConversationUpdated(patch)]))
                    .await?;
                Ok(None)
            }
            Action::Archive { .. } => bail!("Matrix has no archive"),
            Action::Leave { conversation } => {
                // Before the server says so to whatever syncs meanwhile.
                self.leaving().insert(conversation.clone(), None);
                let to = path(&["rooms", &conversation, "leave"]);
                if let Err(err) = client.post(&to, &json!({})).await {
                    // No news of it is to come.
                    self.leaving().remove(&conversation);
                    // It was left elsewhere, or the server doesn't have it any more.
                    if !refused(&err).is_some_and(|refused| matches!(refused.status, 403 | 404)) {
                        return Err(err);
                    }
                }
                // Not while something from before it is being taken in.
                let turn = self.turn(&self.session()?).await?;
                if let Some(agreed) = self.leaving().get_mut(&conversation) {
                    *agreed = Some(self.asked.load(Ordering::Relaxed));
                }
                let left = Change::ConversationLeft(conversation);
                sink.commit(ChangeBatch::new(vec![left])).await?;
                turn.done();
                Ok(None)
            }
        }
    }

    /// The chat with one person, made unless there is one.
    async fn write_to(
        &self,
        me: &str,
        client: &Client,
        user: &str,
        sink: &Sink,
    ) -> Result<Option<String>> {
        if user == me {
            bail!("That is you.");
        }
        // Asked for, as syncing may not have brought one made just now.
        let lists = path(&["user", me, "account_data", "m.direct"]);
        let direct = found(client.get(&lists).await)?.unwrap_or(Value::Null);
        for id in direct[user].as_array().into_iter().flatten().rev() {
            let Some(id) = id.as_str() else { continue };
            let room = load::<Room>(&self.store, ROOM, id)?;
            if room.is_some_and(|room| room.left || room.members > 2) {
                continue;
            }
            // One that was left still says who was in it then.
            if is_in(client, id, me, &["join"]).await?
                && is_in(client, id, user, &["join", "invite"]).await?
            {
                self.appears(id, None, sink).await?;
                return Ok(Some(id.into()));
            }
        }
        for (id, invitation) in self.store.private_all(INVITES)? {
            let invitation: Invitation = serde_json::from_slice(&invitation)?;
            if invitation.direct && invitation.from == user {
                return Ok(Some(id));
            }
        }
        // Servers invite people who don't exist as well.
        let profile = client.get(&path(&["profile", user, "displayname"])).await;
        let name = match profile {
            Ok(profile) => profile["displayname"].as_str().unwrap_or(user).to_string(),
            Err(err) if refused(&err).is_some_and(Refused::is_missing) => {
                bail!("There is nobody called {user}.")
            }
            // Some servers don't tell others.
            Err(err) if refused(&err).is_some() => user.to_string(),
            Err(err) => return Err(err),
        };
        let devices = json!({ "device_keys": { user: [] } });
        let devices = client.post(&path(&["keys", "query"]), &devices).await?;
        // Somebody whose apps can't open messages couldn't read them.
        let known = devices["device_keys"][user].as_object();
        let state = match known.is_some_and(|devices| devices.is_empty()) {
            true => json!([]),
            false => json!([{
                "type": "m.room.encryption", "state_key": "",
                "content": { "algorithm": "m.megolm.v1.aes-sha2" },
            }]),
        };
        let room = json!({
            "preset": "trusted_private_chat", "is_direct": true, "invite": [user],
            "initial_state": state,
        });
        let answer = client.post(&path(&["createRoom"]), &room).await?;
        let id = answer["room_id"].as_str();
        let id = id.context("the server didn't name the room")?;
        let with = Invitation {
            from: user.into(),
            direct: true,
        };
        if let Err(err) = mark_direct(client, me, &with, id).await {
            let level = crate::log::Level::Warn;
            crate::mlog!(level, "chat", "matrix: a direct chat: {err:#}");
        }
        self.appears(id, Some(name), sink).await?;
        Ok(Some(id.into()))
    }

    async fn join(
        &self,
        client: &Client,
        address: &Address,
        sink: &Sink,
    ) -> Result<Option<String>> {
        let mut to = path(&["join", &address.room]);
        for (i, server) in address.via.iter().enumerate() {
            let server = escaped(server);
            // Its name before and after servers agreed on one.
            let start = if i == 0 { '?' } else { '&' };
            to.push_str(&format!("{start}via={server}&server_name={server}"));
        }
        let answer = client.post(&to, &json!({})).await?;
        let id = answer["room_id"].as_str();
        let id = id.context("the server didn't name the room")?;
        let from = path(&["rooms", id, "state", "m.room.create", ""]);
        let created = found(client.get(&from).await)?.unwrap_or(Value::Null);
        if created["type"] == "m.space" {
            return Ok(None);
        }
        self.appears(id, None, sink).await?;
        Ok(Some(id.into()))
    }

    /// Show a room this account just got into, with whom it is, if it is with
    /// one person. Syncing brings the rest, or has already. Until then nothing
    /// can be sent: what is known may be from before the room was encrypted.
    async fn appears(&self, id: &str, with: Option<String>, sink: &Sink) -> Result<()> {
        let session = self.session()?;
        let turn = self.turn(&session).await?;
        let was_leaving = self.leaving().remove(id).is_some();
        if was_leaving || load::<Room>(&self.store, ROOM, id)?.is_none_or(|room| room.left) {
            let patch = ConversationPatch {
                kind: with.is_some().then_some(ConversationKind::Direct),
                title: with,
                joined: Some(true),
                invited_by: Some(String::new()),
                capabilities: Some(Capabilities::default()),
                ..ConversationPatch::new(id)
            };
            sink.commit(ChangeBatch::new(vec![Change::Conversation(patch)]))
                .await?;
        }
        turn.done();
        Ok(())
    }
}

/// Whether somebody's membership of a room is one of these.
async fn is_in(client: &Client, room: &str, user: &str, how: &[&str]) -> Result<bool> {
    let member = path(&["rooms", room, "state", "m.room.member", user]);
    match client.get(&member).await {
        Ok(member) => Ok(member["membership"]
            .as_str()
            .is_some_and(|is| how.contains(&is))),
        // This account isn't in it, or they never were.
        Err(err) if refused(&err).is_some_and(|r| matches!(r.status, 403 | 404)) => Ok(false),
        Err(err) => Err(err),
    }
}

/// What to store once there is no invitation to `room` any more.
fn ended(room: &str) -> Result<ChangeBatch> {
    let mut batch = ChangeBatch::new(vec![Change::InvitationEnded(room.into())]);
    batch.private.push(write::<()>(INVITES, room, None)?);
    Ok(batch)
}

/// Tell the account's other devices that a room is a chat with one person.
async fn mark_direct(client: &Client, me: &str, with: &Invitation, room: &str) -> Result<()> {
    let at = path(&["user", me, "account_data", "m.direct"]);
    let mut direct = found(client.get(&at).await)?.unwrap_or_else(|| json!({}));
    if !direct.is_object() {
        bail!("the list of direct chats can't be read");
    }
    let rooms = &mut direct[&with.from];
    if !rooms.is_array() {
        *rooms = json!([]);
    }
    if let Some(rooms) = rooms.as_array_mut()
        && !rooms.iter().any(|other| other == room)
    {
        rooms.push(json!(room));
        client.put(&at, &direct).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rooms_have_many_addresses() {
        let read = |typed| Address::read(typed).map(|address| (address.room, address.via));
        let at = |room: &str, via: &[&str]| {
            Some((
                room.to_string(),
                via.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            ))
        };
        assert_eq!(read(" #a:x.org "), at("#a:x.org", &[]));
        assert_eq!(read("a:x.org"), at("#a:x.org", &[]));
        assert_eq!(read("!a:x.org"), at("!a:x.org", &["x.org"]));
        assert_eq!(read("!newer"), at("!newer", &[]));
        let link = "https://matrix.to/#/%23a%3Ax.org?via=y.org&via=z.org";
        assert_eq!(read(link), at("#a:x.org", &["y.org", "z.org"]));
        let link = "https://matrix.to/#/!a:x.org/$message?via=y.org";
        assert_eq!(read(link), at("!a:x.org", &["y.org"]));
        assert_eq!(read("matrix:r/a:x.org?action=join"), at("#a:x.org", &[]));
        assert_eq!(
            read("matrix:roomid/a:x.org?via=y.org"),
            at("!a:x.org", &["y.org"])
        );
        assert_eq!(person(" @a:x.org ").as_deref(), Some("@a:x.org"));
        let link = "https://matrix.to/#/%40a%3Ax.org?via=x.org";
        assert_eq!(person(link).as_deref(), Some("@a:x.org"));
        assert_eq!(
            person("matrix:u/a:x.org?action=chat").as_deref(),
            Some("@a:x.org")
        );
        for room in ["@a", "@:x.org", "#a:x.org", "a:x.org", "matrix:r/a:x.org"] {
            assert_eq!(person(room), None, "{room}");
        }
        for wrong in [
            "",
            "#",
            "#a",
            "a room",
            "@a:x.org",
            "matrix:u/a:x.org",
            "https://matrix.to/#/@a:x.org",
        ] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }
}
