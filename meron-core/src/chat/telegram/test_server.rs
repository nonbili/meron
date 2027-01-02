//! Telegram as far as the adapter can tell, in memory: it numbers updates,
//! replays them, forgets them, and refuses a `random_id` it has seen.

use async_trait::async_trait;
use grammers_mtsender::{InvocationError, RpcError};
use grammers_session::updates::UpdatesLike;
use grammers_tl_types as tl;
use grammers_tl_types::{Deserializable, Identifiable, Serializable};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use tl::enums::{Peer, Update};
use tl::functions as f;
use tokio::sync::mpsc;

use super::convert::{channel_key, message_ref, peer_key};
use super::receiver::CHATS_VERSION;
use super::rpc::Rpc;
use super::session::set_self_id;
use super::{ApiCredentials, TelegramAdapter};
use crate::chat::adapter::ChatAdapter;
use crate::chat::conformance::{Contents, SendFault, TestService};
use crate::chat::model::RemoteRef;
use crate::chat::store::ChatStore;

/// This account.
pub const ME: i64 = 1;
pub const GRACE: i64 = 5;
/// Updates in one answer; more come in slices.
const SLICE: usize = 3;
/// Messages that come with a channel's "too long".
const NEWEST: usize = 2;

pub fn peer(conversation: &str) -> Peer {
    let id = conversation[1..].parse().unwrap();
    match &conversation[..1] {
        "u" => tl::types::PeerUser { user_id: id }.into(),
        "g" => tl::types::PeerChat { chat_id: id }.into(),
        _ => tl::types::PeerChannel { channel_id: id }.into(),
    }
}

/// A type with every optional field left out, from its required ones. The
/// generated types have too many fields to spell out, and no default.
pub fn bare<T: Deserializable>(fields: &[Vec<u8>]) -> T {
    T::from_bytes(&fields.concat()).unwrap()
}

pub fn no_flags() -> Vec<u8> {
    0u32.to_bytes()
}

pub fn message(
    conversation: &str,
    id: i32,
    from: i64,
    date: i32,
    text: &str,
) -> tl::types::Message {
    let mut message: tl::types::Message = bare(&[
        no_flags(),
        no_flags(),
        id.to_bytes(),
        peer(conversation).to_bytes(),
        date.to_bytes(),
        text.to_string().to_bytes(),
    ]);
    message.out = from == ME;
    // As Telegram does, a private message only says so by its direction.
    message.from_id =
        (!conversation.starts_with('u')).then(|| tl::types::PeerUser { user_id: from }.into());
    message
}

pub fn user(id: i64, name: &str) -> tl::types::User {
    let mut user: tl::types::User = bare(&[no_flags(), no_flags(), id.to_bytes()]);
    user.access_hash = Some(id * 1000);
    user.first_name = Some(name.into());
    user
}

pub fn channel(id: i64, title: &str) -> tl::types::Channel {
    let mut channel: tl::types::Channel = bare(&[
        no_flags(),
        no_flags(),
        id.to_bytes(),
        title.to_string().to_bytes(),
        tl::enums::ChatPhoto::Empty.to_bytes(),
        0i32.to_bytes(),
    ]);
    channel.access_hash = Some(id * 1000);
    channel.megagroup = true;
    channel
}

pub fn group(id: i64, title: &str) -> tl::types::Chat {
    bare(&[
        no_flags(),
        id.to_bytes(),
        title.to_string().to_bytes(),
        tl::enums::ChatPhoto::Empty.to_bytes(),
        2i32.to_bytes(),
        0i32.to_bytes(),
        1i32.to_bytes(),
    ])
}

fn dialog(conversation: &str, top: i32, pts: Option<i32>) -> tl::types::Dialog {
    let settings: tl::types::PeerNotifySettings = bare(&[no_flags()]);
    let mut dialog: tl::types::Dialog = bare(&[
        no_flags(),
        peer(conversation).to_bytes(),
        top.to_bytes(),
        [0u8; 24].to_vec(),
        tl::enums::PeerNotifySettings::from(settings).to_bytes(),
    ]);
    dialog.pts = pts;
    dialog
}

pub fn document(
    id: i64,
    dc_id: i32,
    name: &str,
    mime: &str,
    size: usize,
) -> tl::enums::MessageMedia {
    let name = tl::types::DocumentAttributeFilename {
        file_name: name.into(),
    };
    let document = tl::types::Document {
        id,
        access_hash: id.wrapping_mul(1000),
        file_reference: vec![1],
        date: 1,
        mime_type: mime.into(),
        size: size as i64,
        thumbs: None,
        video_thumbs: None,
        dc_id,
        attributes: vec![name.into()],
    };
    let mut media: tl::types::MessageMediaDocument = bare(&[no_flags()]);
    media.document = Some(document.into());
    media.into()
}

pub fn rpc_error(code: i32, name: &str) -> InvocationError {
    InvocationError::Rpc(RpcError::from(tl::types::RpcError {
        error_code: code,
        error_message: name.into(),
    }))
}

#[derive(Clone)]
enum Event {
    New(String, i32),
    Edited(String, i32),
    Deleted(i32),
}

/// One of Telegram's update sequences. Its position is the number of events.
#[derive(Default)]
struct Sequence {
    events: Vec<Event>,
    forgotten: usize,
    last_id: i32,
}

#[derive(Default)]
pub struct State {
    /// By channel, and 0 for everything else.
    sequences: BTreeMap<i64, Sequence>,
    messages: BTreeMap<String, BTreeMap<i32, tl::types::Message>>,
    random_ids: HashMap<i64, i32>,
    clock: i32,
    fault: Option<SendFault>,
    live: Option<mpsc::Sender<UpdatesLike>>,
    /// Don't deliver updates as they happen.
    pub quiet: bool,
    /// Answers to give instead of the real one, by request.
    pub answers: VecDeque<(u32, Result<Vec<u8>, InvocationError>)>,
    pub requests: Vec<(u32, Vec<u8>)>,
    pub moved_to: Option<i32>,
    /// Goes with the next message posted.
    pub attach: Option<tl::enums::MessageMedia>,
    forwarding: Option<tl::enums::MessageFwdHeader>,
    /// What is in the files, by id, and the pieces of those being handed over.
    pub files: HashMap<i64, Vec<u8>>,
    pieces: HashMap<i64, BTreeMap<i32, Vec<u8>>>,
    /// Which servers were asked besides the account's.
    pub asked: Vec<i32>,
    /// Those that have yet to meet the account.
    pub strangers: HashSet<i32>,
    /// The last one exported, which is the only one good.
    exported: u8,
    /// Runs while the next request of a kind is on its way.
    #[allow(clippy::type_complexity)]
    pub meanwhile: Option<(u32, Box<dyn FnOnce() + Send>)>,
}

pub struct Server {
    kind: &'static str,
    state: Mutex<State>,
}

fn sequence_of(conversation: &str) -> i64 {
    conversation
        .strip_prefix('c')
        .map_or(0, |id| id.parse().unwrap())
}

fn people() -> Vec<tl::enums::User> {
    let mut me = user(ME, "Ada");
    me.is_self = true;
    vec![
        me.into(),
        user(GRACE, "Grace").into(),
        user(6, "Alan").into(),
    ]
}

impl State {
    /// The groups and channels the account is in: those with messages.
    fn places(&self) -> Vec<tl::enums::Chat> {
        let title = |id| if id == 100 { "Garden" } else { "Harbor" };
        self.messages
            .keys()
            .filter_map(|conversation| match peer(conversation) {
                Peer::User(_) => None,
                Peer::Chat(p) => Some(group(p.chat_id, title(p.chat_id)).into()),
                Peer::Channel(p) => Some(channel(p.channel_id, title(p.channel_id)).into()),
            })
            .collect()
    }

    /// Positions start at 1, as 0 means none.
    fn pts(&self, sequence: i64) -> i32 {
        self.sequences
            .get(&sequence)
            .map_or(0, |sequence| sequence.events.len()) as i32
            + 1
    }

    fn update(&self, sequence: i64, event: &Event, pts: i32) -> Option<Update> {
        let pts_count = 1;
        let current = |conversation: &String, id: &i32| {
            let message = self.messages.get(conversation)?.get(id)?;
            Some(tl::enums::Message::from(message.clone()))
        };
        Some(match (event, sequence) {
            (Event::New(conversation, id), 0) => tl::types::UpdateNewMessage {
                message: current(conversation, id)?,
                pts,
                pts_count,
            }
            .into(),
            (Event::New(conversation, id), _) => tl::types::UpdateNewChannelMessage {
                message: current(conversation, id)?,
                pts,
                pts_count,
            }
            .into(),
            (Event::Edited(conversation, id), 0) => tl::types::UpdateEditMessage {
                message: current(conversation, id)?,
                pts,
                pts_count,
            }
            .into(),
            (Event::Edited(conversation, id), _) => tl::types::UpdateEditChannelMessage {
                message: current(conversation, id)?,
                pts,
                pts_count,
            }
            .into(),
            (Event::Deleted(id), 0) => tl::types::UpdateDeleteMessages {
                messages: vec![*id],
                pts,
                pts_count,
            }
            .into(),
            (Event::Deleted(id), channel_id) => tl::types::UpdateDeleteChannelMessages {
                channel_id,
                messages: vec![*id],
                pts,
                pts_count,
            }
            .into(),
        })
    }

    /// Record an event and tell whoever is connected.
    fn happen(
        &mut self,
        sequence: i64,
        event: Event,
        random_id: Option<i64>,
    ) -> tl::enums::Updates {
        self.sequences
            .entry(sequence)
            .or_default()
            .events
            .push(event.clone());
        let mut updates = Vec::new();
        if let (Some(random_id), Event::New(_, id)) = (random_id, &event) {
            updates.push(tl::types::UpdateMessageId { id: *id, random_id }.into());
        }
        updates.extend(self.update(sequence, &event, self.pts(sequence)));
        let updates = tl::enums::Updates::from(tl::types::Updates {
            updates,
            users: people(),
            chats: self.places(),
            date: self.clock,
            seq: 0,
        });
        self.deliver(updates.clone());
        updates
    }

    pub fn deliver(&self, updates: tl::enums::Updates) {
        if !self.quiet
            && let Some(live) = &self.live
        {
            let _ = live.try_send(UpdatesLike::Updates(updates));
        }
    }

    fn post(
        &mut self,
        conversation: &str,
        from: i64,
        text: &str,
        random_id: Option<i64>,
    ) -> (i32, tl::enums::Updates) {
        self.clock += 1;
        let sequence = sequence_of(conversation);
        let numbers = self.sequences.entry(sequence).or_default();
        numbers.last_id += 1;
        let id = numbers.last_id;
        let mut message = message(conversation, id, from, self.clock, text);
        message.media = self.attach.take();
        message.fwd_from = self.forwarding.take();
        self.messages
            .entry(conversation.into())
            .or_default()
            .insert(id, message);
        let event = Event::New(conversation.into(), id);
        (id, self.happen(sequence, event, random_id))
    }

    /// New messages and other updates after `pts`, and the position they lead
    /// to. `None` when that is too long ago.
    #[allow(clippy::type_complexity)]
    fn since(
        &self,
        sequence: i64,
        pts: i32,
    ) -> Option<(Vec<tl::enums::Message>, Vec<Update>, i32)> {
        let Some(log) = self.sequences.get(&sequence) else {
            return Some((Vec::new(), Vec::new(), pts));
        };
        let seen = pts as usize - 1;
        if seen < log.forgotten {
            return None;
        }
        let (mut new, mut other) = (Vec::new(), Vec::new());
        let end = log.events.len().min(seen + SLICE);
        for (i, event) in log.events.iter().enumerate().take(end).skip(seen) {
            match self.update(sequence, event, i as i32 + 2) {
                Some(Update::NewMessage(update)) => new.push(update.message),
                Some(Update::NewChannelMessage(update)) => new.push(update.message),
                Some(update) => other.push(update),
                None => {}
            }
        }
        Some((new, other, end as i32 + 1))
    }

    fn difference(&self, pts: i32) -> tl::enums::updates::Difference {
        use tl::types::updates as t;
        let Some((new_messages, other_updates, to)) = self.since(0, pts) else {
            return t::DifferenceTooLong { pts: self.pts(0) }.into();
        };
        if to == pts {
            return t::DifferenceEmpty {
                date: self.clock.max(1),
                seq: 0,
            }
            .into();
        }
        let state = t::State {
            pts: to,
            qts: 1,
            date: self.clock,
            seq: 0,
            unread_count: 0,
        }
        .into();
        if to == self.pts(0) {
            t::Difference {
                new_messages,
                new_encrypted_messages: Vec::new(),
                other_updates,
                chats: self.places(),
                users: people(),
                state,
            }
            .into()
        } else {
            t::DifferenceSlice {
                new_messages,
                new_encrypted_messages: Vec::new(),
                other_updates,
                chats: self.places(),
                users: people(),
                intermediate_state: state,
            }
            .into()
        }
    }

    fn channel_difference(&self, id: i64, pts: i32) -> tl::enums::updates::ChannelDifference {
        use tl::types::updates as t;
        let Some((new_messages, other_updates, to)) = self.since(id, pts) else {
            let messages = &self.messages[&channel_key(id)];
            let top = *messages.keys().next_back().unwrap();
            return t::ChannelDifferenceTooLong {
                r#final: true,
                timeout: None,
                dialog: dialog(&channel_key(id), top, Some(self.pts(id))).into(),
                messages: messages
                    .values()
                    .rev()
                    .take(NEWEST)
                    .cloned()
                    .map(Into::into)
                    .collect(),
                chats: self.places(),
                users: people(),
            }
            .into();
        };
        t::ChannelDifference {
            r#final: to == self.pts(id),
            pts: to,
            timeout: None,
            new_messages,
            other_updates,
            chats: self.places(),
            users: people(),
        }
        .into()
    }

    /// One chat a page, newest first.
    fn dialogs(&self, request: &f::messages::GetDialogs) -> tl::enums::messages::Dialogs {
        let mut tops: Vec<_> = self
            .messages
            .iter()
            .filter_map(|(conversation, messages)| Some((conversation, messages.values().last()?)))
            .collect();
        tops.sort_by_key(|(_, message)| -message.date);
        let count = tops.len() as i32;
        let page: Vec<_> = tops
            .into_iter()
            .filter(|(_, m)| request.offset_date == 0 || m.date < request.offset_date)
            .take(1)
            .collect();
        tl::types::messages::DialogsSlice {
            count,
            dialogs: page
                .iter()
                .map(|(conversation, message)| {
                    let sequence = sequence_of(conversation);
                    let pts = (sequence != 0).then(|| self.pts(sequence));
                    dialog(conversation, message.id, pts).into()
                })
                .collect(),
            messages: page.iter().map(|(_, m)| (*m).clone().into()).collect(),
            chats: self.places(),
            users: people(),
        }
        .into()
    }

    fn history(&self, request: &f::messages::GetHistory) -> tl::enums::messages::Messages {
        let conversation = input_key(&request.peer);
        let messages = self
            .messages
            .get(&conversation)
            .into_iter()
            .flat_map(|messages| messages.values().rev())
            .filter(|message| request.offset_id == 0 || message.id < request.offset_id)
            .take(request.limit as usize)
            .cloned()
            .map(Into::into)
            .collect();
        tl::types::messages::Messages {
            messages,
            topics: Vec::new(),
            chats: self.places(),
            users: people(),
        }
        .into()
    }

    fn take_piece(&mut self, id: i64, part: i32, bytes: Vec<u8>) -> Vec<u8> {
        self.pieces.entry(id).or_default().insert(part, bytes);
        true.to_bytes()
    }

    fn forward(
        &mut self,
        request: &f::messages::ForwardMessages,
    ) -> Result<tl::enums::Updates, InvocationError> {
        let original = &self.messages[&input_key(&request.from_peer)][&request.id[0]];
        if original.noforwards {
            return Err(rpc_error(400, "CHAT_FORWARDS_RESTRICTED"));
        }
        let original = original.clone();
        let mut header: tl::types::MessageFwdHeader = bare(&[no_flags(), 90.to_bytes()]);
        header.from_id = original.from_id.or(Some(original.peer_id));
        self.forwarding = Some(header.into());
        self.attach = original.media;
        let sent = self.take_send(&request.to_peer, &original.message, request.random_id[0]);
        (self.attach, self.forwarding) = (None, None);
        sent
    }

    fn take_file(&mut self, request: f::messages::SendMedia) {
        use tl::enums::InputMedia as Media;
        let (file, mime, attributes) = match request.media {
            Media::UploadedPhoto(media) => (media.file, "image/jpeg".into(), Vec::new()),
            Media::UploadedDocument(media) => (media.file, media.mime_type, media.attributes),
            other => panic!("no such media: {other:?}"),
        };
        let (id, parts) = match file {
            tl::enums::InputFile::File(file) => (file.id, file.parts),
            tl::enums::InputFile::Big(file) => (file.id, file.parts),
            other => panic!("no such file: {other:?}"),
        };
        let pieces = &self.pieces[&id];
        assert!(pieces.keys().copied().eq(0..parts));
        let bytes = pieces.values().flatten().copied().collect::<Vec<_>>();
        let mut attach = document(id, 2, "", &mime, bytes.len());
        if let tl::enums::MessageMedia::Document(media) = &mut attach
            && let Some(tl::enums::Document::Document(document)) = &mut media.document
        {
            document.attributes = attributes;
        }
        self.attach = Some(attach);
        self.files.insert(id, bytes);
    }

    fn get_file(&self, request: &f::upload::GetFile) -> Result<Vec<u8>, InvocationError> {
        let tl::enums::InputFileLocation::InputDocumentFileLocation(at) = &request.location else {
            panic!("not a document");
        };
        assert_eq!(at.access_hash, at.id.wrapping_mul(1000));
        let file = &self.files[&at.id];
        let start = file.len().min(request.offset as usize);
        let end = file.len().min(start + request.limit as usize);
        Ok(tl::enums::upload::File::from(tl::types::upload::File {
            r#type: tl::enums::storage::FileType::FileUnknown,
            mtime: 0,
            bytes: file[start..end].to_vec(),
        })
        .to_bytes())
    }

    fn some_messages(&self, ids: &[tl::enums::InputMessage]) -> Vec<u8> {
        let wanted = |id: i32| {
            ids.iter()
                .any(|input| matches!(input, tl::enums::InputMessage::Id(input) if input.id == id))
        };
        let messages = self
            .messages
            .values()
            .flat_map(|messages| messages.values());
        tl::enums::messages::Messages::from(tl::types::messages::Messages {
            messages: messages
                .filter(|message| wanted(message.id))
                .cloned()
                .map(Into::into)
                .collect(),
            topics: Vec::new(),
            chats: self.places(),
            users: people(),
        })
        .to_bytes()
    }

    fn take_send(
        &mut self,
        peer: &tl::enums::InputPeer,
        text: &str,
        random_id: i64,
    ) -> Result<tl::enums::Updates, InvocationError> {
        let lost = || InvocationError::Io(std::io::ErrorKind::ConnectionReset.into());
        let fault = self.fault.take();
        match fault {
            Some(SendFault::Refused) => return Err(rpc_error(403, "CHAT_WRITE_FORBIDDEN")),
            Some(SendFault::LostSend) => return Err(lost()),
            _ => {}
        }
        if self.random_ids.contains_key(&random_id) {
            return Err(rpc_error(500, "RANDOM_ID_DUPLICATE"));
        }
        let conversation = input_key(peer);
        let (id, updates) = self.post(&conversation, ME, text, Some(random_id));
        self.random_ids.insert(random_id, id);
        match fault {
            Some(SendFault::LostAnswer) => Err(lost()),
            _ => Ok(updates),
        }
    }
}

/// The conversation addressed, if by the right access hash.
fn input_key(peer: &tl::enums::InputPeer) -> String {
    match peer {
        tl::enums::InputPeer::User(p) => {
            assert_eq!(p.access_hash, p.user_id * 1000);
            format!("u{}", p.user_id)
        }
        tl::enums::InputPeer::Chat(p) => format!("g{}", p.chat_id),
        tl::enums::InputPeer::Channel(p) => {
            assert_eq!(p.access_hash, p.channel_id * 1000);
            channel_key(p.channel_id)
        }
        other => panic!("no such peer: {other:?}"),
    }
}

impl Server {
    /// `kind` is what sort of conversation the tests' rooms are.
    pub fn new(kind: &'static str) -> Arc<Self> {
        Arc::new(Self {
            kind,
            state: Mutex::default(),
        })
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn connect(self: &Arc<Self>, store: &Arc<ChatStore>, queue: usize) -> TelegramAdapter {
        let (sender, updates) = mpsc::channel(queue);
        self.state().live = Some(sender);
        let credentials = ApiCredentials {
            id: 1,
            hash: "hash".into(),
            test_servers: false,
        };
        let rpc = Arc::new(Connection(self.clone()));
        TelegramAdapter::with_rpc(store.clone(), credentials, rpc, updates, None).unwrap()
    }

    /// Answer the next `R` with this.
    pub fn answer<R: Identifiable>(&self, answer: Result<Vec<u8>, InvocationError>) {
        self.state().answers.push_back((R::CONSTRUCTOR_ID, answer));
    }

    pub fn requests<R: Identifiable + Deserializable>(&self) -> Vec<R> {
        self.state()
            .requests
            .iter()
            .filter(|(id, _)| *id == R::CONSTRUCTOR_ID)
            .map(|(_, body)| R::from_bytes(&body[4..]).unwrap())
            .collect()
    }

    /// The same account writes on another device.
    pub fn say_as_me(&self, conversation: &str, text: &str) -> i32 {
        self.state().post(conversation, ME, text, None).0
    }
}

pub struct Connection(Arc<Server>);

#[async_trait]
impl Rpc for Connection {
    async fn invoke(&self, body: Vec<u8>) -> Result<Vec<u8>, InvocationError> {
        let id = u32::from_bytes(&body).unwrap();
        let meanwhile = self.0.state().meanwhile.take_if(|(next, _)| *next == id);
        if let Some((_, happen)) = meanwhile {
            happen();
        }
        let mut state = self.0.state();
        state.requests.push((id, body.clone()));
        if state.answers.front().is_some_and(|(next, _)| *next == id) {
            return state.answers.pop_front().unwrap().1;
        }
        fn read<R: Deserializable>(body: &[u8]) -> R {
            R::from_bytes(&body[4..]).unwrap()
        }
        Ok(match id {
            f::updates::GetState::CONSTRUCTOR_ID => {
                tl::enums::updates::State::from(tl::types::updates::State {
                    pts: state.pts(0),
                    qts: 1,
                    date: state.clock.max(1),
                    seq: 0,
                    unread_count: 0,
                })
                .to_bytes()
            }
            f::updates::GetDifference::CONSTRUCTOR_ID => {
                let request: f::updates::GetDifference = read(&body);
                state.difference(request.pts).to_bytes()
            }
            f::updates::GetChannelDifference::CONSTRUCTOR_ID => {
                let request: f::updates::GetChannelDifference = read(&body);
                let tl::enums::InputChannel::Channel(channel) = request.channel else {
                    panic!("no channel");
                };
                assert_eq!(channel.access_hash, channel.channel_id * 1000);
                state
                    .channel_difference(channel.channel_id, request.pts)
                    .to_bytes()
            }
            f::messages::GetDialogs::CONSTRUCTOR_ID => state.dialogs(&read(&body)).to_bytes(),
            f::messages::GetHistory::CONSTRUCTOR_ID => state.history(&read(&body)).to_bytes(),
            f::messages::SendMessage::CONSTRUCTOR_ID => {
                let request: f::messages::SendMessage = read(&body);
                state
                    .take_send(&request.peer, &request.message, request.random_id)?
                    .to_bytes()
            }
            f::messages::ForwardMessages::CONSTRUCTOR_ID => state.forward(&read(&body))?.to_bytes(),
            f::messages::SendMedia::CONSTRUCTOR_ID => {
                let request: f::messages::SendMedia = read(&body);
                let (peer, text) = (request.peer.clone(), request.message.clone());
                let random_id = request.random_id;
                state.take_file(request);
                let sent = state.take_send(&peer, &text, random_id);
                state.attach = None;
                sent?.to_bytes()
            }
            f::upload::SaveFilePart::CONSTRUCTOR_ID => {
                let request: f::upload::SaveFilePart = read(&body);
                state.take_piece(request.file_id, request.file_part, request.bytes)
            }
            f::upload::SaveBigFilePart::CONSTRUCTOR_ID => {
                let request: f::upload::SaveBigFilePart = read(&body);
                state.take_piece(request.file_id, request.file_part, request.bytes)
            }
            f::upload::GetFile::CONSTRUCTOR_ID => state.get_file(&read(&body))?,
            f::auth::ExportAuthorization::CONSTRUCTOR_ID => {
                state.exported += 1;
                tl::enums::auth::ExportedAuthorization::from(
                    tl::types::auth::ExportedAuthorization {
                        id: ME,
                        bytes: vec![state.exported],
                    },
                )
                .to_bytes()
            }
            f::messages::GetMessages::CONSTRUCTOR_ID => {
                let request: f::messages::GetMessages = read(&body);
                state.some_messages(&request.id)
            }
            f::channels::GetMessages::CONSTRUCTOR_ID => {
                let request: f::channels::GetMessages = read(&body);
                state.some_messages(&request.id)
            }
            _ => return Err(rpc_error(400, "METHOD_INVALID")),
        })
    }

    async fn invoke_in(&self, dc_id: i32, body: Vec<u8>) -> Result<Vec<u8>, InvocationError> {
        // Others may ask at the same time.
        tokio::task::yield_now().await;
        {
            let mut state = self.0.state();
            state.asked.push(dc_id);
            let id = u32::from_bytes(&body).unwrap();
            if id == f::auth::ImportAuthorization::CONSTRUCTOR_ID {
                let request = f::auth::ImportAuthorization::from_bytes(&body[4..]).unwrap();
                if state.exported > 0 && request.bytes != [state.exported] {
                    return Err(rpc_error(400, "AUTH_BYTES_INVALID"));
                }
                state.strangers.remove(&dc_id);
            } else if state.strangers.contains(&dc_id) {
                return Err(rpc_error(401, "AUTH_KEY_UNREGISTERED"));
            }
        }
        self.invoke(body).await
    }

    fn home(&self) -> Result<i32, InvocationError> {
        Ok(2)
    }

    async fn move_to(&self, dc_id: i32) -> Result<(), InvocationError> {
        self.0.state().moved_to = Some(dc_id);
        Ok(())
    }
}

impl TestService for Arc<Server> {
    fn sign_in(&self, store: &ChatStore) {
        set_self_id(store, ME).unwrap();
        let generation = store.begin_run().unwrap();
        // As if the first run had just begun, with nothing in the chat list.
        let state = self.state();
        if state.sequences.is_empty() {
            let batch = crate::chat::adapter::ChangeBatch::default().checkpoint(
                serde_json::json!({
                    "chats_version": CHATS_VERSION,
                    "pts": 1, "qts": 1, "date": 1, "seq": 0, "channels": {"100": 1, "101": 1},
                })
                .to_string(),
            );
            store.commit(generation, batch).unwrap();
            let peers = super::session::Peers::load(store).unwrap();
            let hashes: Vec<_> = ["u5", "u6", "c100", "c101"]
                .iter()
                .filter_map(|key| peers.learn(key, key[1..].parse::<i64>().unwrap() * 1000))
                .collect();
            store.write_private(&hashes).unwrap();
        }
    }

    fn adapter(&self, store: &Arc<ChatStore>) -> Arc<dyn ChatAdapter> {
        Arc::new(self.connect(store, 1000))
    }

    fn conversation(&self, name: &'static str) -> &'static str {
        match (self.kind, name) {
            ("u", "room") => "u5",
            ("u", _) => "u6",
            ("g", "room") => "g100",
            ("g", _) => "g101",
            (_, "room") => "c100",
            _ => "c101",
        }
    }

    fn say(&self, conversation: &str, text: &str) -> RemoteRef {
        let id = self.state().post(conversation, GRACE, text, None).0;
        message_ref(conversation, id)
    }

    fn edit(&self, target: &RemoteRef, text: &str) {
        let mut state = self.state();
        state.clock += 1;
        let now = state.clock;
        let (conversation, id) = find(&state, target);
        let message = state
            .messages
            .get_mut(&conversation)
            .unwrap()
            .get_mut(&id)
            .unwrap();
        message.message = text.into();
        message.edit_date = Some(now);
        let sequence = sequence_of(&conversation);
        state.happen(sequence, Event::Edited(conversation, id), None);
    }

    fn delete(&self, target: &RemoteRef) {
        let mut state = self.state();
        let (conversation, id) = find(&state, target);
        state.messages.get_mut(&conversation).unwrap().remove(&id);
        state.happen(sequence_of(&conversation), Event::Deleted(id), None);
    }

    fn forget_updates(&self) {
        for sequence in self.state().sequences.values_mut() {
            sequence.forgotten = sequence.events.len();
        }
    }

    fn fail_next_send(&self, fault: SendFault) {
        self.state().fault = Some(fault);
    }

    fn contents(&self) -> Contents {
        self.state()
            .messages
            .iter()
            .map(|(conversation, messages)| {
                let messages = messages
                    .values()
                    .map(|message| (message.id.into(), message.message.clone()))
                    .collect();
                (conversation.clone(), messages)
            })
            .collect()
    }
}

fn find(state: &State, target: &RemoteRef) -> (String, i32) {
    let id = target.id.parse().unwrap();
    let conversation = state
        .messages
        .iter()
        .find(|(conversation, messages)| {
            message_ref(conversation, id) == *target && messages.contains_key(&id)
        })
        .map(|(conversation, messages)| {
            debug_assert_eq!(peer_key(&messages[&id].peer_id), *conversation);
            conversation.clone()
        });
    (conversation.unwrap(), id)
}
