//! Attachments. Signal keeps each file encrypted under a key of its own,
//! which travels in the message, and for some weeks only.

use anyhow::{Context, Result, bail};
use libsignal_service::attachment_cipher::decrypt_in_place;
use libsignal_service::prelude::ProtobufMessage;
use libsignal_service::proto::AttachmentPointer;
use libsignal_service::sender::AttachmentSpec;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Duration;

use super::Shared;
use super::account::{self, Account, UPLOADED};
use super::keys::{Identity, Keys, hex, unhex};
use super::network::UploadError;
use crate::chat::adapter::{Outcome, Prepared};
use crate::chat::model::{Command, Content, Media, MediaKind};
use crate::chat::photo::without_metadata;
use crate::chat::runtime::now_ms;
use crate::chat::store::PrivateWrite;

/// What Signal's own apps take.
const LARGEST: i64 = 100 * 1024 * 1024;
/// A transfer slower than this many bytes a second has stalled.
const SLOWEST: u64 = 10_000;
/// What encrypting adds: a start, up to a block of filling, and a check.
const OVERHEAD: u64 = 64;
/// How long to rely on a file that was uploaded for a message still on its way.
/// Signal keeps them for some weeks, and it must last after that too.
const FRESH: i64 = 7 * 24 * 60 * 60 * 1000;

pub(super) fn source(pointer: &AttachmentPointer) -> String {
    hex(&pointer.encode_to_vec())
}

fn pointer(media: &Media) -> Option<AttachmentPointer> {
    AttachmentPointer::decode(&*unhex(&media.source)?).ok()
}

/// The files of a message that Signal has.
pub(super) fn pointers(content: &Content) -> Vec<AttachmentPointer> {
    content.media.iter().filter_map(pointer).collect()
}

pub(super) fn check(media: &Media) -> Result<()> {
    if media.size > LARGEST {
        bail!("Signal takes files of up to 100 MB.");
    }
    if media.size == 0 {
        bail!("The file is empty.");
    }
    Ok(())
}

fn patience(bytes: u64) -> Duration {
    Duration::from_secs(60 + bytes / SLOWEST)
}

/// How much to read of a file, which is filled up to hide its size. Nobody
/// gets to fill the memory by leaving that out.
pub(super) fn most_of(pointer: &AttachmentPointer) -> Result<u64> {
    let size = u64::from(pointer.size());
    if size > LARGEST as u64 {
        bail!("The file is too large.");
    }
    Ok(size + size / 10 + 1024 + OVERHEAD)
}

fn decrypted(pointer: &AttachmentPointer, mut bytes: Vec<u8>) -> Result<Vec<u8>> {
    // It says what the sender uploaded, which the key alone doesn't.
    if Sha256::digest(&bytes).as_slice() != pointer.digest() {
        bail!("The file isn't the one that was sent");
    }
    let key = pointer.key().try_into().context("not a file's key")?;
    decrypt_in_place(key, &mut bytes).context("decrypt a file")?;
    let size = pointer.size() as usize;
    if bytes.len() < size {
        bail!("The file is shorter than it should be");
    }
    bytes.truncate(size);
    Ok(bytes)
}

impl Shared {
    pub(super) async fn download(&self, media: &Media, to: &Path) -> Result<()> {
        let pointer = pointer(media).context("read where a file is")?;
        let account = self.account()?;
        let fetch = self.network.fetch(&account, &pointer);
        let bytes = tokio::time::timeout(patience(most_of(&pointer)?), fetch)
            .await
            .context("Signal took too long to answer")??;
        std::fs::write(to, decrypted(&pointer, bytes)?)?;
        Ok(())
    }

    /// Hand over the files of a message before it goes out, which may take
    /// long, and note where they are for as many tries as that takes. An
    /// outcome means that it can't go out.
    pub(super) async fn upload(&self, prepared: &Prepared) -> Result<Option<Outcome>> {
        self.forget_uploaded()?;
        let Command::Send { content, .. } = &prepared.command else {
            return Ok(None);
        };
        // Without a connection sending says so.
        let Ok(link) = self.link() else {
            return Ok(None);
        };
        if content.media.is_empty() || self.uploaded(&prepared.txn)?.is_some() {
            return Ok(None);
        }
        let account: Account = self.account()?;
        let mut sources = Vec::new();
        for media in &content.media {
            let bytes = match self.store.outgoing_file(media) {
                Ok(path) => std::fs::read(path)?,
                Err(err) => return Ok(Some(Outcome::Rejected(format!("{err:#}")))),
            };
            // As Signal's own apps do.
            let bytes = match without_metadata(bytes) {
                Ok(bytes) => bytes,
                Err(err) => return Ok(Some(Outcome::Rejected(format!("{err:#}")))),
            };
            let pixels = |size: i32| u32::try_from(size).ok().filter(|size| *size > 0);
            let voice = media.kind == MediaKind::Voice;
            let spec = AttachmentSpec {
                content_type: media.mime.clone(),
                length: bytes.len(),
                // Voice messages have no name in Signal's own apps.
                file_name: (!voice).then(|| media.name.clone()),
                preview: None,
                voice_note: Some(voice),
                borderless: None,
                width: pixels(media.width),
                height: pixels(media.height),
                caption: None,
                blur_hash: None,
            };
            let keys = Keys::direct(self.store.clone(), Identity::Aci, Some(account.own_aci()?));
            let limit = patience(bytes.len() as u64);
            let upload = link.upload(keys, spec, bytes);
            let answer = tokio::time::timeout(limit, upload)
                .await
                .context("Signal took too long to take a file")?;
            match answer {
                Ok(pointer) => sources.push(source(&pointer)),
                Err(UploadError::TooLarge) => {
                    let reason = "The file is too large for Signal.".into();
                    return Ok(Some(Outcome::Rejected(reason)));
                }
                Err(UploadError::Failed(err)) => return Err(err),
            }
        }
        let write = account::write(UPLOADED, &prepared.txn, Some(&(now_ms(), &sources)))?;
        self.store.write_private(&[write])?;
        Ok(None)
    }

    fn uploaded(&self, txn: &str) -> Result<Option<Vec<String>>> {
        let known: Option<(i64, Vec<String>)> = account::load(&self.store, UPLOADED, txn)?;
        Ok(known
            .filter(|(at, _)| now_ms() - at < FRESH)
            .map(|(_, sources)| sources))
    }

    /// A message's content with its files where they were uploaded to. `None`
    /// while they aren't.
    pub(super) fn with_uploaded(&self, txn: &str, content: &Content) -> Result<Option<Content>> {
        let mut content = content.clone();
        if content.media.is_empty() {
            return Ok(Some(content));
        }
        let Some(sources) = self.uploaded(txn)? else {
            return Ok(None);
        };
        for (media, source) in content.media.iter_mut().zip(sources) {
            media.source = source;
        }
        Ok(Some(content))
    }

    /// Forget about the files of messages that are no longer on their way. The
    /// store does as one is settled. This is for one that was taken back while
    /// its file went up.
    pub(super) fn forget_uploaded(&self) -> Result<()> {
        let known = self.store.private_all(UPLOADED)?;
        if known.is_empty() {
            return Ok(());
        }
        let waiting = self.store.outbox()?;
        let known = known.into_iter();
        let done = known.filter(|(txn, _)| !waiting.iter().any(|entry| entry.txn == *txn));
        let writes: Vec<_> = done
            .map(|(txn, _)| PrivateWrite {
                space: UPLOADED.into(),
                key: txn,
                value: None,
            })
            .collect();
        self.store.write_private(&writes)
    }
}
