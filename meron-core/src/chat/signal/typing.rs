//! Telling others that this account is writing.

use anyhow::Result;
use libsignal_service::proto::{TypingMessage, typing_message::Action};
use std::collections::HashMap;
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

use super::Shared;
use super::account::{ACCEPTED, BLOCKED, Group};
use super::convert::group_bytes;
use super::keys::{Identity, Keys};

/// Signal's apps show it for 15 seconds, and say it again after 10.
const AGAIN_AFTER: Duration = Duration::from_secs(9);
/// It goes to each member by itself, and holds up messages meanwhile.
const LARGEST_GROUP: usize = 20;

impl Shared {
    fn typing(&self) -> MutexGuard<'_, HashMap<String, Instant>> {
        self.typing.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub(super) async fn tell_typing(&self, conversation: &str, active: bool) -> Result<()> {
        {
            let mut told = self.typing();
            told.retain(|_, at| at.elapsed() < AGAIN_AFTER);
            // Who hasn't been told lately needn't be told that it is over.
            if active == told.contains_key(conversation) {
                return Ok(());
            }
            match active {
                true => told.insert(conversation.into(), Instant::now()),
                false => told.remove(conversation),
            };
        }
        let account = self.account()?;
        let me = account.me();
        // A stranger isn't told until the user has answered them.
        if account.typing_indicators != Some(true)
            || conversation == me
            || self.store.private(ACCEPTED, conversation)?.is_none()
            || self.store.private(BLOCKED, conversation)?.is_some()
            // Some may have left the group since.
            || !self.knows_members(conversation)?
        {
            return Ok(());
        }
        let group = Group::load(&self.store, conversation)?;
        let to: Vec<String> = match &group {
            Some(group) if group.ended || !group.has(&me) || !group.may_write(&me) => {
                return Ok(());
            }
            Some(group) => {
                let others = group.members.iter().filter(|id| **id != me);
                others.cloned().collect()
            }
            None if conversation.starts_with("group:") => return Ok(()),
            None => vec![conversation.into()],
        };
        if to.is_empty() || to.len() > LARGEST_GROUP {
            return Ok(());
        }
        let link = self.link()?;
        // Whatever is being sent or received matters more.
        let Ok(_turn) = self.store.private_turn.clone().try_lock_owned() else {
            self.typing().remove(conversation);
            return Ok(());
        };
        let keys = Keys::direct(self.store.clone(), Identity::Aci, Some(account.own_aci()?));
        let to = to.iter().map(|id| self.recipient(id));
        let to = to.collect::<Result<Vec<_>>>()?;
        let sent = self.timestamps(1);
        let message = TypingMessage {
            timestamp: Some(sent),
            action: Some(if active {
                Action::Started
            } else {
                Action::Stopped
            } as i32),
            group_id: group
                .map(|group| group_bytes(&group.master_key))
                .transpose()?,
        };
        let is_group = message.group_id.is_some();
        link.send(keys, to, message.into(), sent, is_group).await?;
        Ok(())
    }
}
