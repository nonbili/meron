//! Per-device batches over an authenticated store. Each device owns a single writer.
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    crypto::{self, File as Envelope, Header, PrivateKeys, PublicKeys},
    folder,
    group::Group,
    membership::Removal,
    records::{Record, Records, merge},
};

pub trait Store {
    fn list(&self, prefix: &str) -> Result<Vec<String>>;
    fn get(&self, path: &str) -> Result<Option<Vec<u8>>>;
    /// Return the decoded file together with the SHA-256 of its stored bytes.
    fn get_with_hash(&self, path: &str) -> Result<Option<(Vec<u8>, String)>> {
        Ok(self.get(path)?.map(|bytes| {
            let hash = crypto::hash(&bytes);
            (bytes, hash)
        }))
    }
    /// SHA-256 of the stored bytes without authenticating them.
    fn stored_hash(&self, path: &str) -> Result<Option<String>> {
        Ok(self.get_with_hash(path)?.map(|(_, hash)| hash))
    }
    fn put(&mut self, path: &str, bytes: Vec<u8>) -> Result<()>;
    fn delete(&mut self, path: &str) -> Result<()>;
    fn modified(&self, _path: &str) -> Result<Option<std::time::SystemTime>> {
        Ok(None)
    }
}

#[cfg(test)]
#[derive(Clone, Default)]
pub struct MemoryStore(BTreeMap<String, Vec<u8>>);

#[cfg(test)]
impl Store for MemoryStore {
    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        Ok(self
            .0
            .keys()
            .filter(|key| key.starts_with(prefix))
            .cloned()
            .collect())
    }
    fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.0.get(path).cloned())
    }
    fn put(&mut self, path: &str, bytes: Vec<u8>) -> Result<()> {
        self.0.insert(path.into(), bytes);
        Ok(())
    }
    fn delete(&mut self, path: &str) -> Result<()> {
        self.0.remove(path);
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Batch {
    version: u32,
    records: Vec<Record>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub(super) struct Position {
    pub through: u64,
    // A listing can deliver segment 7 before segment 6.
    segments: BTreeSet<u64>,
    #[serde(default)]
    hashes: BTreeMap<String, String>,
    #[serde(default)]
    replay_through: u64,
}

impl Position {
    pub fn accepted(&self) -> Removal {
        Removal {
            cutoff: self.latest(),
            files: self.hashes.clone(),
        }
    }

    fn latest(&self) -> u64 {
        self.segments
            .last()
            .copied()
            .unwrap_or(self.through)
            .max(self.replay_through)
    }

    pub fn remember_replay(&mut self, replay: Self) {
        // The replay verified these files, but it may only apply one category.
        // Keep the ordinary pull cursor so it still processes all categories.
        self.replay_through = self.replay_through.max(replay.latest());
        self.hashes.extend(replay.hashes);
    }

    fn mark(&mut self, number: u64, snapshot: bool) {
        if snapshot {
            self.through = number;
            self.segments.retain(|&number| number > self.through);
        } else {
            self.segments.insert(number);
        }
        while let Some(next) = self.through.checked_add(1) {
            if !self.segments.remove(&next) {
                break;
            }
            self.through = next;
        }
    }
}

struct File {
    path: String,
    origin: String,
    number: u64,
    snapshot: bool,
}

fn files(store: &impl Store) -> Result<Vec<File>> {
    let mut files = Vec::new();
    for path in store.list("devices/")? {
        let Some((origin, file)) = path
            .strip_prefix("devices/")
            .and_then(|p| p.split_once('/'))
        else {
            continue;
        };
        let Some((kind, number)) = file.strip_suffix(".bin").and_then(|f| f.split_once('-')) else {
            continue;
        };
        let Ok(n) = number.parse::<u64>() else {
            continue;
        };
        if n == 0 || n.to_string() != number || !matches!(kind, "seg" | "snap") || origin.is_empty()
        {
            continue;
        }
        let snapshot = kind == "snap";
        files.push(File {
            origin: origin.into(),
            path,
            number: n,
            snapshot,
        });
    }
    files.sort_by(|a, b| {
        (&a.origin, !a.snapshot, std::cmp::Reverse(a.number)).cmp(&(
            &b.origin,
            !b.snapshot,
            std::cmp::Reverse(b.number),
        ))
    });
    Ok(files)
}

pub(super) fn read(
    store: &impl Store,
    positions: &mut BTreeMap<String, Position>,
) -> Result<Vec<Record>> {
    let mut records = Vec::new();
    let files = files(store)?;
    let listed: BTreeSet<&str> = files.iter().map(|file| file.path.as_str()).collect();
    // Compaction deletes segments; their hashes no longer describe the log.
    for position in positions.values_mut() {
        position
            .hashes
            .retain(|path, _| listed.contains(path.as_str()));
    }
    for file in &files {
        if let Some(position) = positions.get_mut(&file.origin)
            && (file.number <= position.through
                || (!file.snapshot && position.segments.contains(&file.number)))
        {
            // Already applied, but a compaction snapshot or a re-encrypted
            // file has new bytes. Track them so a removal accepts them.
            if store.stored_hash(&file.path)?.as_ref() != position.hashes.get(&file.path)
                && let Some((_, hash)) = store.get_with_hash(&file.path)?
            {
                position.hashes.insert(file.path.clone(), hash);
            }
            continue;
        }
        let Some((batch, hash)) = batch(store, file)? else {
            continue;
        };
        records.extend(batch.records);
        let position = positions.entry(file.origin.clone()).or_default();
        position.mark(file.number, file.snapshot);
        position.hashes.insert(file.path.clone(), hash);
    }
    Ok(records)
}

fn batch(store: &impl Store, file: &File) -> Result<Option<(Batch, String)>> {
    let Some((bytes, hash)) = store.get_with_hash(&file.path)? else {
        return Ok(None);
    };
    // An unauthenticated or partly delivered batch is eligible again on the
    // next listing. It cannot advance a cursor or authorize compaction.
    Ok(serde_json::from_slice::<Batch>(&bytes)
        .ok()
        .filter(|batch| {
            batch.version == 1
                && batch.records.iter().all(|record| {
                    record.hlc.device_id == file.origin
                        && record.deleted == record.payload.is_none()
                })
        })
        .map(|batch| (batch, hash)))
}

pub(super) fn write(
    store: &mut impl Store,
    origin: &str,
    floor: u64,
    records: Vec<Record>,
) -> Result<Option<u64>> {
    if records.is_empty() {
        return Ok(None);
    }
    let mut own: Vec<_> = files(store)?
        .into_iter()
        .filter(|file| file.origin == origin && file.number > floor)
        .collect();
    own.sort_unstable_by_key(|file| std::cmp::Reverse(file.number));
    let mut last = floor;
    for file in own {
        if batch(store, &file)?.is_some() {
            last = file.number;
            break;
        }
    }
    let number = last
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("sync log exhausted"))?;
    put(store, format!("devices/{origin}/seg-{number}.bin"), records)?;
    Ok(Some(number))
}

fn put(store: &mut impl Store, path: String, records: Vec<Record>) -> Result<()> {
    store.put(
        &path,
        serde_json::to_vec(&Batch {
            version: 1,
            records,
        })?,
    )
}

pub(super) fn needs_compaction(store: &impl Store, origin: &str) -> Result<bool> {
    let prefix = format!("devices/{origin}/seg-");
    Ok(store.list(&prefix)?.len() >= 32)
}

pub(super) fn compact(store: &mut impl Store, origin: &str) -> Result<()> {
    let own: Vec<_> = files(store)?
        .into_iter()
        .filter(|file| file.origin == origin)
        .collect();
    let mut through = 0;
    let mut latest = Records::new();
    for file in own.iter().filter(|file| file.snapshot) {
        if let Some((snapshot, _)) = batch(store, file)? {
            through = file.number;
            merge_batch(&mut latest, snapshot)?;
            break;
        }
    }
    let coverage = through;
    let mut segments: Vec<_> = own
        .iter()
        .filter(|file| !file.snapshot && file.number > coverage)
        .collect();
    segments.sort_unstable_by_key(|file| file.number);
    for file in segments {
        if through.checked_add(1) != Some(file.number) {
            break;
        }
        let Some((batch, _)) = batch(store, file)? else {
            break;
        };
        merge_batch(&mut latest, batch)?;
        through = file.number;
    }
    if through > coverage {
        put(
            store,
            format!("devices/{origin}/snap-{through}.bin"),
            latest.into_values().collect(),
        )?;
    }
    for file in own
        .into_iter()
        .filter(|file| file.number <= through && (!file.snapshot || file.number < through))
    {
        store.delete(&file.path)?;
    }
    Ok(())
}

fn merge_batch(latest: &mut Records, batch: Batch) -> Result<()> {
    for record in batch.records {
        latest.insert(record.key(), merge(latest.get(&record.key()), &record)?);
    }
    Ok(())
}

#[derive(Clone, Deserialize, Serialize)]
pub struct AccountDirectoryEntry {
    pub id: String,
    pub engine: String,
    pub email: String,
    /// An avatar URL usable by another device, if one is available.
    pub avatar_url: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct DeviceDirectory {
    #[serde(default)]
    pub name: String,
    pub device_id: String,
    pub platform: super::Platform,
    pub choices: super::Choices,
    pub accounts: Vec<AccountDirectoryEntry>,
}

pub(super) fn write_directory(store: &mut impl Store, directory: &DeviceDirectory) -> Result<()> {
    let path = format!("devices/{}/device.bin", directory.device_id);
    let bytes = serde_json::to_vec(directory)?;
    if store.get(&path)?.as_ref() != Some(&bytes) {
        store.put(&path, bytes)?;
    }
    Ok(())
}

pub(super) fn read_directory(store: &impl Store, device: &str) -> Result<Option<DeviceDirectory>> {
    if device.is_empty()
        || !device
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Ok(None);
    }
    Ok(store
        .get(&format!("devices/{device}/device.bin"))?
        .and_then(|bytes| serde_json::from_slice::<DeviceDirectory>(&bytes).ok())
        .filter(|directory| directory.device_id == device))
}

#[cfg(test)]
pub fn read_directories(store: &impl Store) -> Result<Vec<DeviceDirectory>> {
    let mut directories = BTreeMap::new();
    for path in store.list("devices/")? {
        let Some(device) = path
            .strip_prefix("devices/")
            .and_then(|p| p.strip_suffix("/device.bin"))
        else {
            continue;
        };
        if let Some(directory) = read_directory(store, device)? {
            directories.insert(device.to_owned(), directory);
        }
    }
    Ok(directories.into_values().collect())
}

impl Group {
    pub fn protected<'a, S: Store>(
        &'a self,
        identity: &'a PrivateKeys,
        store: &'a mut S,
    ) -> Protected<'a, S> {
        Protected {
            group: self,
            identity,
            store,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct PublishedDirectory {
    keys: PublicKeys,
    directory: DeviceDirectory,
}

pub(super) struct Protected<'a, S> {
    group: &'a Group,
    identity: &'a PrivateKeys,
    store: &'a mut S,
}

impl<S: Store> Protected<'_, S> {
    fn decode(&self, path: &str, bytes: &[u8], losing_own: bool) -> Result<(Header, Vec<u8>)> {
        let (writer, name) = folder::device_path(path).context("unknown sync log file path")?;
        let file = Envelope::parse(bytes)?;
        ensure!(
            file.header.writer == writer && file.header.ephemeral.is_none(),
            "wrong sync log writer or type"
        );
        let epoch = self
            .group
            .chain
            .epoch(&file.header.epoch)
            .context("unknown sync log epoch")?;
        let public = epoch
            .members
            .get(writer)
            .context("writer was not a member at this epoch")?;
        let tip = self
            .group
            .chain
            .tip()
            .context("sync membership unavailable")?
            .1;
        let winning =
            self.group.chain.winning.get(usize::try_from(epoch.n)?) == Some(&file.header.epoch);
        ensure!(
            winning || (losing_own && writer == self.group.device),
            "losing sync log epoch"
        );
        if let Some(removal) = tip.removed.get(writer) {
            ensure!(
                name != "device.bin"
                    && removal
                        .files
                        .get(path)
                        .is_some_and(|hash| *hash == crypto::hash(bytes)),
                "sync log does not match accepted files at removal"
            );
        }
        let key = self.group.key(epoch).context("missing sync log key")?;
        file.verify(&self.group.id, path, public)?;
        let data = if name == "device.bin" {
            let published: PublishedDirectory = file.open(&self.group.id, path, key)?;
            ensure!(
                &published.keys == public && published.directory.device_id == writer,
                "wrong sync directory keys"
            );
            serde_json::to_vec(&published.directory)?
        } else {
            file.open_bytes(&self.group.id, path, key)?.to_vec()
        };
        Ok((file.header, data))
    }

    pub fn repair_own(&mut self) -> Result<()> {
        if !self.group.can_push() {
            return Ok(());
        }
        let Some((_, tip)) = self.group.chain.tip() else {
            return Ok(());
        };
        let paths = self
            .store
            .list(&format!("devices/{}/", self.group.device))?;
        let mut snapshots: Vec<_> = paths
            .iter()
            .filter_map(|path| {
                let (_, name) = folder::device_path(path)?;
                folder::number(name.strip_prefix("snap-")?.strip_suffix(".bin")?).map(|n| (n, path))
            })
            .collect();
        snapshots.sort_unstable_by_key(|(n, _)| std::cmp::Reverse(*n));
        let mut latest_snapshot = None;
        for (_, path) in snapshots {
            if let Some(bytes) = self.store.get(path)?
                && self.decode(path, &bytes, true).is_ok()
            {
                latest_snapshot = Some(path);
                break;
            }
        }
        for path in &paths {
            let Some(bytes) = self.store.get(path)? else {
                continue;
            };
            let Ok(file) = Envelope::parse(&bytes) else {
                continue;
            };
            let Some(epoch) = self.group.chain.epoch(&file.header.epoch) else {
                continue;
            };
            let winning =
                self.group.chain.winning.get(usize::try_from(epoch.n)?) == Some(&file.header.epoch);
            if (!winning || (Some(path) == latest_snapshot && tip.key != epoch.key))
                && let Ok((_, data)) = self.decode(path, &bytes, true)
            {
                self.put(path, data)?;
            }
        }
        Ok(())
    }
}

impl<S: Store> Store for Protected<'_, S> {
    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.store.list(prefix)
    }

    fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let Some(bytes) = self.store.get(path)? else {
            return Ok(None);
        };
        if let Ok((_, data)) = self.decode(path, &bytes, false) {
            return Ok(Some(data));
        }
        Ok(None)
    }

    fn stored_hash(&self, path: &str) -> Result<Option<String>> {
        Ok(self.store.get(path)?.map(|bytes| crypto::hash(&bytes)))
    }

    fn get_with_hash(&self, path: &str) -> Result<Option<(Vec<u8>, String)>> {
        let Some(bytes) = self.store.get(path)? else {
            return Ok(None);
        };
        Ok(self
            .decode(path, &bytes, false)
            .ok()
            .map(|(_, data)| (data, crypto::hash(&bytes))))
    }

    fn put(&mut self, path: &str, bytes: Vec<u8>) -> Result<()> {
        let (writer, name) = folder::device_path(path).context("unknown sync log path")?;
        ensure!(
            writer == self.group.device && self.group.can_push(),
            "sync log writer is not an active member"
        );
        let (hash, epoch) = self
            .group
            .chain
            .tip()
            .context("sync membership unavailable")?;
        let header = Header {
            ephemeral: None,
            writer: writer.into(),
            epoch: hash.into(),
        };
        let key = self
            .group
            .key(epoch)
            .context("missing sync log epoch key")?;
        let bytes = Zeroizing::new(bytes);
        let data = if name == "device.bin" {
            let directory = serde_json::from_slice(&bytes)?;
            let published = PublishedDirectory {
                keys: epoch.members[writer].clone(),
                directory,
            };
            crypto::seal(&self.group.id, path, self.identity, header, key, &published)?
        } else {
            crypto::seal_bytes(&self.group.id, path, self.identity, header, key, &bytes)?
        };
        self.store.put(path, data)
    }

    fn delete(&mut self, path: &str) -> Result<()> {
        let (writer, _) = folder::device_path(path).context("unknown sync log path")?;
        ensure!(
            writer == self.group.device && self.group.can_push(),
            "cannot delete another sync device's files"
        );
        self.store.delete(path)
    }

    fn modified(&self, path: &str) -> Result<Option<std::time::SystemTime>> {
        self.store.modified(path)
    }
}
