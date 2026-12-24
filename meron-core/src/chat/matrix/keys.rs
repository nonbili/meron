//! Matrix's encryption keys and sessions, in the account's private state.
//!
//! A sync answer brings keys and the messages they open. The server forgets
//! the keys once the next sync names that answer, so they have to be stored
//! together with it: between [`Keys::hold`] and [`Keys::take`] changes are held
//! back for the batch that has the rest. At any other time each is stored at
//! once, as a key that was used and forgotten would be used twice.

use async_trait::async_trait;
use matrix_sdk_crypto::olm::{
    Account, Curve25519PublicKey, InboundGroupSession, OlmMessageHash, OutboundGroupSession,
    PrivateCrossSigningIdentity, SenderDataType, Session, StaticAccountData,
};
use matrix_sdk_crypto::store::types::{
    BackupKeys, Changes, DehydratedDeviceKey, PendingChanges, RoomKeyCounts, RoomKeyWithheldEntry,
    RoomPendingKeyBundleDetails, RoomSettings, StoredRoomKeyBundleData, TrackedUser,
};
use matrix_sdk_crypto::store::{CryptoStore, CryptoStoreError};
use matrix_sdk_crypto::{DeviceData, GossipRequest, SecretInfo, UserIdentityData};
use ruma::events::secret::request::SecretName;
use ruma::{DeviceId, OwnedDeviceId, RoomId, TransactionId, UserId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use zeroize::Zeroizing;

use crate::chat::store::{ChatStore, PrivateWrite};

type Result<T> = std::result::Result<T, CryptoStoreError>;

/// Changes held back, by space and key. `None` removes.
type Pending = BTreeMap<(String, String), Option<Vec<u8>>>;

/// All spaces here start with this.
const PREFIX: &str = "olm.";
/// What there is one of, by name.
const ONE: &str = "one";
const ACCOUNT: &str = "account";
const CROSS_SIGNING: &str = "cross_signing";
const BACKUP_KEY: &str = "backup_key";
const BACKUP_VERSION: &str = "backup_version";
const DEHYDRATED: &str = "dehydrated";
const NEXT_BATCH: &str = "next_batch";
/// With one other device, by its key and the session's id.
const SESSION: &str = "session";
/// What opens messages in a room, by room and session id.
const ROOM_KEY: &str = "room_key";
/// The same by the device it is from and how far that is trusted.
const ROOM_KEY_FROM: &str = "room_key_from";
/// The backup that has a room key.
const BACKED_UP: &str = "backed_up";
/// What closes our messages in a room.
const SENDING: &str = "sending";
const DEVICE: &str = "device";
const IDENTITY: &str = "identity";
const TRACKED: &str = "tracked";
const SEEN: &str = "seen";
const REQUEST: &str = "request";
const REQUEST_FOR: &str = "request_for";
const WITHHELD: &str = "withheld";
const SECRET: &str = "secret";
const ROOM: &str = "room";
const BUNDLE: &str = "bundle";
const BUNDLE_PENDING: &str = "bundle_pending";
const DOWNLOADED: &str = "downloaded";
const CUSTOM: &str = "custom";

/// Whether a space holds keys of this device. All here do: what is known of
/// other people is asked for again.
pub(super) fn is_session(space: &str) -> bool {
    space.starts_with(PREFIX)
}

#[derive(Debug)]
struct StoreError(String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "chat store: {}", self.0)
    }
}

impl std::error::Error for StoreError {}

fn failed(err: anyhow::Error) -> CryptoStoreError {
    CryptoStoreError::backend(StoreError(format!("{err:#}")))
}

/// No id has a line break in it.
fn pair(first: impl AsRef<str>, second: impl AsRef<str>) -> String {
    format!("{}\n{}", first.as_ref(), second.as_ref())
}

fn from_device(key: &str, trust: SenderDataType) -> String {
    pair(key, (trust as u8).to_string())
}

fn wanted(info: &SecretInfo) -> Result<String> {
    Ok(serde_json::to_string(info)?)
}

#[derive(Default)]
struct State {
    /// `None` when changes go straight to the store.
    held: Option<Pending>,
    /// Who we are, once an account is loaded or saved.
    me: Option<StaticAccountData>,
}

pub(super) struct Keys {
    store: Arc<ChatStore>,
    state: Mutex<State>,
    /// Taken by changes that depend on what is stored.
    turn: tokio::sync::Mutex<()>,
}

/// Names nothing that is in it.
impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keys(..)")
    }
}

/// Changes to store together.
#[derive(Default)]
struct Writes(Pending);

impl Writes {
    fn raw(&mut self, space: &str, key: impl Into<String>, value: Option<Vec<u8>>) {
        self.0
            .insert((format!("{PREFIX}{space}"), key.into()), value);
    }

    fn put(&mut self, space: &str, key: impl Into<String>, value: &impl Serialize) -> Result<()> {
        self.raw(space, key, Some(serde_json::to_vec(value)?));
        Ok(())
    }

    fn remove(&mut self, space: &str, key: impl Into<String>) {
        self.raw(space, key, None);
    }
}

impl Keys {
    pub fn new(store: Arc<ChatStore>) -> Self {
        Self {
            store,
            state: Mutex::default(),
            turn: tokio::sync::Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Hold changes back from now on.
    pub fn hold(&self) {
        self.state().held.get_or_insert_default();
    }

    /// The changes held back, which no longer count here until they are
    /// stored. Later ones are stored at once.
    pub fn take(&self) -> Vec<PrivateWrite> {
        let held = self.state().held.take().unwrap_or_default();
        held.into_iter()
            .map(|((space, key), value)| PrivateWrite { space, key, value })
            .collect()
    }

    fn raw(&self, space: &str, key: &str) -> Result<Option<Vec<u8>>> {
        let space = format!("{PREFIX}{space}");
        if let Some(held) = &self.state().held
            && let Some(value) = held.get(&(space.clone(), key.to_string()))
        {
            return Ok(value.clone());
        }
        self.store.private(&space, key).map_err(failed)
    }

    fn get<T: DeserializeOwned>(&self, space: &str, key: &str) -> Result<Option<T>> {
        let value = self.raw(space, key)?;
        Ok(value
            .map(|value| serde_json::from_slice(&value))
            .transpose()?)
    }

    /// Everything whose key starts with `prefix`, in order.
    fn under(&self, space: &str, prefix: &str) -> Result<BTreeMap<String, Vec<u8>>> {
        let space = format!("{PREFIX}{space}");
        let stored = self.store.private_under(&space, prefix).map_err(failed)?;
        let mut all: BTreeMap<_, _> = stored.into_iter().collect();
        for ((held_space, key), value) in self.state().held.iter().flatten() {
            if *held_space == space && key.starts_with(prefix) {
                match value {
                    Some(value) => all.insert(key.clone(), value.clone()),
                    None => all.remove(key),
                };
            }
        }
        Ok(all)
    }

    fn list<T: DeserializeOwned>(&self, space: &str, prefix: &str) -> Result<Vec<T>> {
        self.under(space, prefix)?
            .values()
            .map(|value| Ok(serde_json::from_slice(value)?))
            .collect()
    }

    fn write(&self, writes: Writes) -> Result<()> {
        if writes.0.is_empty() {
            return Ok(());
        }
        if let Some(held) = &mut self.state().held {
            held.extend(writes.0);
            return Ok(());
        }
        let writes: Vec<_> = writes
            .0
            .into_iter()
            .map(|((space, key), value)| PrivateWrite { space, key, value })
            .collect();
        self.store.write_private(&writes).map_err(failed)
    }

    fn me(&self) -> Result<StaticAccountData> {
        self.state()
            .me
            .clone()
            .ok_or(CryptoStoreError::AccountUnset)
    }

    /// The room keys at these places, without any that are gone.
    fn room_keys(&self, places: impl Iterator<Item = String>) -> Result<Vec<InboundGroupSession>> {
        places
            .filter_map(|place| self.get(ROOM_KEY, &place).transpose())
            .map(|pickle| Ok(InboundGroupSession::from_pickle(pickle?)?))
            .collect()
    }

    async fn put_room_key(&self, writes: &mut Writes, key: &InboundGroupSession) -> Result<()> {
        let place = pair(key.room_id(), key.session_id());
        let sender = key.sender_key().to_base64();
        let entry = |trust| pair(from_device(&sender, trust), key.session_id());
        // How far its sender is trusted can have changed.
        if let Some(pickle) = self.get(ROOM_KEY, &place)? {
            let old = InboundGroupSession::from_pickle(pickle)?;
            let from = from_device(&old.sender_key().to_base64(), old.sender_data_type());
            writes.remove(ROOM_KEY_FROM, pair(from, key.session_id()));
        }
        writes.put(ROOM_KEY, place.clone(), &key.pickle().await)?;
        writes.put(ROOM_KEY_FROM, entry(key.sender_data_type()), &place)
    }

    fn put_request(&self, writes: &mut Writes, request: &GossipRequest) -> Result<()> {
        let id = request.request_id.as_str();
        let wanted = wanted(&request.info)?;
        // A new one for the same takes the old one's place.
        if let Some(old) = self.get::<String>(REQUEST_FOR, &wanted)?
            && old != id
        {
            writes.remove(REQUEST, old);
        }
        writes.put(REQUEST, id, request)?;
        writes.put(REQUEST_FOR, wanted, &id)
    }
}

#[async_trait]
impl CryptoStore for Keys {
    type Error = CryptoStoreError;

    async fn load_account(&self) -> Result<Option<Account>> {
        let Some(pickle) = self.get(ONE, ACCOUNT)? else {
            return Ok(None);
        };
        let account = Account::from_pickle(pickle)?;
        self.state().me = Some(account.static_data().clone());
        Ok(Some(account))
    }

    async fn load_identity(&self) -> Result<Option<PrivateCrossSigningIdentity>> {
        self.get(ONE, CROSS_SIGNING)?
            .map(PrivateCrossSigningIdentity::from_pickle)
            .transpose()
            .map_err(|_| CryptoStoreError::UnpicklingError)
    }

    async fn save_pending_changes(&self, changes: PendingChanges) -> Result<()> {
        let Some(account) = changes.account else {
            return Ok(());
        };
        let mut writes = Writes::default();
        writes.put(ONE, ACCOUNT, &account.pickle())?;
        self.write(writes)?;
        self.state().me = Some(account.static_data().clone());
        Ok(())
    }

    async fn save_changes(&self, changes: Changes) -> Result<()> {
        let _turn = self.turn.lock().await;
        let mut writes = Writes::default();
        if let Some(identity) = changes.private_identity {
            writes.put(ONE, CROSS_SIGNING, &identity.pickle().await)?;
        }
        if let Some(version) = changes.backup_version {
            writes.put(ONE, BACKUP_VERSION, &version)?;
        }
        if let Some(key) = changes.backup_decryption_key {
            writes.put(ONE, BACKUP_KEY, &key)?;
        }
        if let Some(key) = changes.dehydrated_device_pickle_key {
            writes.put(ONE, DEHYDRATED, &key)?;
        }
        if let Some(token) = changes.next_batch_token {
            writes.put(ONE, NEXT_BATCH, &token)?;
        }
        for session in changes.sessions {
            let place = pair(session.sender_key().to_base64(), session.session_id());
            writes.put(SESSION, place, &session.pickle().await)?;
        }
        for key in &changes.inbound_group_sessions {
            self.put_room_key(&mut writes, key).await?;
        }
        for session in changes.outbound_group_sessions {
            writes.put(SENDING, session.room_id().as_str(), &session.pickle().await)?;
        }
        for hash in changes.message_hashes {
            writes.put(SEEN, pair(hash.sender_key, hash.hash), &())?;
        }
        for request in &changes.key_requests {
            self.put_request(&mut writes, request)?;
        }
        for identity in changes
            .identities
            .new
            .iter()
            .chain(&changes.identities.changed)
        {
            writes.put(IDENTITY, identity.user_id().as_str(), identity)?;
        }
        for device in changes.devices.new.iter().chain(&changes.devices.changed) {
            writes.put(DEVICE, pair(device.user_id(), device.device_id()), device)?;
        }
        for device in &changes.devices.deleted {
            writes.remove(DEVICE, pair(device.user_id(), device.device_id()));
        }
        for (room, entries) in &changes.withheld_session_info {
            for (session, entry) in entries {
                writes.put(WITHHELD, pair(room, session), entry)?;
            }
        }
        for (room, settings) in &changes.room_settings {
            writes.put(ROOM, room.as_str(), settings)?;
        }
        let mut secrets: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for item in &changes.secrets {
            let name = item.secret_name.as_str();
            if !secrets.contains_key(name) {
                let known = self.get(SECRET, name)?.unwrap_or_default();
                secrets.insert(name.to_string(), known);
            }
            if let Some(known) = secrets.get_mut(name) {
                known.push(item.secret.to_string());
            }
        }
        for (name, known) in secrets {
            writes.put(SECRET, name, &known)?;
        }
        for bundle in &changes.received_room_key_bundles {
            let place = pair(&bundle.bundle_data.room_id, &bundle.sender_user);
            writes.put(BUNDLE, place, bundle)?;
        }
        for room in &changes.room_key_backups_fully_downloaded {
            writes.put(DOWNLOADED, room.as_str(), &())?;
        }
        for (room, details) in &changes.rooms_pending_key_bundle {
            match details {
                Some(details) => writes.put(BUNDLE_PENDING, room.as_str(), details)?,
                None => writes.remove(BUNDLE_PENDING, room.as_str()),
            }
        }
        self.write(writes)
    }

    async fn save_inbound_group_sessions(
        &self,
        sessions: Vec<InboundGroupSession>,
        backed_up_to_version: Option<&str>,
    ) -> Result<()> {
        let _turn = self.turn.lock().await;
        let mut writes = Writes::default();
        for key in &sessions {
            self.put_room_key(&mut writes, key).await?;
            if let Some(version) = backed_up_to_version {
                writes.put(BACKED_UP, pair(key.room_id(), key.session_id()), &version)?;
            }
        }
        self.write(writes)
    }

    async fn get_sessions(&self, sender_key: &str) -> Result<Option<Vec<Session>>> {
        let pickles = self.list(SESSION, &pair(sender_key, ""))?;
        if pickles.is_empty() {
            return Ok(None);
        }
        let ours = self.get_own_device().await?.as_device_keys().clone();
        let sessions = pickles.into_iter().map(|pickle| {
            Session::from_pickle(ours.clone(), pickle)
                .map_err(|_| CryptoStoreError::UnpicklingError)
        });
        sessions.collect::<Result<_>>().map(Some)
    }

    async fn get_inbound_group_session(
        &self,
        room_id: &RoomId,
        session_id: &str,
    ) -> Result<Option<InboundGroupSession>> {
        let place = std::iter::once(pair(room_id, session_id));
        Ok(self.room_keys(place)?.pop())
    }

    async fn get_withheld_info(
        &self,
        room_id: &RoomId,
        session_id: &str,
    ) -> Result<Option<RoomKeyWithheldEntry>> {
        self.get(WITHHELD, &pair(room_id, session_id))
    }

    async fn get_withheld_sessions_by_room_id(
        &self,
        room_id: &RoomId,
    ) -> Result<Vec<RoomKeyWithheldEntry>> {
        self.list(WITHHELD, &pair(room_id, ""))
    }

    async fn get_inbound_group_sessions(&self) -> Result<Vec<InboundGroupSession>> {
        self.room_keys(self.under(ROOM_KEY, "")?.into_keys())
    }

    async fn inbound_group_session_counts(
        &self,
        backup_version: Option<&str>,
    ) -> Result<RoomKeyCounts> {
        let versions: Vec<String> = self.list(BACKED_UP, "")?;
        Ok(RoomKeyCounts {
            total: self.under(ROOM_KEY_FROM, "")?.len(),
            backed_up: versions
                .iter()
                .filter(|version| Some(version.as_str()) == backup_version)
                .count(),
        })
    }

    async fn get_inbound_group_sessions_by_room_id(
        &self,
        room_id: &RoomId,
    ) -> Result<Vec<InboundGroupSession>> {
        self.room_keys(self.under(ROOM_KEY, &pair(room_id, ""))?.into_keys())
    }

    async fn get_inbound_group_sessions_for_device_batch(
        &self,
        curve_key: Curve25519PublicKey,
        sender_data_type: SenderDataType,
        after_session_id: Option<String>,
        limit: usize,
    ) -> Result<Vec<InboundGroupSession>> {
        let from = pair(from_device(&curve_key.to_base64(), sender_data_type), "");
        let after = after_session_id.map(|id| format!("{from}{id}"));
        let places = self.under(ROOM_KEY_FROM, &from)?;
        let places = places
            .into_iter()
            .filter(|(key, _)| after.as_ref().is_none_or(|after| key > after))
            .take(limit)
            .map(|(_, place)| Ok(serde_json::from_slice(&place)?))
            .collect::<Result<Vec<String>>>()?;
        self.room_keys(places.into_iter())
    }

    async fn inbound_group_sessions_for_backup(
        &self,
        backup_version: &str,
        limit: usize,
    ) -> Result<Vec<InboundGroupSession>> {
        let done = self.under(BACKED_UP, "")?;
        let version = serde_json::to_vec(backup_version)?;
        let places = self.list::<String>(ROOM_KEY_FROM, "")?;
        let left = places
            .into_iter()
            .filter(|place| done.get(place) != Some(&version))
            .take(limit);
        self.room_keys(left)
    }

    async fn mark_inbound_group_sessions_as_backed_up(
        &self,
        backup_version: &str,
        room_and_session_ids: &[(&RoomId, &str)],
    ) -> Result<()> {
        let _turn = self.turn.lock().await;
        let mut writes = Writes::default();
        for (room, session) in room_and_session_ids {
            let place = pair(room, session);
            for key in self.room_keys(std::iter::once(place.clone()))? {
                key.mark_as_backed_up();
                writes.put(ROOM_KEY, place.clone(), &key.pickle().await)?;
                writes.put(BACKED_UP, place.clone(), &backup_version)?;
            }
        }
        self.write(writes)
    }

    /// Which backup has a key is stored with its version, so a new one starts
    /// with none.
    async fn reset_backup_state(&self) -> Result<()> {
        Ok(())
    }

    async fn load_backup_keys(&self) -> Result<BackupKeys> {
        Ok(BackupKeys {
            decryption_key: self.get(ONE, BACKUP_KEY)?,
            backup_version: self.get(ONE, BACKUP_VERSION)?,
        })
    }

    async fn load_dehydrated_device_pickle_key(&self) -> Result<Option<DehydratedDeviceKey>> {
        self.get(ONE, DEHYDRATED)
    }

    async fn delete_dehydrated_device_pickle_key(&self) -> Result<()> {
        let mut writes = Writes::default();
        writes.remove(ONE, DEHYDRATED);
        self.write(writes)
    }

    async fn get_outbound_group_session(
        &self,
        room_id: &RoomId,
    ) -> Result<Option<OutboundGroupSession>> {
        let Some(pickle) = self.get(SENDING, room_id.as_str())? else {
            return Ok(None);
        };
        let me = self.me()?;
        let session = OutboundGroupSession::from_pickle(me.device_id, me.identity_keys, pickle)?;
        Ok(Some(session))
    }

    async fn load_tracked_users(&self) -> Result<Vec<TrackedUser>> {
        self.list(TRACKED, "")
    }

    async fn save_tracked_users(&self, users: &[(&UserId, bool)]) -> Result<()> {
        let mut writes = Writes::default();
        for (user, dirty) in users {
            let tracked = TrackedUser {
                user_id: (*user).into(),
                dirty: *dirty,
            };
            writes.put(TRACKED, user.as_str(), &tracked)?;
        }
        self.write(writes)
    }

    async fn get_device(
        &self,
        user_id: &UserId,
        device_id: &DeviceId,
    ) -> Result<Option<DeviceData>> {
        self.get(DEVICE, &pair(user_id, device_id))
    }

    async fn get_user_devices(
        &self,
        user_id: &UserId,
    ) -> Result<HashMap<OwnedDeviceId, DeviceData>> {
        let devices: Vec<DeviceData> = self.list(DEVICE, &pair(user_id, ""))?;
        Ok(devices
            .into_iter()
            .map(|device| (device.device_id().to_owned(), device))
            .collect())
    }

    async fn get_own_device(&self) -> Result<DeviceData> {
        let me = self.me()?;
        self.get_device(&me.user_id, &me.device_id)
            .await?
            .ok_or(CryptoStoreError::AccountUnset)
    }

    async fn get_user_identity(&self, user_id: &UserId) -> Result<Option<UserIdentityData>> {
        self.get(IDENTITY, user_id.as_str())
    }

    async fn is_message_known(&self, message_hash: &OlmMessageHash) -> Result<bool> {
        let place = pair(&message_hash.sender_key, &message_hash.hash);
        Ok(self.raw(SEEN, &place)?.is_some())
    }

    async fn get_outgoing_secret_requests(
        &self,
        request_id: &TransactionId,
    ) -> Result<Option<GossipRequest>> {
        self.get(REQUEST, request_id.as_str())
    }

    async fn get_secret_request_by_info(
        &self,
        secret_info: &SecretInfo,
    ) -> Result<Option<GossipRequest>> {
        match self.get::<String>(REQUEST_FOR, &wanted(secret_info)?)? {
            Some(id) => self.get(REQUEST, &id),
            None => Ok(None),
        }
    }

    async fn get_unsent_secret_requests(&self) -> Result<Vec<GossipRequest>> {
        let mut requests: Vec<GossipRequest> = self.list(REQUEST, "")?;
        requests.retain(|request| !request.sent_out);
        Ok(requests)
    }

    async fn delete_outgoing_secret_requests(&self, request_id: &TransactionId) -> Result<()> {
        let _turn = self.turn.lock().await;
        let mut writes = Writes::default();
        if let Some(request) = self.get::<GossipRequest>(REQUEST, request_id.as_str())? {
            writes.remove(REQUEST_FOR, wanted(&request.info)?);
        }
        writes.remove(REQUEST, request_id.as_str());
        self.write(writes)
    }

    async fn get_secrets_from_inbox(
        &self,
        secret_name: &SecretName,
    ) -> Result<Vec<Zeroizing<String>>> {
        let secrets: Option<Vec<String>> = self.get(SECRET, secret_name.as_str())?;
        let secrets = secrets.unwrap_or_default();
        Ok(secrets.into_iter().map(Zeroizing::new).collect())
    }

    async fn delete_secrets_from_inbox(&self, secret_name: &SecretName) -> Result<()> {
        let _turn = self.turn.lock().await;
        let mut writes = Writes::default();
        writes.remove(SECRET, secret_name.as_str());
        self.write(writes)
    }

    async fn get_room_settings(&self, room_id: &RoomId) -> Result<Option<RoomSettings>> {
        self.get(ROOM, room_id.as_str())
    }

    async fn get_received_room_key_bundle_data(
        &self,
        room_id: &RoomId,
        user_id: &UserId,
    ) -> Result<Option<StoredRoomKeyBundleData>> {
        self.get(BUNDLE, &pair(room_id, user_id))
    }

    async fn get_pending_key_bundle_details_for_room(
        &self,
        room_id: &RoomId,
    ) -> Result<Option<RoomPendingKeyBundleDetails>> {
        self.get(BUNDLE_PENDING, room_id.as_str())
    }

    async fn get_all_rooms_pending_key_bundles(&self) -> Result<Vec<RoomPendingKeyBundleDetails>> {
        self.list(BUNDLE_PENDING, "")
    }

    async fn has_downloaded_all_room_keys(&self, room_id: &RoomId) -> Result<bool> {
        Ok(self.raw(DOWNLOADED, room_id.as_str())?.is_some())
    }

    async fn get_custom_value(&self, key: &str) -> Result<Option<Vec<u8>>> {
        self.raw(CUSTOM, key)
    }

    async fn set_custom_value(&self, key: &str, value: Vec<u8>) -> Result<()> {
        let mut writes = Writes::default();
        writes.raw(CUSTOM, key, Some(value));
        self.write(writes)
    }

    async fn remove_custom_value(&self, key: &str) -> Result<()> {
        let mut writes = Writes::default();
        writes.remove(CUSTOM, key);
        self.write(writes)
    }

    /// Nothing else uses this database.
    async fn try_take_leased_lock(
        &self,
        _lease_duration_ms: u32,
        _key: &str,
        _holder: &str,
    ) -> Result<Option<u64>> {
        Ok(Some(1))
    }

    async fn next_batch_token(&self) -> Result<Option<String>> {
        self.get(ONE, NEXT_BATCH)
    }

    async fn delete_next_batch_token(&self) -> Result<()> {
        let mut writes = Writes::default();
        writes.remove(ONE, NEXT_BATCH);
        self.write(writes)
    }

    async fn close(&self) -> Result<()> {
        Ok(())
    }

    async fn reopen(&self) -> Result<()> {
        Ok(())
    }

    async fn get_size(&self) -> Result<Option<usize>> {
        Ok(None)
    }
}

#[cfg(test)]
// The suite asks about features of the crate it comes from.
#[allow(unexpected_cfgs)]
mod tests {
    use super::*;
    use crate::chat::conformance::KEY;
    use crate::test_support::TempDir;
    use matrix_sdk_crypto::cryptostore_integration_tests;

    thread_local! {
        /// Each test runs on its own thread, so this goes when the test ends. A
        /// static would stay behind.
        static DIR: TempDir = TempDir::new("matrix-keys");
    }

    impl Keys {
        /// The suite calls it that.
        fn get_static_account(&self) -> Option<StaticAccountData> {
            self.me().ok()
        }
    }

    /// The same database for the same name, as the suite opens some again.
    async fn get_store(name: &str, _passphrase: Option<&str>, clear: bool) -> Keys {
        let path = DIR.with(|dir| dir.join(format!("{name}.db")));
        if clear {
            let _ = std::fs::remove_file(&path);
        }
        Keys::new(Arc::new(ChatStore::open(&path, KEY).unwrap()))
    }

    cryptostore_integration_tests!();

    #[tokio::test]
    async fn changes_are_held_back_until_they_are_taken() {
        let keys = get_store("held", None, true).await;
        keys.hold();
        keys.set_custom_value("a", b"1".to_vec()).await.unwrap();
        // They count here already, and aren't stored.
        assert_eq!(
            keys.get_custom_value("a").await.unwrap(),
            Some(b"1".to_vec())
        );
        assert_eq!(keys.store.private("olm.custom", "a").unwrap(), None);
        let writes = keys.take();
        assert_eq!(writes.len(), 1);
        keys.store.write_private(&writes).unwrap();
        assert_eq!(
            keys.get_custom_value("a").await.unwrap(),
            Some(b"1".to_vec())
        );
        // From here on they are stored at once.
        keys.remove_custom_value("a").await.unwrap();
        assert_eq!(keys.store.private("olm.custom", "a").unwrap(), None);
    }
}
