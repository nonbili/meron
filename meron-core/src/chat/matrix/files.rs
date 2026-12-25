//! Attachments, pictures, and what links lead to.

use anyhow::{Context, Result, bail};
use matrix_sdk_crypto::{AttachmentDecryptor, AttachmentEncryptor, MediaEncryptionInfo};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Shared;
use super::convert::{Source, link_preview, picture_url};
use super::http::{Client, escaped, path, refused};
use super::room::{DIRECT, LISTS, ROOM, Room, UPLOADED, load, write};
use crate::chat::adapter::{Outcome, Picture, Prepared};
use crate::chat::model::{Command, LinkPreview, Media};
use crate::chat::photo::Cleaned;

/// What a sender says of a file's size may be wrong; within this it is let go.
const LARGEST_WRONG: u64 = 512 << 20;
const PIECE: usize = 1 << 20;
const PICTURE_SIZE: u32 = 128;

/// How long a file may take: longer if it is large, down to 32 KB/s.
fn patience(size: u64) -> Duration {
    Duration::from_secs(120 + size / (32 << 10))
}

/// Removes a file when it is no longer needed.
struct Scrap(PathBuf);

impl Drop for Scrap {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work).await?
}

/// Fetch what `mxc://server/id` names, or a small picture of it.
async fn fetch(
    client: &Client,
    url: &str,
    small: bool,
    to: &Path,
    most: u64,
    patience: Duration,
) -> Result<()> {
    let place = url.strip_prefix("mxc://");
    let place = place.and_then(|place| place.split_once('/'));
    let (server, id) = place.context("the file has no address")?;
    let (kind, query) = match small {
        true => {
            let size = PICTURE_SIZE;
            let query = format!("?width={size}&height={size}&method=crop");
            ("thumbnail", query)
        }
        false => ("download", String::new()),
    };
    let place = format!("{kind}/{}/{}{query}", escaped(server), escaped(id));
    let new = format!("/_matrix/client/v1/media/{place}");
    match client.fetch(&new, to, most, patience).await {
        // Servers from before files needed a session.
        Err(err)
            if refused(&err)
                .is_some_and(|refused| refused.is_missing() && refused.code != "M_NOT_FOUND") =>
        {
            let old = format!("/_matrix/media/v3/{place}");
            client.fetch(&old, to, most, patience).await
        }
        answer => answer,
    }
}

/// Empty for someone without one, or whom the server doesn't tell about.
async fn profile_picture(client: &Client, user: &str) -> Result<String> {
    let from = path(&["profile", user, "avatar_url"]);
    match client.get(&from).await {
        Ok(answer) => Ok(picture_url(&answer["avatar_url"])),
        Err(err) if refused(&err).is_some_and(|refused| refused.is_final()) => Ok(String::new()),
        Err(err) => Err(err),
    }
}

impl Shared {
    pub(super) async fn download_file(&self, media: &Media, to: &Path) -> Result<()> {
        let (_, client) = self.client()?;
        let source: Source = serde_json::from_str(&media.source).context("read where a file is")?;
        let size = media.size.max(0) as u64;
        let most = source.most.unwrap_or(size.max(LARGEST_WRONG));
        let Some(file) = source.file else {
            return fetch(&client, &source.url, false, to, most, patience(size)).await;
        };
        let locked = Scrap(self.store.new_download()?);
        fetch(&client, &source.url, false, &locked.0, most, patience(size)).await?;
        let to = to.to_path_buf();
        off_thread(move || {
            let info: MediaEncryptionInfo = serde_json::from_value(file)?;
            let mut locked = File::open(&locked.0)?;
            let mut opened = AttachmentDecryptor::new(&mut locked, info)?;
            // Fails at the end if it isn't what was sent.
            std::io::copy(&mut opened, &mut File::create(to)?)
                .context("The file isn't what was sent")?;
            Ok(())
        })
        .await
    }

    pub(super) async fn own_picture(&self, known: &str) -> Result<Picture> {
        let (session, _) = self.client()?;
        self.picture_of(&session.user, None, known).await
    }

    /// The picture of a person or room: at `source`, or wherever the server
    /// says.
    pub(super) async fn picture_of(
        &self,
        name: &str,
        source: Option<&str>,
        known: &str,
    ) -> Result<Picture> {
        let (session, client) = self.client()?;
        let url = match source {
            Some(url) => url.to_string(),
            None if name.starts_with('@') => profile_picture(&client, name).await?,
            None => self.room_picture(&session.user, &client, name).await?,
        };
        if url.is_empty() {
            return Ok(Picture::Without);
        }
        if url == known {
            return Ok(Picture::Same);
        }
        let file = Scrap(self.store.new_download()?);
        let most = 10 << 20;
        match fetch(&client, &url, true, &file.0, most, patience(0)).await {
            Ok(()) => {}
            // What it was set to isn't there, or is no picture.
            Err(err) if refused(&err).is_some_and(|refused| refused.is_final()) => {
                return Ok(Picture::New {
                    id: url,
                    image: Vec::new(),
                });
            }
            Err(err) => return Err(err),
        }
        Ok(Picture::New {
            id: url,
            image: std::fs::read(&file.0)?,
        })
    }

    /// That of the other person, for a chat with one that has none.
    async fn room_picture(&self, me: &str, client: &Client, id: &str) -> Result<String> {
        let from = path(&["rooms", id, "state", "m.room.avatar"]);
        let own = match client.get(&from).await {
            Ok(content) => picture_url(&content["url"]),
            // It has none, or isn't open to this account any more.
            Err(err) if refused(&err).is_some_and(|refused| refused.is_final()) => String::new(),
            Err(err) => return Err(err),
        };
        if !own.is_empty() {
            return Ok(own);
        }
        let direct: BTreeMap<String, String> =
            load(&self.store, LISTS, DIRECT)?.unwrap_or_default();
        let room = Room::load(&self.store, id)?;
        let Some(user) = room.other_person(me, direct.get(id)) else {
            return Ok(String::new());
        };
        match self.store.picture_source(user)?.0 {
            Some(url) => Ok(url),
            None => profile_picture(client, user).await,
        }
    }

    /// What the server finds behind a link. In an encrypted room it isn't to
    /// know what is written there.
    pub(super) async fn look_up_link(&self, room: &str, url: &str) -> Result<Option<LinkPreview>> {
        let room: Option<Room> = load(&self.store, ROOM, room)?;
        if room.is_none_or(|room| room.encryption.is_some()) {
            return Ok(None);
        }
        let (_, client) = self.client()?;
        let query = format!("preview_url?url={}", escaped(url));
        let mut answer = client
            .get(&format!("/_matrix/client/v1/media/{query}"))
            .await;
        if let Err(err) = &answer
            && refused(err).is_some_and(|refused| refused.code == "M_UNRECOGNIZED")
        {
            answer = client.get(&format!("/_matrix/media/v3/{query}")).await;
        }
        match answer {
            Ok(page) => Ok(Some(link_preview(url, &page))),
            Err(err) if refused(&err).is_some_and(|refused| refused.is_final()) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Put a message's file on the server. It stays there for every try to
    /// send the message.
    pub(super) async fn upload(
        &self,
        client: &Client,
        prepared: &Prepared,
        encrypted: bool,
    ) -> Result<std::result::Result<Option<Source>, Outcome>> {
        let Command::Send { content, .. } = &prepared.command else {
            return Ok(Ok(None));
        };
        let media = match &content.media[..] {
            [] => return Ok(Ok(None)),
            [media] => media,
            _ => bail!("Matrix has one file to a message"),
        };
        if let Some(source) = load::<Source>(&self.store, UPLOADED, &prepared.txn)?
            && source.file.is_some() == encrypted
        {
            return Ok(Ok(Some(source)));
        }
        let from = match self.store.outgoing_file(media) {
            Ok(from) => from,
            Err(err) => return Ok(Err(Outcome::Rejected(format!("{err:#}")))),
        };
        let copy = Scrap(self.store.new_download()?);
        let to = copy.0.clone();
        // As other apps do: a photo says where it was taken.
        let made = off_thread(move || {
            Ok(copy_file(&from, &to, encrypted).map_err(|err| format!("{err:#}")))
        })
        .await?;
        let (size, info) = match made {
            Ok(made) => made,
            Err(reason) => return Ok(Err(Outcome::Rejected(reason))),
        };
        // The server isn't to know what is in it.
        let (mime, query) = match encrypted {
            true => ("application/octet-stream", String::new()),
            false => (&*media.mime, format!("?filename={}", escaped(&media.name))),
        };
        let place = format!("/_matrix/media/v3/upload{query}");
        let answer = client
            .upload(&place, copy.0.clone(), mime, patience(size))
            .await;
        let answer = match answer {
            Err(err) if refused(&err).is_some_and(|refused| refused.status == 413) => {
                let reason = "The file is too large for this server.".into();
                return Ok(Err(Outcome::Rejected(reason)));
            }
            answer => answer?,
        };
        let url = answer["content_uri"].as_str();
        let url = url.context("the server didn't say where it put the file")?;
        let source = Source {
            url: url.into(),
            file: info.map(|mut file| {
                file["url"] = json!(url);
                file
            }),
            most: None,
        };
        let write = write(UPLOADED, &*prepared.txn, Some(&source))?;
        self.store.write_private(&[write])?;
        Ok(Ok(Some(source)))
    }
}

/// Reads a file piece by piece.
struct Pieces {
    file: Cleaned,
    at: u64,
}

impl Read for Pieces {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let most = into.len().min(PIECE);
        let piece = self.file.piece(self.at, most);
        let piece = piece.map_err(std::io::Error::other)?;
        into[..piece.len()].copy_from_slice(&piece);
        self.at += piece.len() as u64;
        Ok(piece.len())
    }
}

/// Copy a file without what it says besides its content, and encrypted if it
/// is to be. Returns its size and what opens it.
fn copy_file(from: &Path, to: &Path, encrypted: bool) -> Result<(u64, Option<Value>)> {
    let file = Cleaned::open(from)?;
    let size = file.len();
    let mut pieces = std::io::BufReader::with_capacity(PIECE, Pieces { file, at: 0 });
    let mut to = std::io::BufWriter::new(File::create(to)?);
    let info = if encrypted {
        let mut locked = AttachmentEncryptor::new(&mut pieces);
        std::io::copy(&mut locked, &mut to)?;
        Some(serde_json::to_value(locked.finish())?)
    } else {
        std::io::copy(&mut pieces, &mut to)?;
        None
    };
    to.flush()?;
    debug_assert_eq!(to.get_mut().seek(SeekFrom::End(0))?, size);
    Ok((size, info))
}
