//! Getting files from Telegram and handing it new ones, a piece at a time.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use grammers_mtsender::InvocationError;
use grammers_tl_types as tl;
use rand::RngCore;
use serde::Deserialize;
use std::io::Write;
use std::path::Path;

use super::TelegramAdapter;
use super::convert::{channel_key, chat_picture, content, user_picture};
use super::rpc::{Rpc, fetch};
use super::send::message_id;
use super::sign_in::other_server;
use crate::chat::adapter::Picture;
use crate::chat::model::{LinkPreview, Media, MediaKind, RemoteRef};
use crate::chat::photo::Cleaned;
use crate::chat::text::links;

/// As much as Telegram takes in one piece, and gives without conditions.
const PIECE: usize = 512 * 1024;
/// Files above this are handed over in another way.
const SMALL: u64 = 10 * 1024 * 1024;
/// Telegram takes this many pieces of a file.
const PIECES: u64 = 4000;
/// How much to take of a file Telegram doesn't tell the size of: some photos.
const LARGEST_UNKNOWN: i64 = 50 * 1024 * 1024;
/// The largest photo it takes as one.
const LARGEST_PHOTO: i64 = 10 * 1024 * 1024;

/// What `convert` noted of a file.
#[derive(Deserialize)]
struct Source {
    kind: String,
    id: i64,
    access_hash: i64,
    dc: i32,
    size: String,
}

/// One of Telegram's servers, which need not be the account's.
struct At<'a> {
    rpc: &'a dyn Rpc,
    dc_id: i32,
}

#[async_trait]
impl Rpc for At<'_> {
    async fn invoke(&self, body: Vec<u8>) -> Result<Vec<u8>, InvocationError> {
        self.rpc.invoke_in(self.dc_id, body).await
    }

    async fn invoke_in(&self, dc_id: i32, body: Vec<u8>) -> Result<Vec<u8>, InvocationError> {
        self.rpc.invoke_in(dc_id, body).await
    }

    async fn move_to(&self, dc_id: i32) -> Result<(), InvocationError> {
        self.rpc.move_to(dc_id).await
    }

    fn home(&self) -> Result<i32, InvocationError> {
        self.rpc.home()
    }
}

/// Whether Telegram understood and won't.
fn is_refusal(err: &anyhow::Error) -> bool {
    let err = err.downcast_ref::<InvocationError>();
    err.is_some_and(
        |err| matches!(err, InvocationError::Rpc(rpc) if matches!(rpc.code, 400 | 403 | 406)),
    )
}

/// Whether Telegram can take it at all.
pub(super) fn check_size(media: &Media) -> Result<()> {
    if media.size as u64 > PIECES * PIECE as u64 {
        bail!("Telegram takes files of up to 2 GB.");
    }
    if media.size == 0 {
        bail!("The file is empty.");
    }
    Ok(())
}

/// How a file goes out: as a photo, which Telegram makes smaller, or as it is.
pub(super) fn input_media(
    media: &Media,
    file: tl::enums::InputFile,
    as_photo: bool,
) -> tl::enums::InputMedia {
    if as_photo {
        return tl::types::InputMediaUploadedPhoto {
            spoiler: false,
            live_photo: false,
            file,
            stickers: None,
            ttl_seconds: None,
            video: None,
        }
        .into();
    }
    let attribute = match media.kind {
        MediaKind::Voice => tl::types::DocumentAttributeAudio {
            voice: true,
            duration: ((media.duration_ms + 500) / 1000) as i32,
            title: None,
            performer: None,
            waveform: None,
        }
        .into(),
        _ => tl::types::DocumentAttributeFilename {
            file_name: media.name.clone(),
        }
        .into(),
    };
    tl::types::InputMediaUploadedDocument {
        nosound_video: false,
        force_file: false,
        spoiler: false,
        file,
        thumb: None,
        mime_type: media.mime.clone(),
        attributes: vec![attribute],
        stickers: None,
        video_cover: None,
        video_timestamp: None,
        ttl_seconds: None,
    }
    .into()
}

pub(super) fn is_photo(media: &Media) -> bool {
    media.kind == MediaKind::Photo && media.size <= LARGEST_PHOTO
}

impl TelegramAdapter {
    pub(super) async fn download_file(
        &self,
        conversation: &str,
        target: &RemoteRef,
        media: &Media,
        to: &Path,
    ) -> Result<()> {
        let source: Source = serde_json::from_str(&media.source).context("read where a file is")?;
        let mut file = std::fs::File::create(to)?;
        let mut location = self.locate(conversation, target, &source).await?;
        let home = self.rpc.home()?;
        let mut dc_id = if source.dc == 0 { home } else { source.dc };
        let (mut introduced, mut located_again, mut moved) = (false, false, false);
        let mut offset = 0;
        let most = match media.size {
            0 => LARGEST_UNKNOWN,
            size => size + PIECE as i64,
        };
        loop {
            let request = tl::functions::upload::GetFile {
                precise: false,
                cdn_supported: false,
                location: location.clone(),
                offset,
                limit: PIECE as i32,
            };
            let server = At {
                rpc: &*self.rpc,
                dc_id,
            };
            let times = self.times_introduced(dc_id).await;
            let piece = match fetch(&server, &request).await {
                Ok(tl::enums::upload::File::File(piece)) => piece.bytes,
                Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                    bail!("Telegram keeps the file where Meron can't get it")
                }
                // Other servers don't know the account until its own vouches
                // for it.
                Err(err) if err.is("AUTH_KEY_UNREGISTERED") && dc_id != home && !introduced => {
                    self.introduce(&server, times).await?;
                    introduced = true;
                    continue;
                }
                Err(err) if err.is("FILE_REFERENCE_*") && !located_again => {
                    location = self.locate(conversation, target, &source).await?;
                    located_again = true;
                    continue;
                }
                Err(err) => match other_server(&err) {
                    Some(other) if !moved => {
                        dc_id = other;
                        moved = true;
                        introduced = false;
                        continue;
                    }
                    _ => return Err(err.into()),
                },
            };
            file.write_all(&piece)?;
            offset += piece.len() as i64;
            if offset > most || source.kind == "document" && offset > media.size {
                bail!("The file is larger than it should be");
            }
            if piece.len() < PIECE || media.size > 0 && offset >= media.size {
                break;
            }
        }
        if source.kind == "document" && offset < media.size {
            bail!("the file ended after {offset} of {} bytes", media.size);
        }
        Ok(())
    }

    /// The account's own picture, in the small size.
    pub(super) async fn own_picture(&self, known: &str) -> Result<Picture> {
        let me = tl::enums::InputUser::UserSelf;
        let source = self.user_picture(me).await?;
        let photo_id = source.split('.').next().unwrap_or_default();
        if source.is_empty() {
            return Ok(Picture::Without);
        }
        if photo_id == known {
            return Ok(Picture::Same);
        }
        let peer = tl::enums::InputPeer::PeerSelf;
        Ok(Picture::New {
            id: photo_id.into(),
            image: self.fetch_picture(peer, &source).await?,
        })
    }

    /// That of a person, group or channel.
    pub(super) async fn picture_of_peer(
        &self,
        name: &str,
        source: Option<&str>,
        known: &str,
    ) -> Result<Picture> {
        let peer = self.address(name)?;
        if let Some(source) = source {
            match self.fetch_picture(peer.clone(), source).await {
                Ok(image) => {
                    let id = source.into();
                    return Ok(Picture::New { id, image });
                }
                // It is another one by now.
                Err(err) if is_refusal(&err) => {}
                Err(err) => return Err(err),
            }
        }
        match self.current_picture(name, peer, known).await {
            // Asking again won't help, as with a channel that was closed to
            // this account. What is here stays.
            Err(err) if is_refusal(&err) => Ok(Picture::Same),
            found => found,
        }
    }

    async fn current_picture(
        &self,
        name: &str,
        peer: tl::enums::InputPeer,
        known: &str,
    ) -> Result<Picture> {
        let source = self.ask_picture(name, &peer).await?;
        if source.is_empty() {
            return Ok(Picture::Without);
        }
        if source == known {
            return Ok(Picture::Same);
        }
        let image = self.fetch_picture(peer, &source).await?;
        Ok(Picture::New { id: source, image })
    }

    /// How to ask for somebody. Those only met in a group are known by what
    /// they wrote there.
    fn address(&self, name: &str) -> Result<tl::enums::InputPeer> {
        if let Some(peer) = self.peers.input_peer(name) {
            return Ok(peer);
        }
        let user_id = name.strip_prefix('u').and_then(|id| id.parse().ok());
        let found = self.store.message_by(name)?;
        let from_message = user_id.zip(found).and_then(|(user_id, (chat, message))| {
            Some(tl::types::InputPeerUserFromMessage {
                peer: self.peers.input_peer(&chat)?,
                msg_id: message.parse().ok()?,
                user_id,
            })
        });
        Ok(from_message.context("they can't be addressed yet")?.into())
    }

    async fn ask_picture(&self, name: &str, peer: &tl::enums::InputPeer) -> Result<String> {
        use tl::enums::{Chat, InputPeer, messages::Chats};
        let chats = match peer {
            InputPeer::User(user) => {
                let user = tl::types::InputUser {
                    user_id: user.user_id,
                    access_hash: user.access_hash,
                };
                return self.user_picture(user.into()).await;
            }
            InputPeer::UserFromMessage(user) => {
                let user = tl::types::InputUserFromMessage {
                    peer: user.peer.clone(),
                    msg_id: user.msg_id,
                    user_id: user.user_id,
                };
                return self.user_picture(user.into()).await;
            }
            InputPeer::Channel(channel) => {
                let channel = self.peers.input_channel(channel.channel_id);
                let id = vec![channel.context("the channel can't be addressed yet")?];
                fetch(&*self.rpc, &tl::functions::channels::GetChannels { id }).await?
            }
            InputPeer::Chat(chat) => {
                let id = vec![chat.chat_id];
                fetch(&*self.rpc, &tl::functions::messages::GetChats { id }).await?
            }
            _ => bail!("nobody with a picture"),
        };
        let chats = match chats {
            Chats::Chats(chats) => chats.chats,
            Chats::Slice(chats) => chats.chats,
        };
        let picture = chats.iter().find_map(|chat| match chat {
            Chat::Chat(chat) if name == format!("g{}", chat.id) => Some(chat_picture(&chat.photo)),
            Chat::Channel(chat) if name == channel_key(chat.id) => Some(chat_picture(&chat.photo)),
            _ => None,
        });
        // One that is closed to us shows none.
        Ok(picture.unwrap_or_default())
    }

    async fn user_picture(&self, user: tl::enums::InputUser) -> Result<String> {
        let request = tl::functions::users::GetUsers { id: vec![user] };
        match fetch(&*self.rpc, &request).await?.first() {
            Some(tl::enums::User::User(user)) => Ok(user_picture(user.photo.as_ref())),
            _ => bail!("Telegram didn't say who this is"),
        }
    }

    /// In the small size.
    async fn fetch_picture(&self, peer: tl::enums::InputPeer, source: &str) -> Result<Vec<u8>> {
        let source = source.split_once('.');
        let source = source.and_then(|(id, dc)| Some((id.parse().ok()?, dc.parse().ok()?)));
        let (photo_id, dc_id) = source.context("read where a picture is")?;
        let request = tl::functions::upload::GetFile {
            precise: false,
            cdn_supported: false,
            location: tl::types::InputPeerPhotoFileLocation {
                big: false,
                peer,
                photo_id,
            }
            .into(),
            offset: 0,
            limit: PIECE as i32,
        };
        let home = self.rpc.home()?;
        let mut server = At {
            rpc: &*self.rpc,
            dc_id,
        };
        let (mut introduced, mut moved) = (false, false);
        loop {
            let times = self.times_introduced(server.dc_id).await;
            match fetch(&server, &request).await {
                Ok(tl::enums::upload::File::File(file)) => return Ok(file.bytes),
                Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                    bail!("Telegram keeps the picture where Meron can't get it")
                }
                Err(err)
                    if err.is("AUTH_KEY_UNREGISTERED") && server.dc_id != home && !introduced =>
                {
                    self.introduce(&server, times).await?;
                    introduced = true;
                }
                Err(err) => match other_server(&err) {
                    Some(other) if !moved => {
                        server.dc_id = other;
                        moved = true;
                        introduced = false;
                    }
                    _ => return Err(err.into()),
                },
            }
        }
    }

    /// What the message says its link leads to, which Telegram may have found
    /// out after sending it.
    pub(super) async fn find_preview(
        &self,
        conversation: &str,
        target: &RemoteRef,
    ) -> Result<Option<LinkPreview>> {
        let message = match self.fetch_message(conversation, target).await {
            Ok(Some(message)) => message,
            Ok(None) => return Ok(None),
            // As when the channel was closed to this account.
            Err(err) if is_refusal(&err) => return Ok(None),
            Err(err) => return Err(err),
        };
        let entities = message.entities.unwrap_or_default();
        let now = content(message.message, entities, message.media);
        let here = self.store.find_message(target)?;
        if here.is_some_and(|here| links(&here.content) != links(&now)) {
            bail!("the message was edited, which isn't here yet");
        }
        let preview = now.preview;
        if preview.as_ref().is_some_and(|preview| preview.pending) {
            bail!("Telegram is still reading the page");
        }
        Ok(preview)
    }

    async fn times_introduced(&self, dc_id: i32) -> u64 {
        let introduced = self.introduced.lock().await;
        introduced.get(&dc_id).copied().unwrap_or_default()
    }

    /// Have the account's server vouch for it, unless that was done since it was
    /// `times`. One at a time: only the last authorization given out is good.
    async fn introduce(&self, server: &At<'_>, times: u64) -> Result<()> {
        let mut introduced = self.introduced.lock().await;
        let done = introduced.entry(server.dc_id).or_default();
        if *done != times {
            return Ok(());
        }
        let request = tl::functions::auth::ExportAuthorization {
            dc_id: server.dc_id,
        };
        let exported = fetch(&*self.rpc, &request).await?;
        let tl::enums::auth::ExportedAuthorization::Authorization(exported) = exported;
        let request = tl::functions::auth::ImportAuthorization {
            id: exported.id,
            bytes: exported.bytes,
        };
        fetch(server, &request).await?;
        *done += 1;
        Ok(())
    }

    /// A message as it is now, unless it is gone.
    async fn fetch_message(
        &self,
        conversation: &str,
        target: &RemoteRef,
    ) -> Result<Option<tl::types::Message>> {
        use tl::enums::{Message, messages::Messages};
        let wanted = message_id(target)?;
        let id = vec![tl::types::InputMessageId { id: wanted }.into()];
        let peer = self.peers.input_peer(conversation);
        let answer = match peer.context("the conversation can't be addressed yet")? {
            tl::enums::InputPeer::Channel(peer) => {
                let channel = self.peers.input_channel(peer.channel_id);
                let channel = channel.context("the channel can't be addressed yet")?;
                fetch(
                    &*self.rpc,
                    &tl::functions::channels::GetMessages { channel, id },
                )
                .await?
            }
            _ => fetch(&*self.rpc, &tl::functions::messages::GetMessages { id }).await?,
        };
        let messages = match answer {
            Messages::Messages(m) => m.messages,
            Messages::Slice(m) => m.messages,
            Messages::ChannelMessages(m) => m.messages,
            Messages::NotModified(_) => Vec::new(),
        };
        Ok(messages.into_iter().find_map(|message| match message {
            Message::Message(message) if message.id == wanted => Some(message),
            _ => None,
        }))
    }

    /// Where a message's file is. That is good for some hours, so it is asked
    /// for each time.
    async fn locate(
        &self,
        conversation: &str,
        target: &RemoteRef,
        source: &Source,
    ) -> Result<tl::enums::InputFileLocation> {
        use tl::enums::{Document, MessageMedia, Photo, WebPage};
        let message = self.fetch_message(conversation, target).await?;
        let of_photo = |photo: Option<Photo>| match photo? {
            Photo::Photo(photo) if photo.id == source.id => Some(photo.file_reference),
            _ => None,
        };
        let reference = message.and_then(|message| match message.media? {
            MessageMedia::Photo(media) => of_photo(media.photo),
            MessageMedia::Document(media) => match media.document? {
                Document::Document(file) if file.id == source.id => Some(file.file_reference),
                _ => None,
            },
            MessageMedia::WebPage(media) => match media.webpage {
                WebPage::Page(page) => of_photo(page.photo),
                _ => None,
            },
            _ => None,
        });
        let file_reference = reference.context("The file is no longer in the message")?;
        Ok(match &*source.kind {
            "photo" => tl::types::InputPhotoFileLocation {
                id: source.id,
                access_hash: source.access_hash,
                file_reference,
                thumb_size: source.size.clone(),
            }
            .into(),
            _ => tl::types::InputDocumentFileLocation {
                id: source.id,
                access_hash: source.access_hash,
                file_reference,
                thumb_size: String::new(),
            }
            .into(),
        })
    }

    /// Hand Telegram a file, to be sent afterwards.
    pub(super) async fn upload_file(
        &self,
        mut file: Cleaned,
        name: &str,
    ) -> Result<tl::enums::InputFile> {
        let size = file.len();
        let parts = size.div_ceil(PIECE as u64) as i32;
        let id = rand::rngs::OsRng.next_u64() as i64;
        for part in 0..parts {
            let bytes = file.piece(part as u64 * PIECE as u64, PIECE)?;
            let taken = if size > SMALL {
                let request = tl::functions::upload::SaveBigFilePart {
                    file_id: id,
                    file_part: part,
                    file_total_parts: parts,
                    bytes,
                };
                fetch(&*self.rpc, &request).await?
            } else {
                let request = tl::functions::upload::SaveFilePart {
                    file_id: id,
                    file_part: part,
                    bytes,
                };
                fetch(&*self.rpc, &request).await?
            };
            if !taken {
                bail!("Telegram didn't take a piece of the file");
            }
        }
        let name = name.to_string();
        Ok(if size > SMALL {
            tl::types::InputFileBig { id, parts, name }.into()
        } else {
            tl::types::InputFile {
                id,
                parts,
                name,
                md5_checksum: String::new(),
            }
            .into()
        })
    }
}
