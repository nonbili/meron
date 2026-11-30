//! The plaintext log protocol. Each device owns a single writer.
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use super::records::{Record, Records, merge};

pub trait Store {
    fn list(&self, prefix: &str) -> Result<Vec<String>>;
    fn get(&self, path: &str) -> Result<Option<Vec<u8>>>;
    fn put(&mut self, path: &str, bytes: Vec<u8>) -> Result<()>;
    fn delete(&mut self, path: &str) -> Result<()>;
}

#[derive(Default)]
pub struct MemoryStore(BTreeMap<String, Vec<u8>>);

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

#[derive(Clone, Default)]
pub(super) struct Position {
    pub through: u64,
    // A listing can deliver segment 7 before segment 6.
    segments: BTreeSet<u64>,
}

impl Position {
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
    for file in files(store)? {
        let position = positions.entry(file.origin.clone()).or_default();
        if file.number <= position.through
            || (!file.snapshot && position.segments.contains(&file.number))
        {
            continue;
        }
        let Some(bytes) = store.get(&file.path)? else {
            continue;
        };
        // A partly delivered file is eligible again on the next listing.
        let Ok(batch) = serde_json::from_slice::<Batch>(&bytes) else {
            continue;
        };
        if batch.version != 1
            || batch.records.iter().any(|record| {
                record.hlc.device_id != file.origin || record.deleted != record.payload.is_none()
            })
        {
            continue;
        }
        records.extend(batch.records);
        position.mark(file.number, file.snapshot);
    }
    Ok(records)
}

pub(super) fn write(store: &mut impl Store, origin: &str, records: Vec<Record>) -> Result<()> {
    if records.is_empty() {
        return Ok(());
    }
    let last = files(store)?
        .iter()
        .filter(|f| f.origin == origin)
        .map(|f| f.number)
        .max()
        .unwrap_or(0);
    let number = last
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("sync log exhausted"))?;
    put(store, format!("devices/{origin}/seg-{number}.bin"), records)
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

pub(super) fn compact(store: &mut impl Store, origin: &str) -> Result<()> {
    let own: Vec<_> = files(store)?
        .into_iter()
        .filter(|file| file.origin == origin)
        .collect();
    let Some(last) = own.iter().map(|file| file.number).max() else {
        return Ok(());
    };
    if !own.iter().any(|file| file.number == last && file.snapshot) {
        let coverage = own
            .iter()
            .find(|file| file.snapshot)
            .map_or(0, |file| file.number);
        let mut numbers: Vec<_> = own
            .iter()
            .filter(|file| !file.snapshot && file.number > coverage)
            .map(|file| file.number)
            .collect();
        numbers.sort_unstable();
        ensure!(
            numbers.iter().copied().eq(coverage + 1..=last),
            "cannot compact an incomplete sync log"
        );
        let mut latest = Records::new();
        for file in own
            .iter()
            .filter(|file| file.number > coverage || (file.snapshot && file.number == coverage))
        {
            let bytes = store
                .get(&file.path)?
                .ok_or_else(|| anyhow::anyhow!("sync file disappeared during compaction"))?;
            let batch: Batch = serde_json::from_slice(&bytes)?;
            ensure!(batch.version == 1, "unsupported sync log version");
            for record in batch.records {
                latest.insert(record.key(), merge(latest.get(&record.key()), &record)?);
            }
        }
        put(
            store,
            format!("devices/{origin}/snap-{last}.bin"),
            latest.into_values().collect(),
        )?;
    }
    for file in own
        .into_iter()
        .filter(|file| !file.snapshot || file.number < last)
    {
        store.delete(&file.path)?;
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
