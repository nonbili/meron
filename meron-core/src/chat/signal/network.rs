//! Signal's servers. Everything that talks to them is behind [`Network`] and
//! [`Link`], so that tests can stand in for them.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use futures::channel::mpsc;
use futures::stream::LocalBoxStream;
use futures::{AsyncReadExt, StreamExt, TryStreamExt};
use libsignal_service::cipher::ServiceCipher;
use libsignal_service::configuration::{ServiceConfiguration, SignalServers};
use libsignal_service::content::{ContentBody, GroupContextV2};
use libsignal_service::envelope::Envelope;
use libsignal_service::groups_v2::{
    GroupOperations, GroupsManager, InMemoryCredentialsCache, decrypt_group,
};
use libsignal_service::messagepipe::{Incoming as PipeIncoming, MessagePipe};
use libsignal_service::prelude::{
    GroupMasterKey, GroupSecretParams, MessageSender, MessageSenderError, ProfileKey,
    ProtobufMessage, PushService, ServiceError, StorageServiceKey,
};
use libsignal_service::profile_cipher::ProfileCipher;
use libsignal_service::proto::group_change::Actions;
use libsignal_service::proto::manifest_record::identifier::Type as RecordType;
use libsignal_service::proto::{AttachmentPointer, StorageRecord};
use libsignal_service::protocol::*;
use libsignal_service::provisioning::{SecondaryDeviceProvisioning, link_device};
use libsignal_service::sender::{AttachmentSpec, AttachmentUploadError};
use libsignal_service::unidentified_access::UnidentifiedAccess;
use libsignal_service::websocket::{Identified, SignalWebSocket, Unidentified};
use libsignal_service::{AccountManager, ProfileManagerError, ServiceIdExt, StorageService};
use rand_09::distr::{Alphanumeric, SampleString};
use std::sync::Arc;
use tokio::sync::Mutex;

use super::account::{Account, Group};
use super::keys::Keys;
use crate::chat::adapter::Picture;
use crate::chat::runtime::now_ms;

const USER_AGENT: &str = concat!("Meron/", env!("CARGO_PKG_VERSION"));
/// How the account's phone lists this device.
const DEVICE_NAME: &str = "Meron";
/// How many records to ask the storage service for at a time.
const RECORDS: usize = 100;
/// As large as Signal's own apps let a profile's picture be.
const LARGEST_PICTURE: u64 = 10 * 1024 * 1024;

/// Tells the server it may forget an envelope. Dropped, the server delivers
/// the envelope again.
pub(super) type Ack = Box<dyn FnOnce()>;

pub(super) enum Incoming {
    Envelope(Box<Envelope>, Ack),
    /// Everything that waited on the server has been delivered.
    QueueEmpty,
}

pub(super) struct Connection {
    pub incoming: LocalBoxStream<'static, Result<Incoming>>,
    pub link: Arc<dyn Link>,
}

/// The contacts, groups and settings Signal keeps for an account.
pub(super) struct Records {
    pub version: u64,
    pub records: Vec<StorageRecord>,
}

pub(super) struct Recipient {
    pub id: ServiceId,
    pub profile_key: Option<ProfileKey>,
    /// Whether to prove to them that this account has the phone number they
    /// wrote to.
    pub prove_number: bool,
}

/// Why a message didn't reach somebody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SendError {
    /// Try again, after this many milliseconds if the server said so.
    Again(Option<i64>),
    /// They aren't on Signal any more.
    Gone,
    Refused(String),
}

pub(super) enum UploadError {
    TooLarge,
    Failed(anyhow::Error),
}

/// The phone removed this device from the account, for good.
#[derive(Debug)]
pub(super) struct Unlinked;

impl std::fmt::Display for Unlinked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Meron was removed from the linked devices of this Signal account")
    }
}

impl std::error::Error for Unlinked {}

/// Whether the server turned a connection down because of who is asking.
fn is_refused(err: &ServiceError) -> bool {
    use reqwest_websocket::{Error, HandshakeError::UnexpectedStatusCode};
    match err {
        ServiceError::Unauthorized => true,
        ServiceError::WsError(err) => matches!(
            &**err,
            Error::Handshake(UnexpectedStatusCode(status)) if matches!(status.as_u16(), 401 | 403)
        ),
        _ => false,
    }
}

/// Whether a file isn't there any more.
fn is_gone(err: &ServiceError) -> bool {
    match err {
        ServiceError::NotFoundError => true,
        ServiceError::Http(err) => err
            .status()
            .is_some_and(|status| matches!(status.as_u16(), 403 | 404 | 410)),
        _ => false,
    }
}

#[async_trait]
pub(super) trait Network: Send + Sync {
    /// Who may vouch for a sender the server doesn't name.
    fn trust_roots(&self, account: &Account) -> Vec<PublicKey>;

    /// Become another device of an account. `code` is sent what the account's
    /// phone has to scan.
    async fn link(&self, aci: Keys, pni: Keys, code: mpsc::Sender<String>) -> Result<Account>;

    /// Fails with [`Unlinked`] when the account no longer has this device.
    async fn connect(&self, account: &Account) -> Result<Connection>;

    /// Get a file, still encrypted.
    async fn fetch(&self, account: &Account, file: &AttachmentPointer) -> Result<Vec<u8>>;
}

/// A signed-in connection. `aci` must store changes at once.
#[async_trait(?Send)]
pub(super) trait Link: Send + Sync {
    /// Send to each recipient, and tell the account's other devices about it.
    async fn send(
        &self,
        aci: Keys,
        to: Vec<Recipient>,
        body: ContentBody,
        timestamp: u64,
        group: bool,
    ) -> Result<Vec<std::result::Result<(), SendError>>>;

    /// Encrypt a file and hand it over.
    async fn upload(
        &self,
        aci: Keys,
        spec: AttachmentSpec,
        bytes: Vec<u8>,
    ) -> std::result::Result<AttachmentPointer, UploadError>;

    /// Ask for a group message again that came without its key.
    async fn ask_again(
        &self,
        aci: Keys,
        from: ServiceId,
        device: DeviceId,
        timestamp: u64,
    ) -> Result<()>;

    /// `None` when nothing changed since `known`.
    async fn records(&self, key: StorageServiceKey, known: Option<u64>) -> Result<Option<Records>>;

    /// A group and its members' profile keys. `None` when the account is no
    /// longer in it.
    async fn group(&self, master_key: &[u8]) -> Result<Option<(Group, Vec<(String, ProfileKey)>)>>;

    /// Leave a group. Returns what to tell the others in it; `None` when the
    /// account wasn't in it any more.
    async fn leave_group(&self, master_key: &[u8]) -> Result<Option<GroupContextV2>>;

    async fn name(&self, aci: Aci, key: ProfileKey) -> Result<Option<String>>;

    /// The picture in somebody's profile, if it isn't the one called `known`.
    async fn profile_picture(&self, aci: Aci, key: ProfileKey, known: &str) -> Result<Picture>;

    /// A group's.
    async fn group_picture(&self, master_key: &[u8], known: &str) -> Result<Picture>;

    /// Give the server new keys for others to start sessions with, as needed.
    async fn refresh_keys(&self, aci: Keys, pni: Keys) -> Result<()>;

    /// Who has a username.
    async fn find(&self, username: &Username) -> Result<Option<Aci>>;

    async fn unlink(&self) -> Result<()>;
}

pub(super) struct Servers {
    pub servers: SignalServers,
}

#[async_trait]
impl Network for Servers {
    fn trust_roots(&self, account: &Account) -> Vec<PublicKey> {
        ServiceConfiguration::from(account.servers).unidentified_sender_trust_roots
    }

    async fn link(&self, aci: Keys, pni: Keys, code: mpsc::Sender<String>) -> Result<Account> {
        let servers = self.servers;
        super::on_thread(move || async move { link(servers, aci, pni, code).await }).await
    }

    async fn connect(&self, account: &Account) -> Result<Connection> {
        let service = PushService::new(account.servers, Some(account.credentials()?), USER_AGENT);
        let identified: SignalWebSocket<Identified> = service
            .clone()
            .ws(
                "/v1/websocket/",
                "/v1/keepalive",
                &[("X-Signal-Receive-Stories", "false")],
                Some(account.credentials()?),
            )
            .await
            .map_err(|err| match is_refused(&err) {
                true => Unlinked.into(),
                false => anyhow::Error::from(err),
            })?;
        let unidentified: SignalWebSocket<Unidentified> =
            PushService::new(account.servers, None, USER_AGENT)
                .ws("/v1/websocket/", "/v1/keepalive", &[], None)
                .await?;
        let incoming = MessagePipe::from_socket(identified.clone())
            .stream()
            .map_ok(|incoming| match incoming {
                PipeIncoming::Envelope { envelope, ack } => {
                    Incoming::Envelope(Box::new(envelope), Box::new(move || ack.ack()))
                }
                PipeIncoming::QueueEmpty => Incoming::QueueEmpty,
            })
            .map_err(anyhow::Error::from)
            .boxed_local();
        Ok(Connection {
            incoming,
            link: Arc::new(ServerLink {
                account: account.clone(),
                service,
                identified,
                unidentified,
                certificate: Mutex::new(None),
                group_credentials: Mutex::default(),
            }),
        })
    }

    async fn fetch(&self, account: &Account, file: &AttachmentPointer) -> Result<Vec<u8>> {
        let most = super::files::most_of(file)?;
        let mut service = PushService::new(account.servers, None, USER_AGENT);
        let download = service.get_attachment(file).await.map_err(|err| {
            // It is kept for some weeks.
            match is_gone(&err) {
                true => anyhow::anyhow!("Signal no longer has this file"),
                false => err.into(),
            }
        })?;
        let mut bytes = Vec::new();
        download
            .stream
            .take(most + 1)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() as u64 > most {
            bail!("The file is larger than it should be");
        }
        Ok(bytes)
    }
}

async fn link(
    servers: SignalServers,
    mut aci: Keys,
    mut pni: Keys,
    mut code: mpsc::Sender<String>,
) -> Result<Account> {
    let mut rng = rand_09::rng();
    let password = Alphanumeric.sample_string(&mut rng, 24);
    let (steps, mut step) = mpsc::channel(1);
    let service = PushService::new(servers, None, USER_AGENT);
    let linking = link_device(
        &mut aci,
        &mut pni,
        &mut rng,
        service,
        &password,
        DEVICE_NAME,
        steps,
    );
    let waiting = async {
        let mut linked = None;
        while let Some(step) = step.next().await {
            match step {
                SecondaryDeviceProvisioning::Url(url) => {
                    let _ = code.try_send(url.to_string());
                }
                SecondaryDeviceProvisioning::NewDeviceRegistration(new) => linked = Some(new),
            }
        }
        linked
    };
    let (result, linked) = futures::future::join(linking, waiting).await;
    result?;
    let linked = linked.context("the phone sent no account")?;
    Ok(Account {
        servers,
        phone: linked.phone_number.to_string(),
        aci: linked.service_ids.aci,
        pni: linked.service_ids.pni,
        device: linked.device_id.into(),
        password: password.clone(),
        registration_id: linked.registration_id,
        pni_registration_id: linked.pni_registration_id,
        aci_keys: IdentityKeyPair::new(linked.aci_public_key, linked.aci_private_key)
            .serialize()
            .into(),
        pni_keys: IdentityKeyPair::new(linked.pni_public_key, linked.pni_private_key)
            .serialize()
            .into(),
        profile_key: linked.profile_key.get_bytes(),
        master_key: linked
            .account_entropy_pool
            .map(|pool| pool.derive_svr_key()),
        read_receipts: linked.read_receipts.unwrap_or(false),
        typing_indicators: None,
    })
}

struct ServerLink {
    account: Account,
    service: PushService,
    identified: SignalWebSocket<Identified>,
    unidentified: SignalWebSocket<Unidentified>,
    /// Vouches for this account to recipients, so that the server needn't
    /// know who is writing. Good for about a day.
    certificate: Mutex<Option<SenderCertificate>>,
    group_credentials: Mutex<InMemoryCredentialsCache>,
}

impl ServerLink {
    async fn sender(&self, aci: Keys) -> Result<MessageSender<Keys>> {
        let account = &self.account;
        let device = account.device()?;
        let trust_roots =
            ServiceConfiguration::from(account.servers).unidentified_sender_trust_roots;
        let cipher = ServiceCipher::new(
            aci.clone(),
            trust_roots,
            account.aci().to_protocol_address(device)?,
        );
        Ok(MessageSender::new(
            self.identified.clone(),
            self.unidentified.clone(),
            self.service.clone(),
            cipher,
            aci,
            account.aci(),
            account.pni(),
            account.own_aci()?.pair,
            Some(account.own_pni()?.pair),
            device,
        ))
    }

    async fn certificate(&self) -> Result<SenderCertificate> {
        let mut held = self.certificate.lock().await;
        if let Some(certificate) = &*held
            && certificate.expiration()?.epoch_millis() as i64 > now_ms() + 600_000
        {
            return Ok(certificate.clone());
        }
        let fresh = self
            .identified
            .clone()
            .get_uuid_only_sender_certificate()
            .await?;
        *held = Some(fresh.clone());
        Ok(fresh)
    }

    /// `None` when the account isn't in it.
    async fn fetch_group(
        &self,
        master_key: &[u8],
    ) -> Result<Option<libsignal_service::groups_v2::Group>> {
        if master_key.len() != 32 {
            bail!("a group key has 32 bytes, not {}", master_key.len());
        }
        let params = ServiceConfiguration::from(self.account.servers).zkgroup_server_public_params;
        let mut credentials = self.group_credentials.lock().await;
        let mut groups = GroupsManager::new(
            self.account.ids(),
            self.service.clone(),
            self.unidentified.clone(),
            &mut *credentials,
            params.clone(),
        );
        let encrypted = match groups
            .fetch_encrypted_group(&mut rand_09::rng(), master_key)
            .await
        {
            Ok(group) => group,
            // The server answers alike when the day's credentials are stale
            // and when the account isn't in the group: only fresh ones tell.
            Err(ServiceError::Unauthorized) => {
                *credentials = InMemoryCredentialsCache::default();
                let mut groups = GroupsManager::new(
                    self.account.ids(),
                    self.service.clone(),
                    self.unidentified.clone(),
                    &mut *credentials,
                    params,
                );
                match groups
                    .fetch_encrypted_group(&mut rand_09::rng(), master_key)
                    .await
                {
                    Ok(group) => group,
                    Err(ServiceError::Unauthorized) => return Ok(None),
                    Err(err) => return Err(err.into()),
                }
            }
            Err(ServiceError::NotFoundError) => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        Ok(Some(decrypt_group(master_key, encrypted)?))
    }

    /// Still encrypted.
    async fn fetch_picture(&self, path: &str) -> Result<Vec<u8>> {
        let encrypted = self
            .unidentified
            .clone()
            .retrieve_profile_avatar(path)
            .await
            .map_err(|err| match err {
                // Where the picture is stays out of the log.
                ServiceError::Http(err) => ServiceError::Http(err.without_url()),
                err => err,
            })?;
        let mut bytes = Vec::new();
        encrypted
            .take(LARGEST_PICTURE + 1)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() as u64 > LARGEST_PICTURE {
            bail!("the picture is too large");
        }
        Ok(bytes)
    }
}

#[async_trait(?Send)]
impl Link for ServerLink {
    async fn send(
        &self,
        aci: Keys,
        to: Vec<Recipient>,
        body: ContentBody,
        timestamp: u64,
        group: bool,
    ) -> Result<Vec<std::result::Result<(), SendError>>> {
        // Without a certificate the message goes out all the same, and only
        // the server learns more.
        let certificate = self.certificate().await.ok();
        let to: Vec<_> = to
            .into_iter()
            .map(|recipient| {
                let access = recipient.profile_key.zip(certificate.clone());
                let access = access.map(|(key, certificate)| UnidentifiedAccess {
                    key: key.derive_access_key().to_vec(),
                    certificate,
                });
                (recipient.id, access, recipient.prove_number)
            })
            .collect();
        let mut sender = self.sender(aci).await?;
        // To the account's own devices. As a message like any other the
        // library would send it twice.
        if let ContentBody::SynchronizeMessage(message) = body {
            let result = sender.send_sync_message(message).await;
            return Ok(vec![result.map_err(send_error)]);
        }
        // Of no use to a device that isn't there now.
        let online = matches!(body, ContentBody::TypingMessage(_));
        let results = if group {
            sender
                .send_message_to_group(&to, body, timestamp, online)
                .await
        } else {
            let mut results = Vec::new();
            for (id, access, prove_number) in &to {
                results.push(
                    sender
                        .send_message(
                            id,
                            access.as_ref(),
                            body.clone(),
                            timestamp,
                            *prove_number,
                            online,
                        )
                        .await,
                );
            }
            results
        };
        Ok(results
            .into_iter()
            .map(|result| result.map(drop).map_err(send_error))
            .collect())
    }

    async fn upload(
        &self,
        aci: Keys,
        spec: AttachmentSpec,
        bytes: Vec<u8>,
    ) -> std::result::Result<AttachmentPointer, UploadError> {
        let mut sender = self.sender(aci).await.map_err(UploadError::Failed)?;
        sender
            .upload_attachment(spec, bytes, &mut rand_09::rng())
            .await
            .map_err(|err| match err {
                AttachmentUploadError::ServiceError(ServiceError::AttachmentTooLarge) => {
                    UploadError::TooLarge
                }
                err => UploadError::Failed(err.into()),
            })
    }

    async fn ask_again(
        &self,
        aci: Keys,
        from: ServiceId,
        device: DeviceId,
        timestamp: u64,
    ) -> Result<()> {
        self.sender(aci)
            .await?
            .send_sender_key_decryption_error_message(&from, None, timestamp, device)
            .await?;
        Ok(())
    }

    async fn records(&self, key: StorageServiceKey, known: Option<u64>) -> Result<Option<Records>> {
        let storage = StorageService::new(self.service.clone(), key).await?;
        let manifest = match known {
            Some(version) => storage.manifest_if_changed(version).await?,
            None => Some(storage.manifest().await?),
        };
        let Some(manifest) = manifest else {
            return Ok(None);
        };
        let wanted: Vec<Vec<u8>> = manifest
            .identifiers
            .iter()
            .filter(|id| {
                matches!(
                    id.r#type(),
                    RecordType::Account | RecordType::Contact | RecordType::Groupv2
                )
            })
            .map(|id| id.raw.clone())
            .collect();
        let mut records = Vec::new();
        for keys in wanted.chunks(RECORDS) {
            records.extend(
                storage
                    .read_items(keys.to_vec(), Some(&manifest.record_ikm))
                    .await?,
            );
        }
        Ok(Some(Records {
            version: manifest.version,
            records,
        }))
    }

    async fn group(&self, master_key: &[u8]) -> Result<Option<(Group, Vec<(String, ProfileKey)>)>> {
        let Some(group) = self.fetch_group(master_key).await? else {
            return Ok(None);
        };
        use libsignal_service::groups_v2::Role;
        let keys = group
            .members
            .iter()
            .map(|member| (member.aci.service_id_string(), member.profile_key))
            .collect();
        let group = Group {
            master_key: master_key.to_vec(),
            revision: group.version,
            title: group.title,
            admins: group
                .members
                .iter()
                .filter(|member| member.role == Role::Administrator)
                .map(|member| member.aci.service_id_string())
                .collect(),
            members: group
                .members
                .iter()
                .map(|member| member.aci.service_id_string())
                .collect(),
            announcements: group.announcements_only,
            ended: group.terminated,
            timer: group
                .disappearing_messages_timer
                .map_or(0, |timer| timer.duration),
        };
        Ok(Some((group, keys)))
    }

    async fn leave_group(&self, master_key: &[u8]) -> Result<Option<GroupContextV2>> {
        let me = self.account.aci();
        let key = GroupMasterKey::new(master_key.try_into()?);
        let operations = GroupOperations::new(GroupSecretParams::derive_from_master_key(key));
        let params = ServiceConfiguration::from(self.account.servers).zkgroup_server_public_params;
        let mut tries = 0;
        loop {
            let Some(group) = self.fetch_group(master_key).await? else {
                return Ok(None);
            };
            // Nobody can change one that has ended.
            if group.terminated || !group.members.iter().any(|member| member.aci == me) {
                return Ok(None);
            }
            let revision = group.version + 1;
            let actions = Actions {
                version: revision,
                delete_members: vec![operations.build_remove_member_action(me)?],
                ..Actions::default()
            };
            let mut credentials = self.group_credentials.lock().await;
            let changed = GroupsManager::new(
                self.account.ids(),
                self.service.clone(),
                self.unidentified.clone(),
                &mut *credentials,
                params.clone(),
            )
            .modify_group(&mut rand_09::rng(), master_key, actions)
            .await;
            match changed {
                Ok(change) => {
                    return Ok(Some(GroupContextV2 {
                        master_key: Some(master_key.to_vec()),
                        revision: Some(revision),
                        group_change: Some(change.encode_to_vec()),
                    }));
                }
                // Somebody else may have changed it first.
                Err(_) if tries == 0 => tries += 1,
                Err(err) => return Err(err.into()),
            }
        }
    }

    async fn name(&self, aci: Aci, key: ProfileKey) -> Result<Option<String>> {
        let profile = AccountManager::new(self.service.clone(), self.identified.clone(), Some(key))
            .retrieve_profile(aci)
            .await?;
        Ok(profile.name.map(|name| name.to_string()))
    }

    async fn profile_picture(&self, aci: Aci, key: ProfileKey, known: &str) -> Result<Picture> {
        let profile = AccountManager::new(self.service.clone(), self.identified.clone(), Some(key))
            .retrieve_profile(aci)
            .await;
        let profile = match profile {
            Ok(profile) => profile,
            // No longer on Signal.
            Err(ProfileManagerError::ServiceError(ServiceError::NotFoundError)) => {
                return Ok(Picture::Without);
            }
            Err(err) => return Err(err.into()),
        };
        // A new picture gets a new path.
        let Some(path) = profile.avatar.filter(|path| !path.is_empty()) else {
            return Ok(Picture::Without);
        };
        if path == known {
            return Ok(Picture::Same);
        }
        let encrypted = self.fetch_picture(&path).await?;
        let image = ProfileCipher::new(key).decrypt_avatar(&encrypted)?;
        Ok(Picture::New { id: path, image })
    }

    async fn group_picture(&self, master_key: &[u8], known: &str) -> Result<Picture> {
        let group = self.fetch_group(master_key).await?;
        let path = group.map(|group| group.avatar).unwrap_or_default();
        if path.is_empty() {
            return Ok(Picture::Without);
        }
        if path == known {
            return Ok(Picture::Same);
        }
        let encrypted = self.fetch_picture(&path).await?;
        let key = GroupMasterKey::new(master_key.try_into()?);
        let params = GroupSecretParams::derive_from_master_key(key);
        let image = GroupOperations::new(params).decrypt_avatar(&encrypted);
        // What can't be opened now can't be later.
        let image = image.unwrap_or_default();
        Ok(Picture::New { id: path, image })
    }

    async fn refresh_keys(&self, mut aci: Keys, mut pni: Keys) -> Result<()> {
        let mut manager = AccountManager::new(self.service.clone(), self.identified.clone(), None);
        manager
            .update_pre_key_bundle(&mut aci, ServiceIdKind::Aci)
            .await?;
        manager
            .update_pre_key_bundle(&mut pni, ServiceIdKind::Pni)
            .await?;
        Ok(())
    }

    async fn find(&self, username: &Username) -> Result<Option<Aci>> {
        let mut anonymous = self.unidentified.clone();
        Ok(anonymous.look_up_username(username).await?)
    }

    async fn unlink(&self) -> Result<()> {
        let mut identified = self.identified.clone();
        match identified.unlink_device(self.account.device()?).await {
            // The phone was quicker.
            Ok(_) | Err(ServiceError::Unauthorized) => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

fn send_error(err: MessageSenderError) -> SendError {
    match err {
        MessageSenderError::NotFound { .. } => SendError::Gone,
        MessageSenderError::ProofRequired { .. } => SendError::Refused(
            "Signal wants to know that you are human first. Send a message from your phone.".into(),
        ),
        MessageSenderError::ServiceError(ServiceError::RateLimitExceeded { retry_after }) => {
            SendError::Again(retry_after.map(|wait| wait.num_milliseconds().max(0)))
        }
        MessageSenderError::ServiceError(ServiceError::ServerRejected) => {
            SendError::Refused("Signal refused the message.".into())
        }
        err => {
            crate::mlog!(crate::log::Level::Warn, "chat", "signal: sending: {err}");
            SendError::Again(None)
        }
    }
}
