//! Files attached to messages. They are in a folder next to the database, each
//! named after the message it belongs to, which is how it goes when that does.

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::ChatStore;
use crate::chat::model::{Content, Media, MediaKind};
use crate::log::Level;

/// Starts the `source` of a file on its way out: the rest is its name here.
const LOCAL: &str = "local:";
/// Starts the name of a file that belongs to no message yet.
const NEW: &str = "new.";
/// The account's own picture: the name of its file, and after a space what the
/// service calls it.
const PICTURE: &str = "picture";

/// A file's extension: what tells windows and other apps its type. Letters and
/// digits only, as it goes into a URL.
fn extension(name: &str, mime: &str) -> String {
    let named = Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|extension| {
            (1..=16).contains(&extension.len())
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        });
    let by_type = || {
        match mime {
            "image/jpeg" => "jpg",
            "image/png" => "png",
            "image/webp" => "webp",
            "image/gif" => "gif",
            "video/mp4" => "mp4",
            "video/webm" => "webm",
            "video/quicktime" => "mov",
            "audio/ogg" => "ogg",
            "audio/mpeg" => "mp3",
            "audio/mp4" => "m4a",
            "audio/webm" => "webm",
            _ => "bin",
        }
        .to_string()
    };
    named.unwrap_or_else(by_type)
}

/// What a message's file is called here.
pub fn file_name(message: i64, media: &Media) -> String {
    if let Some(name) = media.source.strip_prefix(LOCAL) {
        return name.to_string();
    }
    let id = source_id(media);
    format!("{message}.{id}.{}", extension(&media.name, &media.mime))
}

/// What to call an attachment that came without a name.
pub fn name_of(media: &Media, kind: &str) -> String {
    match media.name.is_empty() {
        true => format!("{kind}.{}", extension("", &media.mime)),
        false => media.name.clone(),
    }
}

/// Tells an attachment from others without giving away how to get it.
pub fn source_id(media: &Media) -> String {
    let digest = Sha256::digest(media.source.as_bytes());
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The files that a message's new content has no use for.
pub(super) fn left_over(message: i64, old: &Content, new: &Content) -> Vec<String> {
    let kept: Vec<_> = new.files().map(|media| file_name(message, media)).collect();
    let old = old.files().map(|media| file_name(message, media));
    old.filter(|name| !kept.contains(name)).collect()
}

/// The files that a message's new content calls by another name: what was sent
/// from here needn't be fetched again.
pub(super) fn renamed(message: i64, old: &Content, new: &Content) -> Vec<(String, String)> {
    old.media
        .iter()
        .zip(&new.media)
        .filter(|(old, new)| old.source.starts_with(LOCAL) && old.source != new.source)
        .map(|(old, new)| (file_name(message, old), file_name(message, new)))
        .collect()
}

fn kind(mime: &str) -> MediaKind {
    match mime {
        "image/jpeg" | "image/png" | "image/webp" => MediaKind::Photo,
        "image/gif" => MediaKind::Animation,
        _ if mime.starts_with("video/") => MediaKind::Video,
        _ if mime.starts_with("audio/") => MediaKind::Audio,
        _ => MediaKind::File,
    }
}

/// The type of a picture, if windows can show it.
pub(super) fn image_extension(image: &[u8]) -> Option<&'static str> {
    match image {
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("webp"),
        _ => None,
    }
}

fn message_of(name: &str) -> Option<i64> {
    name.split('.').next()?.parse().ok()
}

impl ChatStore {
    pub(super) fn files_dir(&self) -> PathBuf {
        self.path().with_file_name("files")
    }

    fn file_names(&self) -> Vec<String> {
        let entries = std::fs::read_dir(self.files_dir()).into_iter().flatten();
        entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect()
    }

    pub(super) fn remove_file(&self, name: &str) {
        if let Err(err) = std::fs::remove_file(self.files_dir().join(name))
            && err.kind() != std::io::ErrorKind::NotFound
        {
            crate::mlog!(Level::Warn, "chat", "remove an attachment: {err:#}");
        }
    }

    /// Whether a message's file is here, and where.
    pub fn file(&self, message: i64, media: &Media) -> Option<PathBuf> {
        let path = self.files_dir().join(file_name(message, media));
        path.is_file().then_some(path)
    }

    /// The file to send for an attachment of a [`Command::Send`].
    ///
    /// [`Command::Send`]: crate::chat::model::Command::Send
    pub fn outgoing_file(&self, media: &Media) -> Result<PathBuf> {
        let name = media.source.strip_prefix(LOCAL);
        let path = self.files_dir().join(name.context("not a file from here")?);
        if !path.is_file() {
            bail!("The file is gone");
        }
        Ok(path)
    }

    /// Copy a file the user picked, to send it with [`ChatStore::enqueue`]. It
    /// may be gone from where it was by the time it goes out.
    pub fn import_file(&self, from: &Path, name: &str, mime: &str) -> Result<Media> {
        let local = format!(
            "{NEW}{}.{}",
            uuid::Uuid::new_v4().simple(),
            extension(name, mime)
        );
        std::fs::create_dir_all(self.files_dir())?;
        // Not `fs::copy`: it copies the permissions too, which a server's
        // sandbox refuses.
        let copy = || {
            let mut source = std::fs::File::open(from)?;
            let mut copied = std::fs::File::create(self.files_dir().join(&local))?;
            std::io::copy(&mut source, &mut copied)
        };
        let size = copy()
            .inspect_err(|_| self.remove_file(&local))
            .with_context(|| format!("Couldn't read {name}"))?;
        Ok(Media {
            kind: kind(mime),
            source: format!("{LOCAL}{local}"),
            name: name.into(),
            mime: mime.into(),
            size: size as i64,
            width: 0,
            height: 0,
            duration_ms: 0,
            spoiler: false,
        })
    }

    /// Give a new message the files it was made with.
    pub(super) fn claim_files(&self, message: i64, content: &mut Content) -> Result<()> {
        let forwarded = content.original().is_some();
        for media in &mut content.media {
            // The service has it, and here it can be fetched if need be.
            if forwarded && !media.source.starts_with(LOCAL) {
                continue;
            }
            let new = media.source.strip_prefix(LOCAL);
            let Some(rest) = new.and_then(|name| name.strip_prefix(NEW)) else {
                bail!("not a file from here");
            };
            let name = format!("{message}.{rest}");
            let dir = self.files_dir();
            std::fs::rename(dir.join(format!("{NEW}{rest}")), dir.join(&name))
                .context("The file is gone")?;
            media.source = format!("{LOCAL}{name}");
        }
        Ok(())
    }

    /// Where to put a file while it is fetched. Follow with
    /// [`ChatStore::keep_download`] or remove it.
    pub fn new_download(&self) -> Result<PathBuf> {
        std::fs::create_dir_all(self.files_dir())?;
        let name = format!("{NEW}{}", uuid::Uuid::new_v4().simple());
        Ok(self.files_dir().join(name))
    }

    /// Make a fetched file the message's, unless that was deleted or given
    /// another one meanwhile.
    pub fn keep_download(&self, message: i64, media: &Media, from: &Path) -> Result<()> {
        let name = file_name(message, media);
        std::fs::rename(from, self.files_dir().join(&name))?;
        if !self.is_named(message, &name)? {
            self.remove_file(&name);
            bail!("The file is no longer in the message");
        }
        Ok(())
    }

    pub(super) fn rename_files(&self, names: &[(String, String)]) {
        let dir = self.files_dir();
        for (from, to) in names {
            // It can be fetched again.
            if let Err(err) = std::fs::rename(dir.join(from), dir.join(to)) {
                crate::mlog!(Level::Warn, "chat", "rename an attachment: {err:#}");
            }
        }
    }

    /// Whether a message has a file of this name.
    fn is_named(&self, message: i64, name: &str) -> Result<bool> {
        let row = self.message(message)?;
        Ok(row.is_some_and(|row| {
            let mut files = row.content.files();
            files.any(|media| file_name(message, media) == name)
        }))
    }

    pub(super) fn remove_named(&self, names: &[String]) {
        for name in names {
            self.remove_file(name);
        }
    }

    /// Let go of files that were to go out with messages that couldn't be
    /// queued.
    pub fn drop_outgoing(&self, all: &[Media]) {
        for media in all {
            if let Some(name) = media.source.strip_prefix(LOCAL) {
                self.remove_file(name);
            }
        }
    }

    pub(super) fn remove_files(&self, messages: &[i64]) {
        for name in self.file_names() {
            if message_of(&name).is_some_and(|message| messages.contains(&message)) {
                self.remove_file(&name);
            }
        }
    }

    /// The account's own picture: the name of its file in the folder, and what
    /// the service calls it.
    fn known_picture(&self) -> Result<Option<(String, String)>> {
        let mut known = self.meta(PICTURE)?.unwrap_or_default();
        loop {
            let Some((name, id)) = known.split_once(' ') else {
                return Ok(None);
            };
            if self.files_dir().join(name).is_file() {
                return Ok(Some((name.into(), id.into())));
            }
            // Another one may just have taken its place.
            let now = self.meta(PICTURE)?.unwrap_or_default();
            if now == known {
                return Ok(None);
            }
            known = now;
        }
    }

    /// What the service calls the picture that is here, or empty.
    pub fn picture_id(&self) -> Result<String> {
        Ok(self.known_picture()?.map_or(String::new(), |(_, id)| id))
    }

    /// The name of the account's own picture in the folder.
    pub fn picture(&self) -> Result<Option<String>> {
        Ok(self.known_picture()?.map(|(name, _)| name))
    }

    /// Returns the name of its file, which begins with `kind`.
    pub(super) fn write_picture(&self, kind: &str, image: &[u8]) -> Result<String> {
        let extension = image_extension(image).context("not a picture Meron can show")?;
        let name = format!("{kind}.{}.{extension}", uuid::Uuid::new_v4().simple());
        std::fs::create_dir_all(self.files_dir())?;
        let mut file = std::fs::File::create(self.files_dir().join(&name))?;
        file.write_all(image)?;
        file.sync_all()?;
        Ok(name)
    }

    /// Replace the account's own picture, or remove it. Under a new name each
    /// time, as windows remember what they were shown.
    pub fn set_picture(&self, new: Option<(&str, &[u8])>) -> Result<()> {
        let old = self.picture()?;
        let known = match new {
            Some((id, image)) => {
                let name = self.write_picture("account", image)?;
                format!("{name} {id}")
            }
            None => String::new(),
        };
        // At once, so that a crash can't leave one picture with the other's id.
        self.set_meta(PICTURE, &known)?;
        if let Some(old) = old {
            self.remove_file(&old);
        }
        Ok(())
    }

    /// Remove what a crash left behind. Before anything is fetched or sent.
    pub fn sweep_files(&self) -> Result<()> {
        let mut pictures: HashSet<_> = self.picture_files()?.into_iter().collect();
        pictures.extend(self.picture()?);
        for name in self.file_names() {
            let known = match message_of(&name) {
                Some(message) => self.is_named(message, &name)?,
                None => pictures.contains(&name),
            };
            if !known {
                self.remove_file(&name);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::extension;

    #[test]
    fn names_a_voice_message_without_a_name_by_its_type() {
        assert_eq!(extension("", "audio/webm"), "webm");
        assert_eq!(extension("", "audio/mp4"), "m4a");
        assert_eq!(extension("note.ogg", "audio/webm"), "ogg");
    }
}
