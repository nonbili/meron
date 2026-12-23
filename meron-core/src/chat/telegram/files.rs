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
use super::rpc::{Rpc, fetch};
use super::send::message_id;
use super::sign_in::other_server;
use crate::chat::adapter::Picture;
use crate::chat::model::{Media, MediaKind, RemoteRef};
use crate::chat::photo::Cleaned;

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
    tl::types::InputMediaUploadedDocument {
        nosound_video: false,
        force_file: false,
        spoiler: false,
        file,
        thumb: None,
        mime_type: media.mime.clone(),
        attributes: vec![
            tl::types::DocumentAttributeFilename {
                file_name: media.name.clone(),
            }
            .into(),
        ],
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
            let piece = match fetch(&server, &request).await {
                Ok(tl::enums::upload::File::File(piece)) => piece.bytes,
                Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                    bail!("Telegram keeps the file where Meron can't get it")
                }
                // Other servers don't know the account until its own vouches
                // for it.
                Err(err) if err.is("AUTH_KEY_UNREGISTERED") && dc_id != home && !introduced => {
                    self.introduce(&server).await?;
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
        let request = tl::functions::users::GetUsers {
            id: vec![tl::enums::InputUser::UserSelf],
        };
        let me = fetch(&*self.rpc, &request).await?.into_iter().next();
        let Some(tl::enums::User::User(me)) = me else {
            bail!("Telegram didn't say who this is");
        };
        let Some(tl::enums::UserProfilePhoto::Photo(photo)) = me.photo else {
            return Ok(Picture::Without);
        };
        let id = photo.photo_id.to_string();
        if id == known {
            return Ok(Picture::Same);
        }
        let request = tl::functions::upload::GetFile {
            precise: false,
            cdn_supported: false,
            location: tl::types::InputPeerPhotoFileLocation {
                big: false,
                peer: tl::enums::InputPeer::PeerSelf,
                photo_id: photo.photo_id,
            }
            .into(),
            offset: 0,
            limit: PIECE as i32,
        };
        let home = self.rpc.home()?;
        let mut server = At {
            rpc: &*self.rpc,
            dc_id: photo.dc_id,
        };
        let (mut introduced, mut moved) = (false, false);
        loop {
            match fetch(&server, &request).await {
                Ok(tl::enums::upload::File::File(file)) => {
                    let image = file.bytes;
                    return Ok(Picture::New { id, image });
                }
                Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                    bail!("Telegram keeps the picture where Meron can't get it")
                }
                Err(err)
                    if err.is("AUTH_KEY_UNREGISTERED") && server.dc_id != home && !introduced =>
                {
                    self.introduce(&server).await?;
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

    async fn introduce(&self, server: &At<'_>) -> Result<()> {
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
        Ok(())
    }

    /// Where a message's file is. That is good for some hours, so it is asked
    /// for each time.
    async fn locate(
        &self,
        conversation: &str,
        target: &RemoteRef,
        source: &Source,
    ) -> Result<tl::enums::InputFileLocation> {
        use tl::enums::messages::Messages;
        use tl::enums::{Document, Message, MessageMedia, Photo};
        let id = vec![
            tl::types::InputMessageId {
                id: message_id(target)?,
            }
            .into(),
        ];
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
        let reference = messages.into_iter().find_map(|message| {
            let Message::Message(message) = message else {
                return None;
            };
            match message.media? {
                MessageMedia::Photo(media) => match media.photo? {
                    Photo::Photo(photo) if photo.id == source.id => Some(photo.file_reference),
                    _ => None,
                },
                MessageMedia::Document(media) => match media.document? {
                    Document::Document(file) if file.id == source.id => Some(file.file_reference),
                    _ => None,
                },
                _ => None,
            }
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
