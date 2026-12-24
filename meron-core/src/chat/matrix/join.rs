//! Getting into rooms: invitations, addresses and links.

use anyhow::{Context, Result, bail};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Shared;
use super::http::{Client, escaped, found, path, refused};
use super::room::{INVITES, ROOM, Room, load, write};
use crate::chat::adapter::{Action, ChangeBatch, Sink};
use crate::chat::model::{Capabilities, Change, ConversationPatch};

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

impl Shared {
    pub(super) async fn do_action(&self, action: Action, sink: Sink) -> Result<Option<String>> {
        let (session, client) = self.client()?;
        match action {
            Action::Join { address } => {
                let address = Address::read(&address).context(
                    "That isn't the address of a room. It looks like #room:example.org.",
                )?;
                self.join(&client, &address, &sink).await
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
            Action::Decline { conversation } => {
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
        }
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
        // Syncing brings the rest, or has already. Until then nothing can be
        // sent: what is known may be from before the room was encrypted.
        let session = self.session()?;
        let turn = self.turn(&session).await?;
        if load::<Room>(&self.store, ROOM, id)?.is_none_or(|room| room.left) {
            let patch = ConversationPatch {
                joined: Some(true),
                invited_by: Some(String::new()),
                capabilities: Some(Capabilities::default()),
                ..ConversationPatch::new(id)
            };
            sink.commit(ChangeBatch::new(vec![Change::Conversation(patch)]))
                .await?;
        }
        turn.done();
        Ok(Some(id.into()))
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
