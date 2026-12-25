//! What Meron keeps about a linked Signal account besides its keys and
//! sessions: who it is, its groups, and whom it has blocked.

use anyhow::{Context, Result};
use libsignal_service::configuration::{ServiceCredentials, SignalServers};
use libsignal_service::master_key::{MasterKey, StorageServiceKey};
use libsignal_service::prelude::ProfileKey;
use libsignal_service::protocol::{Aci, DeviceId, IdentityKeyPair, Pni, ServiceId};
use libsignal_service::push_service::ServiceIds;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::keys::Own;
use crate::chat::store::{ChatStore, PrivateWrite};

/// Stored as JSON, whose reader skips fields it doesn't know. Never printed:
/// this is the account.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Account {
    pub servers: SignalServers,
    pub phone: String,
    pub aci: Uuid,
    pub pni: Uuid,
    pub device: u8,
    pub password: String,
    pub registration_id: u32,
    pub pni_registration_id: u32,
    pub aci_keys: Vec<u8>,
    pub pni_keys: Vec<u8>,
    pub profile_key: [u8; 32],
    /// Opens the contacts and groups that Signal keeps for the account.
    pub master_key: Option<[u8; 32]>,
    /// Whether to tell others what was read, as set on the phone.
    pub read_receipts: bool,
    /// And when this account is writing. Not known until Signal's records of
    /// the account are here.
    #[serde(default)]
    pub typing_indicators: Option<bool>,
}

impl Account {
    pub fn load(store: &ChatStore) -> Result<Option<Self>> {
        load(store, ACCOUNT, "")
    }

    pub fn write(&self) -> Result<PrivateWrite> {
        write(ACCOUNT, "", Some(self))
    }

    pub fn ids(&self) -> ServiceIds {
        ServiceIds {
            aci: self.aci,
            pni: self.pni,
        }
    }

    pub fn aci(&self) -> Aci {
        self.ids().aci()
    }

    pub fn pni(&self) -> Pni {
        self.ids().pni()
    }

    /// The account as an actor, and its conversation with itself.
    pub fn me(&self) -> String {
        self.aci().service_id_string()
    }

    pub fn device(&self) -> Result<DeviceId> {
        DeviceId::try_from(self.device).context("the account has no valid device id")
    }

    pub fn own_aci(&self) -> Result<Own> {
        let pair = IdentityKeyPair::try_from(&*self.aci_keys)?;
        Ok(Own {
            pair,
            registration_id: self.registration_id,
            me: (self.me(), *pair.identity_key()),
        })
    }

    pub fn own_pni(&self) -> Result<Own> {
        Ok(Own {
            pair: IdentityKeyPair::try_from(&*self.pni_keys)?,
            registration_id: self.pni_registration_id,
            me: self.own_aci()?.me,
        })
    }

    pub fn credentials(&self) -> Result<ServiceCredentials> {
        Ok(ServiceCredentials {
            aci: Some(self.aci),
            pni: Some(self.pni),
            phonenumber: self.phone.parse().ok().context("not a phone number")?,
            password: Some(self.password.clone()),
            device_id: Some(self.device()?),
        })
    }

    pub fn storage_key(&self) -> Option<StorageServiceKey> {
        let inner = self.master_key?;
        Some(StorageServiceKey::from_master_key(&MasterKey { inner }))
    }
}

/// A group as of `revision`. Members are ACIs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Group {
    pub master_key: Vec<u8>,
    pub revision: u32,
    pub title: String,
    pub members: Vec<String>,
    pub admins: Vec<String>,
    /// Only admins may write.
    pub announcements: bool,
    pub ended: bool,
    /// How long its messages last, in seconds.
    pub timer: u32,
}

impl Group {
    pub fn load(store: &ChatStore, conversation: &str) -> Result<Option<Self>> {
        load(store, GROUPS, conversation)
    }

    pub fn has(&self, id: &str) -> bool {
        self.members.iter().any(|member| member == id)
    }

    pub fn may_write(&self, id: &str) -> bool {
        !self.announcements || self.admins.iter().any(|admin| admin == id)
    }
}

/// How long messages in a conversation last. Between two people every message
/// states it, and one that doesn't turns it off for both. A group's is part of
/// the group.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Timer {
    pub seconds: u32,
    /// Grows with each change, so that the last one wins.
    pub version: u32,
}

impl Timer {
    pub fn load(store: &ChatStore, conversation: &str) -> Result<Self> {
        Ok(load(store, TIMERS, conversation)?.unwrap_or_default())
    }

    pub fn millis(self) -> Option<i64> {
        (self.seconds > 0).then_some(i64::from(self.seconds) * 1000)
    }
}

pub(super) const ACCOUNT: &str = "account";
/// By conversation.
pub(super) const GROUPS: &str = "groups";
/// Groups that the server was asked about since this device was linked. While it
/// wasn't, people may have left whom nothing should reach any more.
pub(super) const ASKED: &str = "asked_groups";
pub(super) const TIMERS: &str = "timers";
/// Conversations, which for people are their ACIs. A blocked person's messages
/// still arrive: the server doesn't know who sent them. With when that was, if
/// it was done here.
pub(super) const BLOCKED: &str = "blocked";
/// Conversations the user has taken up, here or on the phone.
pub(super) const ACCEPTED: &str = "accepted";
/// By ACI: what opens their name, and lets Meron write without saying to
/// Signal's servers who it is.
pub(super) const PROFILE_KEYS: &str = "profile_keys";
/// By ACI: people the user looked up, who have no name yet but how they were
/// found.
pub(super) const LOOKED_UP: &str = "looked_up";
/// By ACI: people who wrote to this account's phone number, with the times of the
/// messages since that told them whose it is. Until one has arrived, answers
/// look to them like another person's.
pub(super) const BY_NUMBER: &str = "by_number";
/// By transaction: which members of a group a message has reached.
pub(super) const DELIVERED: &str = "delivered";
/// By transaction: where the files of a message on its way were uploaded to,
/// and when.
pub(super) const UPLOADED: &str = "uploaded";
/// By the time of a message Meron sent: whom it reached, who may ask for it
/// again.
pub(super) const SENT: &str = "sent";
/// When Meron last started over with a device it couldn't understand, and how
/// often it has sent a message again.
pub(super) const RESETS: &str = "resets";
pub(super) const STORAGE: &str = "storage";

pub(super) fn load<T: DeserializeOwned>(
    store: &ChatStore,
    space: &str,
    key: &str,
) -> Result<Option<T>> {
    store
        .private(space, key)?
        .map(|json| {
            serde_json::from_slice(&json).with_context(|| format!("read what is stored in {space}"))
        })
        .transpose()
}

pub(super) fn write<T: Serialize>(
    space: &str,
    key: &str,
    value: Option<&T>,
) -> Result<PrivateWrite> {
    Ok(PrivateWrite {
        space: space.into(),
        key: key.into(),
        value: value.map(serde_json::to_vec).transpose()?,
    })
}

pub(super) fn profile_key(store: &ChatStore, aci: &str) -> Result<Option<ProfileKey>> {
    Ok(store
        .private(PROFILE_KEYS, aci)?
        .and_then(|key| key.try_into().ok())
        .map(ProfileKey::create))
}

/// Whether it isn't known what somebody calls themselves.
pub(super) fn is_nameless(store: &ChatStore, aci: &str) -> Result<bool> {
    Ok(store.actor_name(aci)?.is_none() || store.private(LOOKED_UP, aci)?.is_some())
}

pub(super) fn service_id(aci: &str) -> Result<ServiceId> {
    Aci::parse_from_service_id_string(aci)
        .map(ServiceId::from)
        .with_context(|| format!("not a Signal account id: {aci:?}"))
}
