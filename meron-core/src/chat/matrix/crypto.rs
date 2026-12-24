//! End-to-end encryption: what the library decides, carried out.
//!
//! The library keeps some of its state in memory, so whoever uses it takes a
//! [`Turn`], and one that fails has it start over from what is stored.

use anyhow::{Context, Result};
use matrix_sdk_crypto::olm::{BackedUpRoomKey, ExportedRoomKey};
use matrix_sdk_crypto::secret_storage::{AesHmacSha2EncryptedData, SecretStorageKey};
use matrix_sdk_crypto::store::types::{BackupDecryptionKey, RoomKeyInfo};
use matrix_sdk_crypto::types::RoomKeyBackupInfo;
use matrix_sdk_crypto::types::events::room::encrypted::EncryptedEvent;
use matrix_sdk_crypto::types::requests::{AnyOutgoingRequest, ToDeviceRequest};
use matrix_sdk_crypto::{
    CollectStrategy, CrossSigningKeyExport, DecryptionSettings, EncryptionSettings,
    EncryptionSyncChanges, MegolmError, OlmMachine, OlmMachineBuilder, TrustRequirement,
};
use ruma::api::client::backup::add_backup_keys;
use ruma::api::client::keys::get_keys;
use ruma::api::client::sync::sync_events::DeviceLists;
use ruma::api::client::to_device::send_event_to_device;
use ruma::events::EventContentFromType;
use ruma::events::room::encryption::RoomEncryptionEventContent;
use ruma::events::room::history_visibility::HistoryVisibility;
use ruma::events::secret::request::SecretName;
use ruma::events::secret_storage::key::SecretStorageKeyEventContent;
use ruma::serde::Raw;
use ruma::{OwnedRoomId, OwnedUserId, UserId};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio::sync::OwnedMutexGuard;

use super::http::{Client, found, path};
use super::keys::Keys;
use super::room::{MEMBERS, Room, load, write};
use super::{Session, Shared};
use crate::log::Level;

/// Answers can bring new questions, but not without end.
const ROUNDS: usize = 5;
/// How many keys to back up at a time, in batches of the library's size.
const BACKUP_ROUNDS: usize = 20;

pub(super) struct Crypto {
    pub keys: Arc<Keys>,
    pub machine: OlmMachine,
}

/// The library, for one at a time.
pub(super) struct Turn {
    crypto: OwnedMutexGuard<Option<Crypto>>,
    _private: OwnedMutexGuard<()>,
    done: bool,
}

impl Turn {
    /// All it did is stored.
    pub fn done(mut self) {
        self.done = true;
    }
}

impl std::ops::Deref for Turn {
    type Target = Crypto;

    fn deref(&self) -> &Crypto {
        self.crypto.as_ref().expect("set when the turn began")
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if !self.done {
            *self.crypto = None;
        }
    }
}

/// An event, if it could be opened.
pub(super) enum Opened {
    Event(Value),
    /// With the id of the key that is missing.
    Closed(String),
}

fn from_json<T: DeserializeOwned>(value: &Value) -> Result<T> {
    Ok(serde_json::from_value(value.clone())?)
}

fn to_device(request: &ToDeviceRequest) -> send_event_to_device::v3::Request {
    send_event_to_device::v3::Request::new_raw(
        request.event_type.clone(),
        request.txn_id.clone(),
        request.messages.clone(),
    )
}

fn borrowed(user: &OwnedUserId) -> &UserId {
    user
}

fn settings() -> DecryptionSettings {
    // Messages from devices nobody vouched for are shown, as in other apps.
    DecryptionSettings {
        sender_device_trust_requirement: TrustRequirement::Untrusted,
    }
}

impl Crypto {
    /// Take in the parts of a sync answer that are about keys.
    pub async fn receive(&self, answer: &Value) -> Result<Vec<RoomKeyInfo>> {
        let or_empty = |value: &Value, empty: Value| match value {
            Value::Null => empty,
            value => value.clone(),
        };
        let lists: DeviceLists = from_json(&or_empty(&answer["device_lists"], json!({})))?;
        let counts = or_empty(&answer["device_one_time_keys_count"], json!({}));
        let counts = from_json(&counts)?;
        let unused: Option<Vec<_>> = from_json(&answer["device_unused_fallback_key_types"])?;
        let events = or_empty(&answer["to_device"]["events"], json!([]));
        let changes = EncryptionSyncChanges {
            to_device_events: from_json(&events)?,
            changed_devices: &lists,
            one_time_keys_counts: &counts,
            unused_fallback_keys: unused.as_deref(),
            next_batch_token: answer["next_batch"].as_str().map(str::to_string),
        };
        let (_, keys) = self
            .machine
            .receive_sync_changes(changes, &settings())
            .await?;
        Ok(keys)
    }

    pub async fn open(&self, room: &str, event: &Value) -> Result<Opened> {
        // One that was deleted has nothing in it to open.
        if event["type"] != "m.room.encrypted" || event["content"]["ciphertext"].is_null() {
            return Ok(Opened::Event(event.clone()));
        }
        let session = event["content"]["session_id"].as_str().unwrap_or_default();
        let closed = Opened::Closed(session.into());
        let (Ok(raw), Ok(room)) = (
            serde_json::value::to_raw_value(event),
            OwnedRoomId::try_from(room),
        ) else {
            return Ok(closed);
        };
        let raw = Raw::<EncryptedEvent>::from_json(raw);
        match self
            .machine
            .decrypt_room_event(&raw, &room, &settings())
            .await
        {
            Ok(opened) => {
                let mut opened: Value = serde_json::from_str(opened.event.json().get())?;
                // Who sent it when is for the server to say.
                for key in ["event_id", "sender", "origin_server_ts"] {
                    opened[key] = event[key].clone();
                }
                // Neither can it have checked a deletion it didn't see.
                if opened["type"] == "m.room.redaction" {
                    opened["type"] = Value::Null;
                }
                opened[super::convert::WAS_CLOSED] = Value::Bool(true);
                Ok(Opened::Event(opened))
            }
            Err(MegolmError::Store(err)) => Err(err.into()),
            Err(_) => Ok(closed),
        }
    }

    /// Ask the server what the library wants to know, and tell it what it
    /// wants told.
    pub async fn settle(&self, client: &Client) -> Result<()> {
        for _ in 0..ROUNDS {
            let requests = self.machine.outgoing_requests().await?;
            if requests.is_empty() {
                break;
            }
            for request in requests {
                let id = request.request_id();
                macro_rules! ask {
                    ($request:expr) => {{
                        let answer = client.ask($request).await?;
                        self.machine.mark_request_as_sent(id, &answer).await?;
                    }};
                }
                match request.request() {
                    AnyOutgoingRequest::KeysUpload(request) => ask!(request.clone()),
                    AnyOutgoingRequest::KeysClaim(request) => ask!(request.clone()),
                    AnyOutgoingRequest::SignatureUpload(request) => ask!(request.clone()),
                    AnyOutgoingRequest::KeysQuery(query) => {
                        let mut request = get_keys::v3::Request::new();
                        request.timeout = query.timeout;
                        request.device_keys = query.device_keys.clone();
                        ask!(request)
                    }
                    AnyOutgoingRequest::ToDeviceRequest(request) => {
                        ask!(to_device(request))
                    }
                    // For comparing emoji with other people, which Meron doesn't.
                    AnyOutgoingRequest::RoomMessage(_) => {}
                }
            }
        }
        self.claim(client, &[]).await
    }

    /// Begin sessions with the devices of `users` that have none, and with
    /// those whose session broke.
    async fn claim(&self, client: &Client, users: &[OwnedUserId]) -> Result<()> {
        let users = users.iter().map(borrowed);
        if let Some((id, request)) = self.machine.get_missing_sessions(users).await? {
            let answer = client.ask(request).await?;
            self.machine.mark_request_as_sent(&id, &answer).await?;
        }
        Ok(())
    }

    /// Encrypt what goes to a room, once everybody in it has the key.
    pub async fn close(
        &self,
        client: &Client,
        room_id: &str,
        room: &Room,
        members: &BTreeSet<String>,
        kind: &str,
        content: &Value,
    ) -> Result<Value> {
        let id = OwnedRoomId::try_from(room_id)?;
        let users = members.iter().filter_map(|user| UserId::parse(user).ok());
        let users: Vec<OwnedUserId> = users.collect();
        let each = || users.iter().map(borrowed);
        self.machine.update_tracked_users(each()).await?;
        self.settle(client).await?;
        self.claim(client, &users).await?;
        let encryption = room.encryption.as_ref().unwrap_or(&Value::Null);
        let visibility = HistoryVisibility::from(room.visibility.as_str());
        let settings = match from_json::<RoomEncryptionEventContent>(encryption) {
            Ok(content) => {
                EncryptionSettings::new(content, visibility, CollectStrategy::AllDevices)
            }
            Err(_) => EncryptionSettings::default(),
        };
        for request in self.machine.share_room_key(&id, each(), settings).await? {
            let answer = client.ask(to_device(&request)).await?;
            self.machine
                .mark_request_as_sent(&request.txn_id, &answer)
                .await?;
        }
        let content = Raw::from_json(serde_json::value::to_raw_value(content)?);
        let closed = self
            .machine
            .encrypt_room_event_raw(&id, kind, &content)
            .await?;
        Ok(serde_json::from_str(closed.content.json().get())?)
    }

    /// Get somebody's keys as they are now.
    async fn look_at(&self, client: &Client, user: &UserId) -> Result<()> {
        let (id, query) = self.machine.query_keys_for_users([user]);
        let mut request = get_keys::v3::Request::new();
        request.device_keys = query.device_keys;
        let answer = client.ask(request).await?;
        self.machine.mark_request_as_sent(&id, &answer).await?;
        Ok(())
    }

    /// Send something to other devices that the library doesn't wait for.
    pub async fn to_device(&self, client: &Client, request: &ToDeviceRequest) -> Result<()> {
        client.ask(to_device(request)).await.map(drop)
    }

    pub async fn has_backup(&self) -> bool {
        self.machine.backup_machine().enabled().await
    }

    /// Add new keys to the account's backup, if it has one that is known.
    pub async fn back_up(&self, client: &Client) -> Result<()> {
        let backup = self.machine.backup_machine();
        for _ in 0..BACKUP_ROUNDS {
            let Some((id, request)) = backup.backup().await? else {
                break;
            };
            let request = add_backup_keys::v3::Request::new(request.version, request.rooms);
            let answer = client.ask(request).await?;
            self.machine.mark_request_as_sent(&id, &answer).await?;
        }
        Ok(())
    }

    /// Fetch a key from the backup. Says whether it was there.
    pub async fn restore(&self, client: &Client, room: &str, session: &str) -> Result<bool> {
        let known = self.machine.backup_machine().get_backup_keys().await?;
        let (Some(key), Some(version)) = (known.decryption_key, known.backup_version) else {
            return Ok(false);
        };
        let from = path(&["room_keys", "keys", room, session]);
        let from = format!("{from}?version={}", super::http::escaped(&version));
        let Some(answer) = found(client.get(&from).await)? else {
            return Ok(false);
        };
        let data = &answer["session_data"];
        let text = |name: &str| data[name].as_str().unwrap_or_default();
        let opened = key.decrypt_v1(text("ephemeral"), text("mac"), text("ciphertext"));
        let Ok(opened) = opened else {
            return Ok(false);
        };
        let opened = zeroize::Zeroizing::new(opened);
        let Ok(opened) = serde_json::from_str::<BackedUpRoomKey>(&opened) else {
            return Ok(false);
        };
        let room = OwnedRoomId::try_from(room)?;
        let key = ExportedRoomKey::from_backed_up_room_key(room, session.into(), opened);
        self.machine
            .store()
            .import_room_keys(vec![key], Some(&version), |_, _| {})
            .await?;
        Ok(true)
    }
}

/// The account's secrets are on the server, locked with its recovery key.
pub(super) struct Vault {
    key: SecretStorageKeyEventContent,
    id: String,
}

impl Vault {
    /// `None` if the account has none.
    pub async fn find(client: &Client, user: &str) -> Result<Option<Self>> {
        let default = path(&["user", user, "account_data", "m.secret_storage.default_key"]);
        let Some(default) = found(client.get(&default).await)? else {
            return Ok(None);
        };
        let Some(id) = default["key"].as_str() else {
            return Ok(None);
        };
        let kind = format!("m.secret_storage.key.{id}");
        let key = path(&["user", user, "account_data", &kind]);
        let Some(key) = found(client.get(&key).await)? else {
            return Ok(None);
        };
        let key = serde_json::value::to_raw_value(&key)?;
        Ok(Some(Self {
            key: SecretStorageKeyEventContent::from_parts(&kind, &key)?,
            id: id.into(),
        }))
    }

    /// `None` if this isn't the recovery key, or its passphrase.
    pub async fn open(&self, input: &str) -> Result<Option<SecretStorageKey>> {
        let (input, key) = (input.trim().to_string(), self.key.clone());
        // Making a key of a passphrase takes a while.
        let made = move || SecretStorageKey::from_account_data(&input, key).ok();
        Ok(tokio::task::spawn_blocking(made).await?)
    }

    async fn secret(
        &self,
        client: &Client,
        user: &str,
        key: &SecretStorageKey,
        name: SecretName,
    ) -> Result<Option<String>> {
        let from = path(&["user", user, "account_data", name.as_str()]);
        let Some(secret) = found(client.get(&from).await)? else {
            return Ok(None);
        };
        let locked = &secret["encrypted"][&self.id];
        if locked.is_null() {
            return Ok(None);
        }
        let locked: AesHmacSha2EncryptedData = from_json(locked)?;
        let opened = key.decrypt(&locked, &name)?;
        Ok(Some(String::from_utf8(opened)?))
    }
}

impl Shared {
    /// Wait for the library. Nothing else may change the account's private
    /// state meanwhile.
    pub(super) async fn turn(&self, session: &Session) -> Result<Turn> {
        let private = self.store.private_turn.clone().lock_owned().await;
        let mut crypto = self.crypto.clone().lock_owned().await;
        if crypto.is_none() {
            let keys = Arc::new(Keys::new(self.store.clone()));
            let user = UserId::parse(&session.user)?;
            let machine = OlmMachineBuilder::new(&user, session.device.as_str().into())
                .with_crypto_store(keys.clone())
                .build()
                .await?;
            *crypto = Some(Crypto { keys, machine });
        }
        Ok(Turn {
            crypto,
            _private: private,
            done: false,
        })
    }

    /// Who is in an encrypted room, and so gets its keys.
    pub(super) async fn members(
        &self,
        client: &Client,
        id: &str,
        room: &Room,
    ) -> Result<BTreeSet<String>> {
        if let Some(members) = load(&self.store, MEMBERS, id)? {
            return Ok(members);
        }
        let from = path(&["rooms", id, "members"]);
        let answer = client.get(&from).await?;
        let mut members = BTreeSet::new();
        for event in answer["chunk"].as_array().into_iter().flatten() {
            if gets_keys(room, &event["content"])
                && let Some(user) = event["state_key"].as_str()
            {
                members.insert(user.to_string());
            }
        }
        self.store
            .write_private(&[write(MEMBERS, id, Some(&members))?])?;
        Ok(members)
    }

    /// Have the account vouch for this device, and get at the backup of its
    /// keys, which `key` opens.
    pub(super) async fn unlock(
        &self,
        session: &Session,
        client: &Client,
        vault: &Vault,
        key: &SecretStorageKey,
    ) -> Result<()> {
        let secret = |name| vault.secret(client, &session.user, key, name);
        let export = CrossSigningKeyExport {
            master_key: secret(SecretName::CrossSigningMasterKey).await?,
            self_signing_key: secret(SecretName::CrossSigningSelfSigningKey).await?,
            user_signing_key: secret(SecretName::CrossSigningUserSigningKey).await?,
        };
        let backup = secret(SecretName::RecoveryKey).await?;

        let turn = self.turn(session).await?;
        turn.settle(client).await?;
        let me = UserId::parse(&session.user)?;
        // The public halves, to compare with, and this device among the
        // account's.
        turn.look_at(client, &me).await?;
        let status = turn.machine.import_cross_signing_keys(export).await?;
        if status.has_self_signing {
            let device = turn.machine.get_device(&me, turn.machine.device_id(), None);
            let device = device.await?.context("the server doesn't know Meron yet")?;
            client.ask(device.verify().await?).await?;
            turn.look_at(client, &me).await?;
        }
        if let Some(backup) = backup {
            // Without it only older messages stay closed.
            if let Err(err) = use_backup(&turn, client, &backup).await {
                crate::mlog!(Level::Warn, "chat", "matrix: the key backup: {err:#}");
            }
        }
        turn.done();
        Ok(())
    }
}

/// Says whether the key opens the backup there is.
pub(super) async fn use_backup(turn: &Turn, client: &Client, secret: &str) -> Result<bool> {
    let Some(info) = found(client.get(&path(&["room_keys", "version"])).await)? else {
        return Ok(false);
    };
    let version = info["version"].as_str().context("it has no version")?;
    let Ok(key) = BackupDecryptionKey::from_base64(secret) else {
        return Ok(false);
    };
    let info: RoomKeyBackupInfo = from_json(&info)?;
    if !key.backup_key_matches(&info) {
        return Ok(false);
    }
    let public = key.megolm_v1_public_key();
    public.set_version(version.into());
    let backup = turn.machine.backup_machine();
    backup
        .save_decryption_key(Some(key), Some(version.into()))
        .await?;
    backup.enable_backup_v1(public).await?;
    Ok(true)
}

/// Whether a member, going by what their membership says, is to have the keys
/// to new messages.
pub(super) fn gets_keys(room: &Room, membership: &Value) -> bool {
    match membership["membership"].as_str() {
        Some("join") => true,
        // They can read on from when they were invited, unless the room says
        // otherwise.
        Some("invite") => room.visibility != "joined",
        _ => false,
    }
}
