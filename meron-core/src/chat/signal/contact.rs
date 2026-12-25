//! Answering strangers, and beginning a chat with somebody by their username. Phone numbers are looked up
//! by a part of libsignal that Meron can't have: see `Cargo.toml`.

use anyhow::{Context, Result, bail};
use libsignal_service::content::sync_message::{MessageRequestResponse, message_request_response};
use libsignal_service::content::{ContentBody, SyncMessage};
use libsignal_service::protocol::{Aci, Username};
use message_request_response::Type;

use super::Shared;
use super::account::{Account, BLOCKED, Group, LOOKED_UP, write};
use super::convert::{Answer, answered, direct};
use super::keys::{Identity, Keys, unhex};
use super::library::{fetched_group, left_job};
use crate::chat::adapter::{ChangeBatch, Sink};
use crate::chat::model::{ActorPatch, Change, ConversationPatch};
use crate::chat::runtime::now_ms;

impl Shared {
    pub(super) async fn accept(&self, id: &str, sink: Sink) -> Result<()> {
        let _turn = self.store.private_turn.clone().lock_owned().await;
        let mut batch = ChangeBatch::default();
        // Accepting it twice does no harm.
        self.tell_devices(&self.account()?, id, Type::Accept)
            .await?;
        let answer = Answer {
            accept: true,
            block: false,
            delete: false,
        };
        answered(&self.store, &mut batch, id, answer)?;
        sink.commit(batch).await
    }

    /// Delete a chat a stranger began. A group is left as well: what is written
    /// there would bring it back.
    pub(super) async fn decline(&self, id: &str, block: bool, sink: Sink) -> Result<()> {
        let _turn = self.store.private_turn.clone().lock_owned().await;
        if self.store.is_request(id)? != Some(true) {
            bail!("This was already answered on another device.");
        }
        let account = self.account()?;
        let mut batch = ChangeBatch::default();
        let group = Group::load(&self.store, id)?;
        if group.is_none() && !self.is_looked_up(id)? {
            bail!("Meron is still looking up this group. Try again in a moment.");
        }
        if let Some(group) = group {
            let left = self.link()?.leave_group(&group.master_key).await?;
            if let Some(change) = left {
                let me = account.me();
                let others: Vec<_> = group.members.into_iter().filter(|id| *id != me).collect();
                // Now: after another try nobody would know what to tell them.
                let mut told = ChangeBatch::default();
                told.jobs.push(left_job(id, &change, &others)?);
                sink.commit(told).await?;
            }
            batch = fetched_group(&self.store, &account, &group.master_key, None)?.batch;
        }
        let kind = match block {
            true => Type::BlockAndDelete,
            false => Type::Delete,
        };
        self.tell_devices(&account, id, kind).await?;
        let answer = Answer {
            accept: false,
            block,
            delete: true,
        };
        answered(&self.store, &mut batch, id, answer)?;
        if block {
            batch.private.push(write(BLOCKED, id, Some(&now_ms()))?);
        }
        sink.commit(batch).await
    }

    /// The phone keeps the list of who was accepted and blocked.
    async fn tell_devices(&self, account: &Account, id: &str, kind: Type) -> Result<()> {
        let mut response = MessageRequestResponse {
            r#type: Some(kind as i32),
            ..MessageRequestResponse::default()
        };
        match id.strip_prefix("group:") {
            Some(id) => response.group_id = Some(unhex(id).context("not a group id")?),
            None => {
                let aci = Aci::parse_from_service_id_string(id).context("not a person")?;
                response.thread_aci = Some(id.into());
                response.thread_aci_binary = Some(aci.service_id_binary());
            }
        }
        let keys = Keys::direct(self.store.clone(), Identity::Aci, Some(account.own_aci()?));
        let to = vec![self.recipient(&account.me())?];
        let body = ContentBody::SynchronizeMessage(SyncMessage::from(response));
        let link = self.link()?;
        let results = link.send(keys, to, body, self.timestamps(1), false).await?;
        match results.iter().all(|result| result.is_ok()) {
            true => Ok(()),
            false => bail!("Signal couldn't be reached. Try again."),
        }
    }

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
        let username = username.to_string();
        self.write_to_actor(&aci.service_id_string(), Some(username), sink)
            .await
    }

    /// Show the chat with somebody. `username` is what to call them until they
    /// have a name.
    pub(super) async fn write_to_actor(
        &self,
        id: &str,
        username: Option<String>,
        sink: Sink,
    ) -> Result<Option<String>> {
        Aci::parse_from_service_id_string(id).context("not somebody on Signal")?;
        if self.store.private(BLOCKED, id)?.is_some() {
            bail!("You have blocked them. Undo that on your phone first.");
        }
        let _turn = self.store.private_turn.clone().lock_owned().await;
        let mut batch = ChangeBatch::default();
        if let Some(username) = username
            && self.store.actor_name(id)?.is_none()
        {
            // Their own name is for those they have written to.
            batch.private.push(write(LOOKED_UP, id, Some(&true))?);
            batch.changes.push(Change::Actor(ActorPatch {
                name: Some(username),
                ..ActorPatch::new(id)
            }));
        }
        batch.changes.push(Change::Conversation(ConversationPatch {
            joined: Some(true),
            ..direct(id)
        }));
        sink.commit(batch).await?;
        Ok(Some(id.into()))
    }
}
