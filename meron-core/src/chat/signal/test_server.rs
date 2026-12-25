//! Stands in for Signal's servers and everybody on them. The encryption is
//! the real one, both ways: a key that Meron loses or uses twice shows up
//! here as a message that nobody can read.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use futures::channel::mpsc;
use futures::{FutureExt, StreamExt};
use libsignal_service::attachment_cipher::encrypt_in_place;
use libsignal_service::configuration::SignalServers;
use libsignal_service::content::{ContentBody, DataMessage, EditMessage, GroupContextV2};
use libsignal_service::envelope::Envelope;
use libsignal_service::master_key::StorageServiceKey;
use libsignal_service::pre_keys::{KyberPreKeyStoreExt, PreKeysStore};
use libsignal_service::prelude::{ProfileKey, ProtobufMessage};
use libsignal_service::proto::attachment_pointer::{
    AttachmentIdentifier, Flags as AttachmentPointerFlags,
};
use libsignal_service::proto::envelope::Type;
use libsignal_service::proto::{
    AttachmentPointer, Content as Proto, StorageRecord, content, data_message,
};
use libsignal_service::protocol::*;
use libsignal_service::sender::AttachmentSpec;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;
use tokio::sync::watch;

use super::SignalAdapter;
use super::account::{Account, Group};
use super::convert::{group_id, message_ref, parse_ref};
use super::keys::{Identity, Keys, Own};
use super::network::*;
use crate::chat::adapter::{ChatAdapter, Picture};
use crate::chat::conformance::{Contents, SendFault, TestService};
use crate::chat::model::RemoteRef;
use crate::chat::runtime::now_ms;
use crate::chat::store::ChatStore;

pub(super) const ME: &str = "00000000-0000-4000-8000-000000000001";
pub(super) const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
pub(super) const BOB: &str = "00000000-0000-4000-8000-00000000000b";
/// Nobody this account knows.
pub(super) const EVE: &str = "00000000-0000-4000-8000-00000000000e";
const NUMBER: &str = "00000000-0000-4000-8000-0000000000ff";
const GROUP_KEY: [u8; 32] = [7; 32];
/// Meron's device; the phone is 1.
const DEVICE: u8 = 2;

pub(super) fn id(aci: &str) -> Aci {
    Aci::parse_from_service_id_string(aci).unwrap()
}

pub(super) fn the_group() -> String {
    group_id(&GROUP_KEY).unwrap()
}

fn device(number: u8) -> DeviceId {
    DeviceId::try_from(number).unwrap()
}

/// None of the futures here ever wait.
fn now<T>(future: impl Future<Output = T>) -> T {
    future.now_or_never().unwrap()
}

/// Somebody's phone.
struct Phone {
    store: InMemSignalProtocolStore,
    bundle: PreKeyBundle,
}

async fn bundle(
    store: &mut (impl SignedPreKeyStore + KyberPreKeyStore),
    pair: &IdentityKeyPair,
    device_number: u8,
) -> (PreKeyBundle, SignedPreKeyRecord, KyberPreKeyRecord) {
    let mut rng = rand_09::rng();
    let signed = KeyPair::generate(&mut rng);
    let signature = pair
        .private_key()
        .calculate_signature(&signed.public_key.serialize(), &mut rng)
        .unwrap();
    let signed_record = SignedPreKeyRecord::new(
        1.into(),
        Timestamp::from_epoch_millis(1),
        &signed,
        &signature,
    );
    let kyber =
        KyberPreKeyRecord::generate(kem::KeyType::Kyber1024, 1.into(), pair.private_key()).unwrap();
    store
        .save_signed_pre_key(1.into(), &signed_record)
        .await
        .unwrap();
    store.save_kyber_pre_key(1.into(), &kyber).await.unwrap();
    let bundle = PreKeyBundle::new(
        7,
        device(device_number),
        None,
        1.into(),
        signed.public_key,
        signature.to_vec(),
        1.into(),
        kyber.public_key().unwrap(),
        kyber.signature().unwrap(),
        *pair.identity_key(),
    )
    .unwrap();
    (bundle, signed_record, kyber)
}

impl Phone {
    fn new(pair: IdentityKeyPair) -> Self {
        let mut store = InMemSignalProtocolStore::new(pair, 7).unwrap();
        let (bundle, ..) = now(bundle(&mut store, &pair, 1));
        Self { store, bundle }
    }
}

struct Queued {
    from: String,
    to: Identity,
    content: Proto,
    sent: u64,
    received: i64,
    /// Made on the first delivery, and the same on every other.
    envelope: Option<Envelope>,
    spoiled: bool,
    done: bool,
}

struct Message {
    author: String,
    sent: BTreeSet<u64>,
    position: i64,
    text: String,
}

/// What Meron sent, as one recipient read it.
#[derive(Debug, Clone)]
pub(super) struct Sent {
    pub to: String,
    pub content: content::Content,
    pub sent: u64,
    /// Whether it says whose the phone number is.
    pub proves_number: bool,
}

pub(super) struct State {
    pair: IdentityKeyPair,
    number_pair: IdentityKeyPair,
    phones: BTreeMap<String, Phone>,
    /// What others need to write to Meron.
    meron: Option<PreKeyBundle>,
    meron_number: Option<PreKeyBundle>,
    queue: Vec<Queued>,
    rooms: BTreeMap<String, Vec<Message>>,
    clock: i64,
    fault: Option<SendFault>,
    /// Files, encrypted, and how many of them Meron uploaded.
    pub files: BTreeMap<String, Vec<u8>>,
    pub uploads: usize,
    /// Whom messages don't reach for now.
    pub unreachable: BTreeSet<String>,
    /// How many receipts get lost on their way to the server.
    pub lose_acks: usize,
    pub sent: Vec<Sent>,
    pub asked_again: Vec<(String, u64)>,
    pub group: Group,
    pub records: Option<Vec<StorageRecord>>,
    pub names: BTreeMap<String, String>,
    /// Whose they are.
    pub usernames: BTreeMap<String, String>,
    /// Of people, and of the "group": what each is called, and the image.
    pub pictures: BTreeMap<String, (String, Vec<u8>)>,
    pub key_refreshes: usize,
    pub read_receipts: bool,
    /// Whether the next code is scanned, and how many were shown.
    pub scanned: watch::Sender<Option<bool>>,
    pub codes: usize,
    /// Whether the phone removed Meron from the account.
    pub unlinked: bool,
    pub unlinks: usize,
}

pub(crate) struct Server {
    state: Mutex<State>,
    changed: watch::Sender<()>,
    /// Whether the tests' "room" is a group.
    group: bool,
}

impl Server {
    fn picture(&self, of: &str, known: &str) -> Picture {
        match self.state().pictures.get(of).cloned() {
            None => Picture::Without,
            Some((id, _)) if id == known => Picture::Same,
            Some((id, image)) => Picture::New { id, image },
        }
    }

    pub(crate) fn new(group: bool) -> Arc<Self> {
        let mut rng = rand_09::rng();
        let pair = IdentityKeyPair::generate(&mut rng);
        let mut phones = BTreeMap::new();
        phones.insert(ME.to_string(), Phone::new(pair));
        for person in [ALICE, BOB, EVE] {
            phones.insert(
                person.to_string(),
                Phone::new(IdentityKeyPair::generate(&mut rng)),
            );
        }
        let people = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect();
        Arc::new(Self {
            state: Mutex::new(State {
                pair,
                number_pair: IdentityKeyPair::generate(&mut rng),
                phones,
                meron: None,
                meron_number: None,
                queue: Vec::new(),
                rooms: BTreeMap::new(),
                clock: 0,
                fault: None,
                unlinked: false,
                unlinks: 0,
                files: BTreeMap::new(),
                uploads: 0,
                unreachable: BTreeSet::new(),
                lose_acks: 0,
                sent: Vec::new(),
                asked_again: Vec::new(),
                group: Group {
                    master_key: GROUP_KEY.to_vec(),
                    revision: 1,
                    title: "Book club".into(),
                    members: people(&[ME, ALICE, BOB]),
                    admins: people(&[ALICE]),
                    announcements: false,
                    ended: false,
                    timer: 0,
                },
                records: None,
                names: BTreeMap::new(),
                usernames: BTreeMap::new(),
                pictures: BTreeMap::new(),
                key_refreshes: 0,
                read_receipts: true,
                scanned: watch::Sender::new(None),
                codes: 0,
            }),
            changed: watch::Sender::new(()),
            group,
        })
    }

    pub(super) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub(super) fn signal_adapter(self: &Arc<Self>, store: &Arc<ChatStore>) -> SignalAdapter {
        SignalAdapter::with_network(store.clone(), Arc::new(Connector(self.clone())))
    }

    /// Encrypt a file and keep it, as whoever sends one does.
    pub(super) fn store_file(
        &self,
        mime: &str,
        name: Option<String>,
        mut bytes: Vec<u8>,
    ) -> AttachmentPointer {
        let size = bytes.len() as u32;
        bytes.resize(bytes.len().max(541), 0);
        encrypt_in_place([1; 16], [9; 64], &mut bytes);
        let mut state = self.state();
        let place = format!("file{}", state.files.len());
        let pointer = AttachmentPointer {
            content_type: Some(mime.into()),
            key: Some(vec![9; 64]),
            size: Some(size),
            digest: Some(Sha256::digest(&bytes).to_vec()),
            file_name: name,
            cdn_number: Some(3),
            attachment_identifier: Some(AttachmentIdentifier::CdnKey(place.clone())),
            ..AttachmentPointer::default()
        };
        state.files.insert(place, bytes);
        pointer
    }

    /// Queue something for Meron, sent now. Returns when that was.
    pub(super) fn deliver(&self, from: &str, content: impl Into<ContentBody>) -> u64 {
        self.deliver_to(from, Identity::Aci, content.into(), None, false)
    }

    /// The same for something that was changed on the way.
    pub(super) fn deliver_spoiled(&self, from: &str, content: impl Into<ContentBody>) -> u64 {
        self.deliver_to(from, Identity::Aci, content.into(), None, true)
    }

    pub(super) fn deliver_to(
        &self,
        from: &str,
        to: Identity,
        body: ContentBody,
        sent: Option<u64>,
        spoiled: bool,
    ) -> u64 {
        let mut state = self.state();
        let received = state.tick();
        let sent = sent.unwrap_or(received as u64);
        state.queue.push(Queued {
            from: from.into(),
            to,
            content: body.into_proto(),
            sent,
            received,
            envelope: None,
            spoiled,
            done: false,
        });
        drop(state);
        self.changed.send_replace(());
        sent
    }

    /// The server's own word that something Meron sent has arrived.
    pub(super) fn deliver_receipt(&self, from: &str, sent: u64) {
        let mut state = self.state();
        let received = state.tick();
        state.queue.push(Queued {
            from: from.into(),
            to: Identity::Aci,
            content: Proto::default(),
            sent,
            received,
            envelope: Some(Envelope {
                r#type: Some(Type::ServerDeliveryReceipt as i32),
                source_service_id: Some(from.into()),
                source_device_id: Some(1),
                destination_service_id: Some(id(ME).service_id_string()),
                client_timestamp: Some(sent),
                server_timestamp: Some(received as u64),
                ..Envelope::default()
            }),
            spoiled: false,
            done: false,
        });
        drop(state);
        self.changed.send_replace(());
    }

    pub(super) fn new_phone(&self, person: &str) {
        let pair = IdentityKeyPair::generate(&mut rand_09::rng());
        self.state().phones.insert(person.into(), Phone::new(pair));
    }

    pub(super) fn waiting(&self) -> usize {
        self.state().queue.iter().filter(|item| !item.done).count()
    }

    /// A message in the group, or to this account alone.
    pub(super) fn text(&self, group: bool, body: &str) -> DataMessage {
        DataMessage {
            body: Some(body.into()),
            group_v2: group.then(|| GroupContextV2 {
                master_key: Some(GROUP_KEY.to_vec()),
                revision: Some(self.state().group.revision),
                group_change: None,
            }),
            ..DataMessage::default()
        }
    }

    fn is_in_group(&self, sent: u64) -> bool {
        self.state()
            .rooms
            .get(&the_group())
            .is_some_and(|room| room.iter().any(|message| message.sent.contains(&sent)))
    }

    /// What Meron sent `to`, other than sync messages and receipts.
    pub(super) fn sent_to(&self, to: &str) -> Vec<(u64, DataMessage)> {
        let state = self.state();
        let sent = state.sent.iter().filter(|sent| sent.to == to);
        sent.filter_map(|sent| match &sent.content {
            content::Content::DataMessage(message) => Some((sent.sent, message.clone())),
            _ => None,
        })
        .collect()
    }

    /// An account that is already linked.
    async fn link_account(&self, aci: &mut Keys, pni: &mut Keys) -> Account {
        let (pair, number_pair) = {
            let state = self.state();
            (state.pair, state.number_pair)
        };
        let (meron, ..) = register(aci, &pair).await;
        let (meron_number, ..) = register(pni, &number_pair).await;
        let mut state = self.state();
        state.meron = Some(meron);
        state.meron_number = Some(meron_number);
        Account {
            servers: SignalServers::Staging,
            phone: "+12025550100".into(),
            aci: ME.parse().unwrap(),
            pni: NUMBER.parse().unwrap(),
            device: DEVICE,
            password: "secret".into(),
            registration_id: 7,
            pni_registration_id: 7,
            aci_keys: pair.serialize().into(),
            pni_keys: number_pair.serialize().into(),
            profile_key: [3; 32],
            master_key: Some([4; 32]),
            read_receipts: state.read_receipts,
            typing_indicators: Some(state.read_receipts),
        }
    }
}

/// Meron's own keys, kept as the library keeps them: the signed Kyber key is
/// the last resort.
async fn register(
    keys: &mut Keys,
    pair: &IdentityKeyPair,
) -> (PreKeyBundle, SignedPreKeyRecord, KyberPreKeyRecord) {
    let made = bundle(keys, pair, DEVICE).await;
    keys.store_last_resort_kyber_pre_key(1.into(), &made.2)
        .await
        .unwrap();
    keys.mark_signed_pre_keys_active(&made.1, &made.2)
        .await
        .unwrap();
    made
}

fn padded(content: &Proto) -> Vec<u8> {
    let mut bytes = content.encode_to_vec();
    bytes.push(0x80);
    bytes.resize(bytes.len().next_multiple_of(80), 0);
    bytes
}

fn unpadded(mut bytes: Vec<u8>) -> Vec<u8> {
    while bytes.pop() == Some(0) {}
    bytes
}

impl State {
    fn tick(&mut self) -> i64 {
        self.clock = now_ms().max(self.clock + 1);
        self.clock
    }

    /// The envelope for a queued message, encrypted on its first delivery.
    fn envelope(&mut self, index: usize) -> Envelope {
        let item = &mut self.queue[index];
        if let Some(envelope) = &item.envelope {
            return envelope.clone();
        }
        let (name, bundle) = match item.to {
            Identity::Aci => (id(ME).service_id_string(), &self.meron),
            Identity::Pni => (
                Pni::from_uuid_bytes(NUMBER.parse::<uuid::Uuid>().unwrap().into_bytes())
                    .service_id_string(),
                &self.meron_number,
            ),
        };
        let meron = ProtocolAddress::new(name.clone(), device(DEVICE));
        let from = ProtocolAddress::new(item.from.clone(), device(1));
        let phone = self.phones.get_mut(&item.from).unwrap();
        let mut rng = rand_09::rng();
        let store = &mut phone.store;
        if now(store.load_session(&meron)).unwrap().is_none() {
            now(process_prekey_bundle(
                &meron,
                &from,
                &mut store.session_store,
                &mut store.identity_store,
                bundle.as_ref().unwrap(),
                SystemTime::now(),
                &mut rng,
            ))
            .unwrap();
        }
        let message = now(message_encrypt(
            &padded(&item.content),
            &meron,
            &from,
            &mut store.session_store,
            &mut store.identity_store,
            SystemTime::now(),
            &mut rng,
        ))
        .unwrap();
        let mut bytes = message.serialize().to_vec();
        if item.spoiled {
            let last = bytes.len() - 1;
            bytes[last] ^= 1;
        }
        let kind = match message.message_type() {
            CiphertextMessageType::PreKey => Type::PrekeyMessage,
            _ => Type::DoubleRatchet,
        };
        let envelope = Envelope {
            r#type: Some(kind as i32),
            source_service_id: Some(item.from.clone()),
            source_device_id: Some(1),
            destination_service_id: Some(name),
            client_timestamp: Some(item.sent),
            server_timestamp: Some(item.received as u64),
            content: Some(bytes),
            ..Envelope::default()
        };
        item.envelope = Some(envelope.clone());
        envelope
    }

    /// Record a message in a conversation, once.
    fn record(&mut self, room: &str, author: &str, sent: u64, received: i64, text: &str) {
        let messages = self.rooms.entry(room.into()).or_default();
        if messages
            .iter()
            .any(|message| message.author == author && message.sent.contains(&sent))
        {
            return;
        }
        messages.push(Message {
            author: author.into(),
            sent: BTreeSet::from([sent]),
            position: received,
            text: text.into(),
        });
    }

    fn message(&mut self, author: &str, sent: u64) -> Option<&mut Message> {
        self.rooms
            .values_mut()
            .flatten()
            .find(|message| message.author == author && message.sent.contains(&sent))
    }

    fn forget(&mut self, author: &str, sent: u64) {
        for messages in self.rooms.values_mut() {
            messages.retain(|message| message.author != author || !message.sent.contains(&sent));
        }
    }

    /// What Meron's message does to the conversation.
    fn carry_out(&mut self, to: &str, content: &content::Content, sent: u64) {
        match content {
            content::Content::DataMessage(message) => {
                let room = match &message.group_v2 {
                    Some(group) => group_id(group.master_key()).unwrap(),
                    None => to.to_string(),
                };
                if let Some(delete) = &message.delete {
                    self.forget(ME, delete.target_sent_timestamp());
                } else if message.body.is_some() || !message.attachments.is_empty() {
                    let body = message.body();
                    let newest = self
                        .rooms
                        .get(&room)
                        .and_then(|messages| messages.last())
                        .map_or(0, |message| message.position);
                    let position = (newest + 1).max(sent as i64);
                    self.clock = self.clock.max(position);
                    self.record(&room, ME, sent, position, body);
                }
            }
            content::Content::EditMessage(edit) => {
                let text = edit.data_message.as_ref().unwrap().body().to_string();
                if let Some(message) = self.message(ME, edit.target_sent_timestamp()) {
                    message.text = text;
                    message.sent.insert(sent);
                }
            }
            _ => {}
        }
    }
}

/// Where a file is, by the name it was given.
fn file_name(file: &AttachmentPointer) -> &str {
    match file.attachment_identifier.as_ref() {
        Some(AttachmentIdentifier::CdnKey(name)) => name,
        _ => panic!("no name"),
    }
}

struct Connector(Arc<Server>);

#[async_trait]
impl Network for Connector {
    fn trust_roots(&self, _account: &Account) -> Vec<PublicKey> {
        Vec::new()
    }

    async fn link(
        &self,
        mut aci: Keys,
        mut pni: Keys,
        mut code: mpsc::Sender<String>,
    ) -> Result<Account> {
        let mut scanned = {
            let mut state = self.0.state();
            state.codes += 1;
            code.try_send(format!("sgnl://linkdevice?{}", state.codes))?;
            state.scanned.subscribe()
        };
        let Some(yes) = *scanned.wait_for(|scanned| scanned.is_some()).await? else {
            bail!("no answer");
        };
        self.0.state().scanned.send_replace(None);
        if !yes {
            bail!("the server hung up");
        }
        let server = self.0.clone();
        super::on_thread(move || async move { Ok(server.link_account(&mut aci, &mut pni).await) })
            .await
    }

    async fn fetch(&self, _account: &Account, file: &AttachmentPointer) -> Result<Vec<u8>> {
        let state = self.0.state();
        let bytes = state.files.get(file_name(file));
        Ok(bytes.context("Signal no longer has this file")?.clone())
    }

    async fn connect(&self, _account: &Account) -> Result<Connection> {
        let server = self.0.clone();
        if server.state().unlinked {
            return Err(Unlinked.into());
        }
        let changes = server.changed.subscribe();
        let start = (server.clone(), changes, 0, false);
        let incoming =
            futures::stream::unfold(start, |(server, mut changes, next, caught_up)| async move {
                loop {
                    changes.borrow_and_update();
                    let found = {
                        let mut state = server.state();
                        let index =
                            (next..state.queue.len()).find(|index| !state.queue[*index].done);
                        index.map(|index| (index, state.envelope(index)))
                    };
                    if let Some((index, envelope)) = found {
                        let acked = server.clone();
                        let ack = move || {
                            let mut state = acked.state();
                            match state.lose_acks {
                                0 => state.queue[index].done = true,
                                _ => state.lose_acks -= 1,
                            }
                        };
                        let item = Incoming::Envelope(Box::new(envelope), Box::new(ack));
                        return Some((Ok(item), (server, changes, index + 1, caught_up)));
                    }
                    if !caught_up {
                        return Some((Ok(Incoming::QueueEmpty), (server, changes, next, true)));
                    }
                    if changes.changed().await.is_err() {
                        return None;
                    }
                }
            });
        Ok(Connection {
            incoming: incoming.boxed_local(),
            link: Arc::new(FakeLink(server)),
        })
    }
}

struct FakeLink(Arc<Server>);

impl FakeLink {
    /// Encrypt for one phone, as the library does, and have the phone read it.
    async fn send_one(&self, mut keys: Keys, to: &str, body: &ContentBody) -> Proto {
        let meron = ProtocolAddress::new(ME.into(), device(DEVICE));
        let phone_address = ProtocolAddress::new(to.into(), device(1));
        let mut rng = rand_09::rng();
        if keys.load_session(&phone_address).await.unwrap().is_none() {
            let bundle = self.0.state().phones[to].bundle.clone();
            process_prekey_bundle(
                &phone_address,
                &meron,
                &mut keys.clone(),
                &mut keys,
                &bundle,
                SystemTime::now(),
                &mut rng,
            )
            .await
            .unwrap();
        }
        let message = message_encrypt(
            &padded(&body.clone().into_proto()),
            &phone_address,
            &meron,
            &mut keys.clone(),
            &mut keys,
            SystemTime::now(),
            &mut rng,
        )
        .await
        .unwrap();
        let mut state = self.0.state();
        let store = &mut state.phones.get_mut(to).unwrap().store;
        let bytes = now(message_decrypt(
            &message,
            &meron,
            &phone_address,
            &mut store.session_store,
            &mut store.identity_store,
            &mut store.pre_key_store,
            &store.signed_pre_key_store,
            &mut store.kyber_pre_key_store,
            &mut rng,
        ))
        .expect("the recipient can't read it");
        Proto::decode(&*unpadded(bytes)).unwrap()
    }
}

#[async_trait(?Send)]
impl Link for FakeLink {
    async fn send(
        &self,
        aci: Keys,
        to: Vec<Recipient>,
        body: ContentBody,
        timestamp: u64,
        _group: bool,
    ) -> Result<Vec<std::result::Result<(), SendError>>> {
        let message = matches!(body, ContentBody::DataMessage(_));
        let fault = message.then(|| self.0.state().fault.take()).flatten();
        match fault {
            Some(SendFault::LostSend) => bail!("the connection broke"),
            Some(SendFault::Refused) => {
                let refused = || Err(SendError::Refused("no".into()));
                return Ok(to.iter().map(|_| refused()).collect());
            }
            _ => {}
        }
        let mut results = Vec::new();
        for recipient in to {
            let to = recipient.id.service_id_string();
            if self.0.state().unreachable.contains(&to) {
                results.push(Err(SendError::Again(Some(10))));
                continue;
            }
            let content = self.send_one(aci.clone(), &to, &body).await;
            let content = content.content.unwrap();
            let mut state = self.0.state();
            state.carry_out(&to, &content, timestamp);
            state.sent.push(Sent {
                to,
                content,
                sent: timestamp,
                proves_number: recipient.prove_number,
            });
            results.push(Ok(()));
        }
        if let Some(SendFault::LostAnswer) = fault {
            bail!("the connection broke");
        }
        Ok(results)
    }

    async fn upload(
        &self,
        _aci: Keys,
        spec: AttachmentSpec,
        bytes: Vec<u8>,
    ) -> std::result::Result<AttachmentPointer, UploadError> {
        if bytes == b"too large" {
            return Err(UploadError::TooLarge);
        }
        self.0.state().uploads += 1;
        let voice = spec.voice_note == Some(true);
        let mut pointer = self.0.store_file(&spec.content_type, spec.file_name, bytes);
        pointer.flags = voice.then_some(AttachmentPointerFlags::VoiceMessage as u32);
        Ok(pointer)
    }

    async fn ask_again(
        &self,
        _aci: Keys,
        from: ServiceId,
        _device: DeviceId,
        timestamp: u64,
    ) -> Result<()> {
        let from = from.service_id_string();
        self.0.state().asked_again.push((from, timestamp));
        Ok(())
    }

    async fn records(&self, _: StorageServiceKey, known: Option<u64>) -> Result<Option<Records>> {
        let records = self.0.state().records.clone();
        Ok(records.filter(|_| known != Some(1)).map(|records| Records {
            version: 1,
            records,
        }))
    }

    async fn group(&self, master_key: &[u8]) -> Result<Option<(Group, Vec<(String, ProfileKey)>)>> {
        let group = self.0.state().group.clone();
        if group.master_key != master_key || !group.members.iter().any(|member| member == ME) {
            return Ok(None);
        }
        let keys = group.members.iter().cloned();
        let keys = keys.map(|id| (id, ProfileKey::create([5; 32]))).collect();
        Ok(Some((group, keys)))
    }

    async fn leave_group(&self, master_key: &[u8]) -> Result<Option<GroupContextV2>> {
        let mut state = self.0.state();
        let group = &mut state.group;
        if group.master_key != master_key || !group.has(ME) {
            return Ok(None);
        }
        group.members.retain(|member| member != ME);
        group.revision += 1;
        Ok(Some(GroupContextV2 {
            master_key: Some(master_key.to_vec()),
            revision: Some(group.revision),
            group_change: Some(b"left".to_vec()),
        }))
    }

    async fn name(&self, aci: Aci, _key: ProfileKey) -> Result<Option<String>> {
        let name = self.0.state().names.get(&aci.service_id_string()).cloned();
        Ok(name)
    }

    async fn profile_picture(&self, aci: Aci, _key: ProfileKey, known: &str) -> Result<Picture> {
        Ok(self.0.picture(&aci.service_id_string(), known))
    }

    async fn group_picture(&self, _master_key: &[u8], known: &str) -> Result<Picture> {
        Ok(self.0.picture("group", known))
    }

    async fn refresh_keys(&self, _aci: Keys, _pni: Keys) -> Result<()> {
        self.0.state().key_refreshes += 1;
        Ok(())
    }

    async fn find(&self, username: &Username) -> Result<Option<Aci>> {
        let found = self.0.state().usernames.get(&username.to_string()).cloned();
        Ok(found.map(|aci| id(&aci)))
    }

    async fn unlink(&self) -> Result<()> {
        self.0.state().unlinks += 1;
        Ok(())
    }
}

impl TestService for Arc<Server> {
    fn sign_in(&self, store: &ChatStore) {
        // The store is only borrowed, so this takes the way out of an open
        // and shut database.
        let (path, key) = (store.path().to_path_buf(), crate::chat::conformance::KEY);
        let store = Arc::new(ChatStore::open(&path, key).unwrap());
        let (pair, number_pair) = {
            let state = self.state();
            (state.pair, state.number_pair)
        };
        let own = |own| {
            Some(Own {
                pair: own,
                registration_id: 7,
                me: (ME.into(), *pair.identity_key()),
            })
        };
        let mut aci = Keys::direct(store.clone(), Identity::Aci, own(pair));
        let mut pni = Keys::direct(store.clone(), Identity::Pni, own(number_pair));
        let account = now(self.link_account(&mut aci, &mut pni));
        store.write_private(&[account.write().unwrap()]).unwrap();
    }

    fn adapter(&self, store: &Arc<ChatStore>) -> Arc<dyn ChatAdapter> {
        Arc::new(self.signal_adapter(store))
    }

    /// A room is a group with everybody in it, or a chat with Alice. The
    /// lobby is a chat with Bob.
    fn conversation(&self, name: &'static str) -> &'static str {
        match name {
            "room" if self.group => the_group().leak(),
            "room" => ALICE,
            _ => BOB,
        }
    }

    fn say(&self, conversation: &str, text: &str) -> RemoteRef {
        let group = conversation == the_group();
        let from = if group { ALICE } else { conversation };
        let sent = self.deliver(from, self.text(group, text));
        let mut state = self.state();
        state.record(conversation, from, sent, sent as i64, text);
        message_ref(from, sent)
    }

    fn edit(&self, target: &RemoteRef, text: &str) {
        let (author, sent) = parse_ref(target).unwrap();
        let group = self.is_in_group(sent);
        let edit = EditMessage {
            target_sent_timestamp: Some(sent),
            data_message: Some(self.text(group, text)),
        };
        let edited = self.deliver(author, edit);
        let mut state = self.state();
        let message = state.message(author, sent).unwrap();
        message.text = text.into();
        message.sent.insert(edited);
    }

    fn delete(&self, target: &RemoteRef) {
        let (author, sent) = parse_ref(target).unwrap();
        let delete = DataMessage {
            delete: Some(data_message::Delete {
                target_sent_timestamp: Some(sent),
            }),
            ..self.text(self.is_in_group(sent), "")
        };
        self.deliver(author, delete);
        self.state().forget(author, sent);
    }

    fn forget_updates(&self) {
        unreachable!("Signal has no history to fall back on");
    }

    fn fail_next_send(&self, fault: SendFault) {
        self.state().fault = Some(fault);
    }

    fn contents(&self) -> Contents {
        let state = self.state();
        state
            .rooms
            .iter()
            .map(|(room, messages)| {
                let messages = messages
                    .iter()
                    .map(|message| (message.position, message.text.clone()));
                (room.clone(), messages.collect())
            })
            .collect()
    }
}
