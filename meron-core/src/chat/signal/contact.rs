//! Beginning a chat with somebody by their username. Phone numbers are looked up
//! by a part of libsignal that Meron can't have: see `Cargo.toml`.

use anyhow::{Context, Result, bail};
use libsignal_service::protocol::Username;

use super::Shared;
use super::account::{BLOCKED, LOOKED_UP, write};
use super::convert::direct;
use crate::chat::adapter::{ChangeBatch, Sink};
use crate::chat::model::{ActorPatch, Change, ConversationPatch};

impl Shared {
    pub(super) async fn write_to(&self, typed: &str, sink: Sink) -> Result<Option<String>> {
        let name = typed.trim();
        let name = name.strip_prefix('@').unwrap_or(name);
        if name.starts_with('+') {
            bail!("Meron can't look up phone numbers on Signal. Ask for their username.");
        }
        let username = Username::new(name).ok();
        let username =
            username.context("That isn't a username. It has a number at its end, as in ada.42.")?;
        let found = self.link()?.find(&username).await?;
        let Some(aci) = found else {
            bail!("Nobody on Signal has this username.");
        };
        let id = aci.service_id_string();
        if self.store.private(BLOCKED, &id)?.is_some() {
            bail!("You have blocked them. Undo that on your phone first.");
        }
        let _turn = self.store.private_turn.clone().lock_owned().await;
        let mut batch = ChangeBatch::default();
        if self.store.actor_name(&id)?.is_none() {
            // Their own name is for those they have written to.
            batch.private.push(write(LOOKED_UP, &id, Some(&true))?);
            batch.changes.push(Change::Actor(ActorPatch {
                name: Some(username.to_string()),
                ..ActorPatch::new(&id)
            }));
        }
        batch.changes.push(Change::Conversation(ConversationPatch {
            joined: Some(true),
            ..direct(&id)
        }));
        sink.commit(batch).await?;
        Ok(Some(id))
    }
}
