//! Signal's keys and sessions, in the account's private state.
//!
//! Decrypting a message uses up the key it was encrypted with, so what
//! changes here and the message have to be stored together: [`Keys::pending`]
//! holds changes back for the batch that has the message. Encrypting is the
//! other way round. A key that was used and forgotten would be used twice, so
//! [`Keys::direct`] stores each change before anything is sent.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use libsignal_service::pre_keys::{KyberPreKeyStoreExt, PreKeysStore, SignedPreKeyStoreExt};
use libsignal_service::protocol::*;
use libsignal_service::push_service::DEFAULT_DEVICE_ID;
use libsignal_service::session_store::SessionStoreExt;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;

use crate::chat::runtime::now_ms;
use crate::chat::store::{ChatStore, PrivateWrite};

/// Changes held back, by space and key. `None` removes.
type Pending = BTreeMap<(String, String), Option<Vec<u8>>>;

type Result<T> = std::result::Result<T, SignalProtocolError>;

/// An account has two identities: its own, and the one behind its phone
/// number. They share nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Identity {
    Aci,
    Pni,
}

/// The local half of an identity.
#[derive(Clone)]
pub(super) struct Own {
    pub pair: IdentityKeyPair,
    pub registration_id: u32,
    /// The account's id, and the key that all of its devices share.
    pub me: (String, IdentityKey),
}

#[derive(Default)]
struct State {
    /// `None` when changes go straight to the store.
    pending: Option<Pending>,
    /// The store didn't do what it was asked, whatever became of the error.
    failed: bool,
}

#[derive(Clone)]
pub(super) struct Keys {
    store: Arc<ChatStore>,
    identity: Identity,
    /// `None` while linking, before there is one.
    own: Option<Own>,
    state: Arc<Mutex<State>>,
}

impl Keys {
    /// Store every change at once.
    pub fn direct(store: Arc<ChatStore>, identity: Identity, own: Option<Own>) -> Self {
        Self {
            store,
            identity,
            own,
            state: Arc::default(),
        }
    }

    /// Hold changes back until [`Keys::take`].
    pub fn pending(store: Arc<ChatStore>, identity: Identity, own: Option<Own>) -> Self {
        let keys = Self::direct(store, identity, own);
        keys.state().pending = Some(BTreeMap::new());
        keys
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// The changes held back so far.
    pub fn take(&self) -> Vec<PrivateWrite> {
        let mut state = self.state();
        let pending = state.pending.replace(BTreeMap::new()).unwrap_or_default();
        pending
            .into_iter()
            .map(|((space, key), value)| PrivateWrite { space, key, value })
            .collect()
    }

    /// Forget the changes held back.
    pub fn discard(&self) {
        self.take();
    }

    /// Whose identity keys were replaced, and when, that nobody was told about,
    /// with what to store once they were.
    pub fn changed(&self) -> Result<(Vec<(String, i64)>, Vec<PrivateWrite>)> {
        let changed = self.all(CHANGED)?;
        let told = changed.keys().map(|key| PrivateWrite {
            space: self.space(CHANGED),
            key: key.clone(),
            value: None,
        });
        let told = told.collect();
        let changed = changed
            .into_iter()
            .filter_map(|(id, at)| Some((id, number(&at)?)))
            .collect();
        Ok((changed, told))
    }

    pub fn failed(&self) -> bool {
        self.state().failed
    }

    fn space(&self, name: &str) -> String {
        let identity = match self.identity {
            Identity::Aci => "aci",
            Identity::Pni => "pni",
        };
        format!("{identity}.{name}")
    }

    fn checked<T>(&self, result: anyhow::Result<T>) -> Result<T> {
        result.map_err(|err| {
            self.state().failed = true;
            SignalProtocolError::ApplicationCallbackError(
                "chat store",
                Box::new(StoreError(format!("{err:#}"))),
            )
        })
    }

    fn get(&self, space: &str, key: &str) -> Result<Option<Vec<u8>>> {
        let space = self.space(space);
        let held = self
            .state()
            .pending
            .as_ref()
            .and_then(|pending| pending.get(&(space.clone(), key.to_string())).cloned());
        match held {
            Some(value) => Ok(value),
            None => self.checked(self.store.private(&space, key)),
        }
    }

    fn all(&self, space: &str) -> Result<BTreeMap<String, Vec<u8>>> {
        let space = self.space(space);
        let mut all: BTreeMap<_, _> = self
            .checked(self.store.private_all(&space))?
            .into_iter()
            .collect();
        for ((held_space, key), value) in self.state().pending.iter().flatten() {
            if *held_space == space {
                match value {
                    Some(value) => all.insert(key.clone(), value.clone()),
                    None => all.remove(key),
                };
            }
        }
        Ok(all)
    }

    fn write(&self, writes: Vec<(&str, String, Option<Vec<u8>>)>) -> Result<()> {
        let writes: Vec<_> = writes
            .into_iter()
            .map(|(space, key, value)| PrivateWrite {
                space: self.space(space),
                key,
                value,
            })
            .collect();
        if let Some(pending) = &mut self.state().pending {
            for PrivateWrite { space, key, value } in writes {
                pending.insert((space, key), value);
            }
            return Ok(());
        }
        self.checked(self.store.write_private(&writes))
    }

    fn put(&self, space: &str, key: impl ToString, value: Vec<u8>) -> Result<()> {
        self.write(vec![(space, key.to_string(), Some(value))])
    }

    fn number(&self, name: &str) -> Result<Option<i64>> {
        Ok(self.get(META, name)?.as_deref().and_then(number))
    }

    fn set_number(&self, name: &str, value: i64) -> Result<()> {
        self.put(META, name, value.to_be_bytes().to_vec())
    }

    /// Note since when the one-time keys of a kind are no longer offered.
    fn mark_stale(&self, space: &str, stale: &str, since: DateTime<Utc>) -> Result<()> {
        let marked = self.all(stale)?;
        let since = since.timestamp_millis().to_be_bytes().to_vec();
        self.write(
            self.one_time(space)?
                .into_iter()
                .filter(|id| !marked.contains_key(id))
                .map(|id| (stale, id, Some(since.clone())))
                .collect(),
        )
    }

    fn one_time(&self, space: &str) -> Result<Vec<String>> {
        let mut last_resort = if space == KYBER {
            self.all(LAST_RESORT)?
        } else {
            BTreeMap::new()
        };
        let mut ids: Vec<String> = self.all(space)?.into_keys().collect();
        ids.retain(|id| last_resort.remove(id).is_none());
        Ok(ids)
    }

    /// Delete one-time keys not offered since before `threshold`, but leave
    /// `keep` of the kind.
    fn delete_stale(
        &self,
        space: &str,
        stale: &str,
        threshold: DateTime<Utc>,
        keep: usize,
    ) -> Result<()> {
        let mut old: Vec<(i64, String)> = self
            .all(stale)?
            .into_iter()
            .filter_map(|(id, since)| Some((number(&since)?, id)))
            .filter(|(since, _)| *since < threshold.timestamp_millis())
            .collect();
        old.sort();
        let spare = self.one_time(space)?.len().saturating_sub(keep);
        for (_, id) in old.into_iter().take(spare) {
            self.write(vec![(space, id.clone(), None), (stale, id, None)])?;
        }
        Ok(())
    }
}

#[derive(Debug)]
struct StoreError(String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

const SESSION: &str = "session";
const IDENTITY: &str = "identity";
const CHANGED: &str = "identity_changed";
const PRE_KEY: &str = "pre_key";
const PRE_KEY_STALE: &str = "pre_key_stale";
const SIGNED: &str = "signed_pre_key";
const KYBER: &str = "kyber_pre_key";
const KYBER_STALE: &str = "kyber_pre_key_stale";
/// Which Kyber keys can be used more than once.
const LAST_RESORT: &str = "kyber_last_resort";
const BASE_KEY: &str = "base_key";
const SENDER_KEY: &str = "sender_key";
const META: &str = "meta";

/// Whether a space holds keys of this device, rather than of other people.
pub(super) fn is_session(space: &str) -> bool {
    match space.split_once('.') {
        Some(("aci", name)) => name != IDENTITY && name != CHANGED,
        Some(("pni", _)) => true,
        _ => false,
    }
}

fn number(bytes: &[u8]) -> Option<i64> {
    Some(i64::from_be_bytes(bytes.try_into().ok()?))
}

fn address_key(address: &ProtocolAddress) -> String {
    format!("{}.{}", address.name(), u8::from(address.device_id()))
}

impl ProtocolStore for Keys {}

#[async_trait(?Send)]
impl IdentityKeyStore for Keys {
    async fn get_identity_key_pair(&self) -> Result<IdentityKeyPair> {
        self.own.as_ref().map(|own| own.pair).ok_or_else(not_linked)
    }

    async fn get_local_registration_id(&self) -> Result<u32> {
        self.own
            .as_ref()
            .map(|own| own.registration_id)
            .ok_or_else(not_linked)
    }

    async fn save_identity(
        &mut self,
        address: &ProtocolAddress,
        identity: &IdentityKey,
    ) -> Result<IdentityChange> {
        let known = self.get(IDENTITY, address.name())?;
        let new = identity.serialize().to_vec();
        if known.as_deref() == Some(&*new) {
            return Ok(IdentityChange::NewOrUnchanged);
        }
        let name = address.name().to_string();
        let mut writes = vec![(IDENTITY, name.clone(), Some(new))];
        if known.is_some() {
            // Kept with it: whatever this belongs to may yet fail.
            writes.push((CHANGED, name, Some(now_ms().to_be_bytes().to_vec())));
        }
        self.write(writes)?;
        Ok(IdentityChange::from_changed(known.is_some()))
    }

    /// New keys are accepted, as Signal's apps do for anyone not verified by
    /// hand, and the conversation says so. Except for this account's own: that
    /// one is known, and whoever has another is not one of its devices.
    async fn is_trusted_identity(
        &self,
        address: &ProtocolAddress,
        identity: &IdentityKey,
        _direction: Direction,
    ) -> Result<bool> {
        Ok(match &self.own {
            Some(Own { me: (id, key), .. }) if address.name() == id => identity == key,
            _ => true,
        })
    }

    async fn get_identity(&self, address: &ProtocolAddress) -> Result<Option<IdentityKey>> {
        self.get(IDENTITY, address.name())?
            .map(|key| IdentityKey::decode(&key))
            .transpose()
    }
}

fn not_linked() -> SignalProtocolError {
    SignalProtocolError::InvalidState("identity", "the account isn't linked".into())
}

#[async_trait(?Send)]
impl SessionStore for Keys {
    async fn load_session(&self, address: &ProtocolAddress) -> Result<Option<SessionRecord>> {
        self.get(SESSION, &address_key(address))?
            .map(|record| SessionRecord::deserialize(&record))
            .transpose()
    }

    async fn store_session(
        &mut self,
        address: &ProtocolAddress,
        record: &SessionRecord,
    ) -> Result<()> {
        self.put(SESSION, address_key(address), record.serialize()?)
    }
}

#[async_trait(?Send)]
impl SessionStoreExt for Keys {
    async fn get_sub_device_sessions(&self, name: &ServiceId) -> Result<Vec<DeviceId>> {
        let prefix = format!("{}.", name.service_id_string());
        Ok(self
            .all(SESSION)?
            .into_keys()
            .filter_map(|key| key.strip_prefix(&prefix)?.parse::<u8>().ok())
            .filter_map(|device| DeviceId::try_from(device).ok())
            .filter(|device| *device != *DEFAULT_DEVICE_ID)
            .collect())
    }

    async fn delete_session(&self, address: &ProtocolAddress) -> Result<()> {
        self.write(vec![(SESSION, address_key(address), None)])
    }

    async fn delete_all_sessions(&self, name: &ServiceId) -> Result<usize> {
        let prefix = format!("{}.", name.service_id_string());
        let sessions: Vec<_> = self
            .all(SESSION)?
            .into_keys()
            .filter(|key| key.starts_with(&prefix))
            .map(|key| (SESSION, key, None))
            .collect();
        let count = sessions.len();
        self.write(sessions)?;
        Ok(count)
    }
}

#[async_trait(?Send)]
impl PreKeyStore for Keys {
    async fn get_pre_key(&self, id: PreKeyId) -> Result<PreKeyRecord> {
        let record = self.get(PRE_KEY, &u32::from(id).to_string())?;
        PreKeyRecord::deserialize(&record.ok_or(SignalProtocolError::InvalidPreKeyId)?)
    }

    async fn save_pre_key(&mut self, id: PreKeyId, record: &PreKeyRecord) -> Result<()> {
        let id = u32::from(id).to_string();
        self.write(vec![
            (PRE_KEY, id.clone(), Some(record.serialize()?)),
            (PRE_KEY_STALE, id, None),
        ])
    }

    async fn remove_pre_key(&mut self, id: PreKeyId) -> Result<()> {
        let id = u32::from(id).to_string();
        self.write(vec![(PRE_KEY, id.clone(), None), (PRE_KEY_STALE, id, None)])
    }
}

#[async_trait(?Send)]
impl SignedPreKeyStore for Keys {
    async fn get_signed_pre_key(&self, id: SignedPreKeyId) -> Result<SignedPreKeyRecord> {
        let record = self.get(SIGNED, &u32::from(id).to_string())?;
        SignedPreKeyRecord::deserialize(&record.ok_or(SignalProtocolError::InvalidSignedPreKeyId)?)
    }

    async fn save_signed_pre_key(
        &mut self,
        id: SignedPreKeyId,
        record: &SignedPreKeyRecord,
    ) -> Result<()> {
        self.put(SIGNED, u32::from(id), record.serialize()?)
    }
}

#[async_trait(?Send)]
impl SignedPreKeyStoreExt for Keys {
    async fn load_signed_pre_keys(&self) -> Result<Vec<SignedPreKeyRecord>> {
        self.all(SIGNED)?
            .values()
            .map(|record| SignedPreKeyRecord::deserialize(record))
            .collect()
    }

    async fn remove_signed_pre_key(&mut self, id: SignedPreKeyId) -> Result<()> {
        self.write(vec![(SIGNED, u32::from(id).to_string(), None)])
    }
}

#[async_trait(?Send)]
impl KyberPreKeyStore for Keys {
    async fn get_kyber_pre_key(&self, id: KyberPreKeyId) -> Result<KyberPreKeyRecord> {
        let record = self.get(KYBER, &u32::from(id).to_string())?;
        KyberPreKeyRecord::deserialize(&record.ok_or(SignalProtocolError::InvalidKyberPreKeyId)?)
    }

    async fn save_kyber_pre_key(
        &mut self,
        id: KyberPreKeyId,
        record: &KyberPreKeyRecord,
    ) -> Result<()> {
        let id = u32::from(id).to_string();
        self.write(vec![
            (KYBER, id.clone(), Some(record.serialize()?)),
            (KYBER_STALE, id.clone(), None),
            (LAST_RESORT, id, None),
        ])
    }

    /// A one-time key is gone once used. The last resort may be used again,
    /// but never twice with the same base key: that is a replay.
    async fn mark_kyber_pre_key_used(
        &mut self,
        id: KyberPreKeyId,
        ec_id: SignedPreKeyId,
        base_key: &PublicKey,
    ) -> Result<()> {
        let id = u32::from(id).to_string();
        if self.get(LAST_RESORT, &id)?.is_none() {
            return self.write(vec![(KYBER, id.clone(), None), (KYBER_STALE, id, None)]);
        }
        let seen = format!("{id}.{}.{}", u32::from(ec_id), hex(&base_key.serialize()));
        if self.get(BASE_KEY, &seen)?.is_some() {
            return Err(SignalProtocolError::InvalidMessage(
                CiphertextMessageType::PreKey,
                "reused base key".into(),
            ));
        }
        self.put(BASE_KEY, seen, Vec::new())
    }
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn unhex(text: &str) -> Option<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

#[async_trait(?Send)]
impl KyberPreKeyStoreExt for Keys {
    async fn store_last_resort_kyber_pre_key(
        &mut self,
        id: KyberPreKeyId,
        record: &KyberPreKeyRecord,
    ) -> Result<()> {
        let id = u32::from(id).to_string();
        self.write(vec![
            (KYBER, id.clone(), Some(record.serialize()?)),
            (LAST_RESORT, id, Some(Vec::new())),
        ])
    }

    async fn load_last_resort_kyber_pre_keys(&self) -> Result<Vec<KyberPreKeyRecord>> {
        let last_resort = self.all(LAST_RESORT)?;
        self.all(KYBER)?
            .iter()
            .filter(|(id, _)| last_resort.contains_key(*id))
            .map(|(_, record)| KyberPreKeyRecord::deserialize(record))
            .collect()
    }

    async fn remove_kyber_pre_key(&mut self, id: KyberPreKeyId) -> Result<()> {
        let id = u32::from(id).to_string();
        let prefix = format!("{id}.");
        let mut writes: Vec<_> = self
            .all(BASE_KEY)?
            .into_keys()
            .filter(|seen| seen.starts_with(&prefix))
            .map(|seen| (BASE_KEY, seen, None))
            .collect();
        for space in [KYBER, KYBER_STALE, LAST_RESORT] {
            writes.push((space, id.clone(), None));
        }
        self.write(writes)
    }

    async fn mark_stale_one_time_kyber_pre_keys(&mut self, since: DateTime<Utc>) -> Result<()> {
        self.mark_stale(KYBER, KYBER_STALE, since)
    }

    async fn delete_all_stale_one_time_kyber_pre_keys(
        &mut self,
        threshold: DateTime<Utc>,
        keep: usize,
    ) -> Result<()> {
        self.delete_stale(KYBER, KYBER_STALE, threshold, keep)
    }
}

#[async_trait(?Send)]
impl SenderKeyStore for Keys {
    async fn store_sender_key(
        &mut self,
        sender: &ProtocolAddress,
        distribution: Uuid,
        record: &SenderKeyRecord,
    ) -> Result<()> {
        let key = format!("{}:{distribution}", address_key(sender));
        self.put(SENDER_KEY, key, record.serialize()?)
    }

    async fn load_sender_key(
        &mut self,
        sender: &ProtocolAddress,
        distribution: Uuid,
    ) -> Result<Option<SenderKeyRecord>> {
        self.get(
            SENDER_KEY,
            &format!("{}:{distribution}", address_key(sender)),
        )?
        .map(|record| SenderKeyRecord::deserialize(&record))
        .transpose()
    }
}

#[async_trait(?Send)]
impl PreKeysStore for Keys {
    async fn last_pre_key_id(&self) -> Result<u32> {
        Ok(self.number("last_pre_key")?.unwrap_or(0) as u32)
    }

    async fn set_last_pre_key_id(&mut self, id: u32) -> Result<()> {
        self.set_number("last_pre_key", id.into())
    }

    async fn last_signed_pre_key_id(&self) -> Result<u32> {
        Ok(self.number("last_signed_pre_key")?.unwrap_or(0) as u32)
    }

    async fn set_last_signed_pre_key_id(&mut self, id: u32) -> Result<()> {
        self.set_number("last_signed_pre_key", id.into())
    }

    async fn last_pq_pre_key_id(&self) -> Result<u32> {
        Ok(self.number("last_kyber_pre_key")?.unwrap_or(0) as u32)
    }

    async fn set_last_pq_pre_key_id(&mut self, id: u32) -> Result<()> {
        self.set_number("last_kyber_pre_key", id.into())
    }

    async fn active_signed_prekey_id(&self) -> Result<Option<SignedPreKeyId>> {
        Ok(self
            .number("active_signed_pre_key")?
            .map(|id| (id as u32).into()))
    }

    async fn active_last_resort_kyber_prekey_id(&self) -> Result<Option<KyberPreKeyId>> {
        Ok(self
            .number("active_kyber_pre_key")?
            .map(|id| (id as u32).into()))
    }

    async fn set_active_signed_prekey_id(&mut self, id: SignedPreKeyId) -> Result<()> {
        self.set_number("active_signed_pre_key", u32::from(id).into())
    }

    async fn set_active_last_resort_kyber_prekey_id(&mut self, id: KyberPreKeyId) -> Result<()> {
        self.set_number("active_kyber_pre_key", u32::from(id).into())
    }

    async fn last_prekey_rotation(&self) -> Result<Option<DateTime<Utc>>> {
        Ok(self
            .number("rotated_at")?
            .and_then(DateTime::from_timestamp_millis))
    }

    async fn set_last_prekey_rotation(&mut self, at: DateTime<Utc>) -> Result<()> {
        self.set_number("rotated_at", at.timestamp_millis())
    }

    async fn mark_stale_one_time_ec_pre_keys(&mut self, since: DateTime<Utc>) -> Result<()> {
        self.mark_stale(PRE_KEY, PRE_KEY_STALE, since)
    }

    async fn delete_all_stale_one_time_ec_pre_keys(
        &mut self,
        threshold: DateTime<Utc>,
        keep: usize,
    ) -> Result<()> {
        self.delete_stale(PRE_KEY, PRE_KEY_STALE, threshold, keep)
    }
}
