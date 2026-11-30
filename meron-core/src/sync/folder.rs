use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::{Context, Result, ensure};

use super::Store;

pub(super) fn id(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn number(value: &str) -> Option<u64> {
    let number = value.parse::<u64>().ok()?;
    (number.to_string() == value).then_some(number)
}

pub(super) fn epoch_path(path: &str) -> Option<(u64, &str)> {
    let (n, writer) = path
        .strip_prefix("epochs/")?
        .strip_suffix(".bin")?
        .split_once('-')?;
    id(writer, 64).then_some((number(n)?, writer))
}

pub(super) fn device_path(path: &str) -> Option<(&str, &str)> {
    let (device, name) = path.strip_prefix("devices/")?.split_once('/')?;
    if !id(device, 64) {
        return None;
    }
    if name == "device.bin" {
        return Some((device, name));
    }
    let (kind, n) = name.strip_suffix(".bin")?.split_once('-')?;
    (matches!(kind, "seg" | "snap") && number(n)? > 0).then_some((device, name))
}

pub(super) fn invite_path(path: &str) -> Option<&str> {
    let invite = path.strip_prefix("invites/")?.strip_suffix(".bin")?;
    id(invite, 32).then_some(invite)
}

pub(super) fn recognized(path: &str) -> bool {
    epoch_path(path).is_some()
        || device_path(path).is_some()
        || invite_path(path).is_some()
        || path.strip_prefix("keys/").is_some_and(|p| {
            p.split_once('/').is_some_and(|(n, name)| {
                number(n).is_some() && name.strip_suffix(".key").is_some_and(|d| id(d, 64))
            })
        })
}

pub struct FolderStore {
    root: PathBuf,
}

impl FolderStore {
    fn at(folder: &Path, group: &str) -> Result<Self> {
        ensure!(folder.is_absolute(), "sync folder must be an absolute path");
        ensure!(id(group, 32), "invalid sync group id");
        Ok(Self {
            root: folder.join("meron-sync").join(group),
        })
    }

    pub fn create(folder: &Path, group: &str) -> Result<Self> {
        let store = Self::at(folder, group)?;
        ensure!(folder.is_dir(), "sync folder is unavailable");
        make_dir(&folder.join("meron-sync"))?;
        make_dir(&store.root)?;
        Ok(store)
    }

    pub fn open(folder: &Path, group: &str) -> Result<Self> {
        Self::at(folder, group)
    }

    /// Detect remote changes without a platform-specific watcher. The full
    /// periodic sync still retries packets whose metadata is unchanged.
    pub(super) fn inventory(&self) -> Result<Vec<(String, Option<SystemTime>, u64)>> {
        self.list("")?
            .into_iter()
            .map(|name| {
                let file = metadata(&self.root.join(&name))?;
                let modified = file.as_ref().and_then(|file| file.modified().ok());
                Ok((name, modified, file.map_or(0, |file| file.len())))
            })
            .collect()
    }

    fn ready(&self) -> Result<()> {
        for path in [self.root.parent().unwrap(), self.root.as_path()] {
            ensure!(
                fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()),
                "sync group folder is unavailable"
            );
        }
        Ok(())
    }

    fn file_path(&self, path: &str, create: bool) -> Result<Option<PathBuf>> {
        if !recognized(path) {
            return Ok(None);
        }
        self.ready()?;
        let mut target = self.root.clone();
        let (dirs, name) = path.rsplit_once('/').unwrap();
        for dir in dirs.split('/') {
            target.push(dir);
            if create {
                make_dir(&target)?;
            } else if !metadata(&target)?.is_some_and(|m| m.is_dir()) {
                return Ok(None);
            }
        }
        target.push(name);
        Ok(Some(target))
    }
}

fn missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    missing(fs::symlink_metadata(path))
}

fn make_dir(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(e)
            if e.kind() == io::ErrorKind::AlreadyExists && fs::symlink_metadata(path)?.is_dir() =>
        {
            Ok(())
        }
        Err(e) => Err(e).context("could not create sync directory"),
    }
}

fn scan(root: &Path, dir: &str, depth: usize, prefix: &str, paths: &mut Vec<String>) -> Result<()> {
    let Some(entries) = missing(fs::read_dir(root.join(dir)))? else {
        return Ok(());
    };
    for entry in entries {
        let Some(entry) = missing(entry)? else {
            continue;
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let path = format!("{dir}/{name}");
        let Some(kind) = missing(entry.file_type())? else {
            continue;
        };
        if kind.is_file() && path.starts_with(prefix) && recognized(&path) {
            paths.push(path);
        } else if kind.is_dir()
            && depth > 0
            && ((dir == "devices" && id(&name, 64)) || (dir == "keys" && number(&name).is_some()))
        {
            scan(root, &path, depth - 1, prefix, paths)?;
        }
    }
    Ok(())
}

impl Store for FolderStore {
    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.ready()?;
        let mut paths = Vec::new();
        for (dir, depth) in [("epochs", 0), ("invites", 0), ("keys", 1), ("devices", 1)] {
            let start = format!("{dir}/");
            if (start.starts_with(prefix) || prefix.starts_with(&start))
                && metadata(&self.root.join(dir))?.is_some_and(|m| m.is_dir())
            {
                scan(&self.root, dir, depth, prefix, &mut paths)?;
            }
        }
        paths.sort_unstable();
        Ok(paths)
    }

    fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let Some(path) = self.file_path(path, false)? else {
            return Ok(None);
        };
        if !metadata(&path)?.is_some_and(|m| m.is_file()) {
            return Ok(None);
        }
        Ok(missing(fs::read(path))?)
    }

    fn put(&mut self, path: &str, bytes: Vec<u8>) -> Result<()> {
        let target = self.file_path(path, true)?.context("invalid sync path")?;
        let temporary = target.with_file_name(format!(".{}.tmp", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, target)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        Ok(result?)
    }

    fn delete(&mut self, path: &str) -> Result<()> {
        if let Some(path) = self.file_path(path, false)? {
            missing(fs::remove_file(path))?;
        }
        Ok(())
    }

    fn modified(&self, path: &str) -> Result<Option<SystemTime>> {
        let Some(path) = self.file_path(path, false)? else {
            return Ok(None);
        };
        metadata(&path)?
            .filter(|m| m.is_file())
            .map(|m| m.modified().map_err(Into::into))
            .transpose()
    }
}
