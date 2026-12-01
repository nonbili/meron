use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use super::{
    Store,
    crypto::{self, File, Header, Key, PrivateKeys, PublicKeys},
    folder,
};

pub(super) type Keyring = BTreeMap<String, Key>;

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Grant {
    pub invite: String,
    pub inviter: String,
    pub pin: String,
    pub claim_signing: Key,
    pub issued_ms: u64,
    pub expires_ms: u64,
}

pub(super) const INVITE_LIFETIME_MS: u64 = 600_000;
/// How long an epoch must stay on this device's winning branch before a
/// mutual-removal fork that predates it can no longer displace it.
pub(super) const SETTLE_MS: u64 = 3_600_000;
/// Tolerated wall-clock difference between the inviter and other devices.
pub(super) const CLOCK_SKEW_MS: u64 = 300_000;

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct SignedGrant {
    pub grant: Grant,
    signature: Vec<u8>,
}

impl SignedGrant {
    pub fn new(group: &str, grant: Grant, identity: &PrivateKeys) -> Result<Self> {
        let signature = identity.sign(&grant.signing_bytes(group)?)?;
        Ok(Self { grant, signature })
    }

    pub fn signature_bytes(&self) -> &[u8] {
        &self.signature
    }

    pub fn verify(&self, group: &str, public: &PublicKeys) -> Result<()> {
        let grant = &self.grant;
        ensure!(
            grant.inviter == public.id()
                && folder::id(&grant.invite, 32)
                && folder::id(&grant.pin, 64)
                && grant.issued_ms.checked_add(INVITE_LIFETIME_MS) == Some(grant.expires_ms),
            "invalid sync invite grant"
        );
        crypto::verify(public, &grant.signing_bytes(group)?, &self.signature)
    }
}

impl Grant {
    fn signing_bytes(&self, group: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&("meron-sync/grant/v1", group, self))?)
    }

    pub fn valid_at(&self, now: u64) -> bool {
        now.saturating_add(CLOCK_SKEW_MS) >= self.issued_ms
            && now < self.expires_ms.saturating_add(CLOCK_SKEW_MS)
    }

    /// Whether `device` may delete the published invite. The inviter waits
    /// out the skew allowance; other members wait twice as long so a clock
    /// running ahead of the inviter's does not cut a live invite short.
    pub fn expired_for(&self, device: &str, now: u64) -> bool {
        let grace = if device == self.inviter {
            CLOCK_SKEW_MS
        } else {
            CLOCK_SKEW_MS * 2
        };
        now >= self.expires_ms.saturating_add(grace)
    }
}

#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Removal {
    pub cutoff: u64,
    pub files: BTreeMap<String, String>,
}

impl Removal {
    fn valid_for(&self, device: &str) -> bool {
        self.files.iter().all(|(path, digest)| {
            folder::id(digest, 64)
                && folder::device_path(path).is_some_and(|(writer, name)| {
                    writer == device
                        && name != "device.bin"
                        && name
                            .split_once('-')
                            .and_then(|(_, number)| number.strip_suffix(".bin"))
                            .and_then(folder::number)
                            .is_some_and(|number| number <= self.cutoff)
                })
        })
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) enum Change {
    Genesis,
    Join {
        device: String,
        grant: SignedGrant,
        confirmed_ms: u64,
    },
    Remove {
        device: String,
        accepted: Removal,
    },
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Epoch {
    pub n: u64,
    pub writer: String,
    pub parent: Option<String>,
    pub key: String,
    pub members: BTreeMap<String, PublicKeys>,
    pub removed: BTreeMap<String, Removal>,
    pub change: Change,
}

impl Epoch {
    fn package_context(&self) -> Result<String> {
        Ok(crypto::hash(&serde_json::to_vec(self)?))
    }

    pub fn path(&self) -> String {
        format!("epochs/{}-{}.bin", self.n, self.writer)
    }

    fn key_path(&self, recipient: &str) -> String {
        format!("keys/{}/{recipient}.key", self.n)
    }

    pub fn child(&self, parent: String, writer: String, change: Change) -> Result<Self> {
        Ok(Self {
            n: self.n.checked_add(1).context("sync epoch exhausted")?,
            writer,
            parent: Some(parent),
            key: self.key.clone(),
            members: self.members.clone(),
            removed: self.removed.clone(),
            change,
        })
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct PublishedEpoch {
    pub epoch: Epoch,
    // Keep the sealed packages with their epoch too, so concurrent writers
    // sharing keys/<n>/<recipient> cannot overwrite another branch's keys.
    packages: BTreeMap<String, String>,
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Chain {
    pub epochs: BTreeMap<String, PublishedEpoch>,
    pub winning: Vec<String>,
    /// When each winning epoch first became winning on this device.
    #[serde(default)]
    held: BTreeMap<String, u64>,
    /// The deepest epoch this device has held as winning for `SETTLE_MS`, or
    /// the epoch an invite pinned. A removed device keeps the membership key
    /// and could otherwise publish a backdated fork that removes its remover
    /// and wins the mutual-removal tie-break.
    #[serde(default)]
    settled: Option<String>,
}

impl Chain {
    pub fn tip(&self) -> Option<(&str, &Epoch)> {
        let hash = self.winning.last()?;
        Some((hash, &self.epochs[hash].epoch))
    }

    /// Record how long the winning epochs have been held and settle those
    /// held long enough. Settling only affects mutual-removal tie-breaks.
    pub fn settle(&mut self, now: u64) {
        let winning: BTreeSet<_> = self.winning.iter().cloned().collect();
        self.held.retain(|hash, _| winning.contains(hash));
        for hash in &self.winning {
            self.held.entry(hash.clone()).or_insert(now);
        }
        if let Some(hash) = self
            .winning
            .iter()
            .rev()
            .find(|hash| self.held[*hash].saturating_add(SETTLE_MS) <= now)
            && self.settled.as_ref().is_none_or(|settled| {
                // Never move the settled point off the branch it is on.
                self.ancestors(hash).any(|ancestor| ancestor == settled)
            })
        {
            self.settled = Some(hash.clone());
        }
    }

    pub fn epoch(&self, hash: &str) -> Option<&Epoch> {
        self.epochs.get(hash).map(|entry| &entry.epoch)
    }

    pub fn used_invite(&self, invite: &str) -> bool {
        self.winning.iter().any(|hash| {
            matches!(&self.epochs[hash].epoch.change, Change::Join { grant, .. } if grant.grant.invite == invite)
        })
    }

    pub fn winning_keys(&self, keys: &Keyring) -> Result<Keyring> {
        self.winning
            .iter()
            .map(|hash| {
                let key = &self.epochs[hash].epoch.key;
                Ok((
                    key.clone(),
                    *keys.get(key).context("waiting for sync group keys")?,
                ))
            })
            .collect()
    }

    /// Cache authenticated epochs. Cloud listings may omit a file temporarily,
    /// but an already authenticated parent stays available for verification.
    pub fn refresh(
        &mut self,
        store: &impl Store,
        group: &str,
        membership_key: &Key,
        anchor: Option<&str>,
    ) -> Result<()> {
        let mut paths = store.list("epochs/")?;
        paths.sort_by_key(|path| folder::epoch_path(path).map(|(n, _)| n));
        for path in paths {
            let Some((n, writer)) = folder::epoch_path(&path) else {
                continue;
            };
            let Some(bytes) = store.get(&path)? else {
                continue;
            };
            let hash = crypto::hash(&bytes);
            if self.epochs.contains_key(&hash) {
                continue;
            }
            let Ok(entry) = self.validate(group, membership_key, &path, n, writer, &bytes, anchor)
            else {
                continue;
            };
            self.epochs.insert(hash, entry);
        }
        self.choose(anchor);
        Ok(())
    }

    fn validate(
        &self,
        group: &str,
        key: &Key,
        path: &str,
        n: u64,
        writer: &str,
        bytes: &[u8],
        anchor: Option<&str>,
    ) -> Result<PublishedEpoch> {
        let file = File::parse(bytes)?;
        let entry: PublishedEpoch = file.open(group, path, key)?;
        let epoch = &entry.epoch;
        ensure!(
            epoch.n == n
                && epoch.writer == writer
                && file.header.writer == writer
                && file.header.epoch == epoch.parent.as_deref().unwrap_or("genesis")
                && folder::id(&epoch.key, 64),
            "invalid sync epoch header"
        );
        let public = if n == 0 {
            ensure!(
                epoch.parent.is_none()
                    && matches!(epoch.change, Change::Genesis)
                    && epoch.members.len() == 1
                    && epoch.removed.is_empty()
                    && anchor.is_none_or(|root| root == crypto::hash(bytes)),
                "invalid sync genesis"
            );
            let public = epoch
                .members
                .get(writer)
                .context("missing genesis writer")?;
            ensure!(public.id() == writer, "invalid genesis writer id");
            public
        } else {
            let parent_hash = epoch.parent.as_deref().context("missing epoch parent")?;
            let parent = self.epoch(parent_hash).context("unknown epoch parent")?;
            ensure!(
                parent.n.checked_add(1) == Some(n),
                "wrong sync epoch number"
            );
            let public = parent
                .members
                .get(writer)
                .context("epoch writer is not a parent member")?;
            let mut members = parent.members.clone();
            let mut removed = parent.removed.clone();
            match &epoch.change {
                Change::Genesis => anyhow::bail!("unexpected sync genesis"),
                Change::Join {
                    device,
                    grant,
                    confirmed_ms,
                } => {
                    grant.verify(group, public)?;
                    ensure!(
                        grant.grant.valid_at(*confirmed_ms)
                            && !members.contains_key(device) && !removed.contains_key(device)
                            && !self.ancestors(parent_hash).any(|hash| {
                                matches!(&self.epochs[hash].epoch.change, Change::Join { grant: old, .. }
                                    if old.grant.invite == grant.grant.invite)
                            })
                            && epoch.key == parent.key,
                        "invalid sync admission"
                    );
                    let keys = epoch
                        .members
                        .get(device)
                        .context("missing admitted member")?;
                    ensure!(
                        keys.id() == *device && crypto::valid_agreement(keys),
                        "invalid member keys"
                    );
                    members.insert(device.clone(), keys.clone());
                }
                Change::Remove { device, accepted } => {
                    ensure!(
                        members.remove(device).is_some()
                            && !members.is_empty()
                            && accepted.valid_for(device)
                            && !self
                                .ancestors(parent_hash)
                                .any(|hash| self.epochs[hash].epoch.key == epoch.key),
                        "invalid sync removal"
                    );
                    removed.insert(device.clone(), accepted.clone());
                }
            }
            ensure!(
                members == epoch.members && removed == epoch.removed,
                "invalid sync membership transition"
            );
            public
        };
        if n == 0 || matches!(epoch.change, Change::Remove { .. }) {
            ensure!(
                entry.packages.keys().eq(epoch.members.keys()),
                "incomplete sync key packages"
            );
        } else if let Change::Join { device, .. } = &epoch.change {
            ensure!(
                entry.packages.len() == 1 && entry.packages.contains_key(device),
                "missing join key package"
            );
        }
        file.verify(group, path, public)?;
        Ok(entry)
    }

    pub fn ancestors<'a>(&'a self, hash: &'a str) -> impl Iterator<Item = &'a str> {
        std::iter::successors(
            self.epochs
                .get_key_value(hash)
                .map(|(hash, _)| hash.as_str()),
            |hash| self.epochs[*hash].epoch.parent.as_deref(),
        )
    }

    fn choose(&mut self, anchor: Option<&str>) {
        // A descendant retains all its branch's removal evidence and writers.
        let parents: BTreeSet<_> = self
            .epochs
            .values()
            .filter_map(|entry| entry.epoch.parent.as_deref())
            .collect();
        let branches: Vec<_> = self
            .epochs
            .keys()
            .filter(|hash| !parents.contains(hash.as_str()))
            .filter_map(|hash| {
                let mut branch: Vec<_> = self.ancestors(hash).collect();
                branch.reverse();
                anchor
                    .is_none_or(|root| branch.first() == Some(&root))
                    .then_some(branch)
            })
            .collect();

        // Compare against every branch, including short ones, before ranking.
        // This also prevents a third branch from hiding a unilateral veto.
        // If all branches veto one another in a cycle, leave membership
        // unavailable until there is a branch without a unilateral veto.
        let mut eligible: Vec<_> = branches
            .iter()
            .filter(|branch| {
                !branches
                    .iter()
                    .any(|other| self.removal_conflict(branch, other) == (true, false))
            })
            .collect();
        // Establish a canonical order before resolving mutual removals. The
        // mutual-removal comparator need not be transitive across three forks.
        eligible.sort_by(|a, b| self.normal_order(a, b));
        let best = eligible.into_iter().reduce(|best, branch| {
            let order = if self.removal_conflict(&branch, &best) == (true, true) {
                let settled = |b: &[&str]| {
                    self.settled
                        .as_deref()
                        .is_some_and(|settled| b.contains(&settled))
                };
                settled(best)
                    .cmp(&settled(branch))
                    .then_with(|| self.divergence_order(&branch, &best))
            } else {
                self.normal_order(&branch, &best)
            };
            if order.is_lt() { branch } else { best }
        });
        self.winning = best
            .into_iter()
            .flatten()
            .map(|&hash| hash.to_owned())
            .collect();
    }

    fn removal_conflict(&self, a: &[&str], b: &[&str]) -> (bool, bool) {
        let divergence = a.iter().zip(b).take_while(|(a, b)| a == b).count();
        if divergence == a.len().min(b.len()) {
            return (false, false);
        }
        let removed_by_a = &self.epochs[*a.last().unwrap()].epoch.removed;
        let removed_by_b = &self.epochs[*b.last().unwrap()].epoch.removed;
        (
            a[divergence..]
                .iter()
                .any(|hash| removed_by_b.contains_key(&self.epochs[*hash].epoch.writer)),
            b[divergence..]
                .iter()
                .any(|hash| removed_by_a.contains_key(&self.epochs[*hash].epoch.writer)),
        )
    }

    fn normal_order(&self, a: &[&str], b: &[&str]) -> Ordering {
        b.len()
            .cmp(&a.len())
            .then_with(|| self.divergence_order(a, b))
    }

    fn divergence_order(&self, a: &[&str], b: &[&str]) -> Ordering {
        a.iter()
            .zip(b)
            .find_map(|(&a, &b)| {
                (a != b).then(|| {
                    (&self.epochs[a].epoch.writer, a).cmp(&(&self.epochs[b].epoch.writer, b))
                })
            })
            .unwrap_or(Ordering::Equal)
    }

    pub fn trust_pin(&mut self, pin: &str, inviter: &PublicKeys) -> Result<String> {
        let pinned = self
            .epoch(pin)
            .context("invited sync epoch has not arrived")?;
        ensure!(
            pinned.members.get(&inviter.id()) == Some(inviter),
            "wrong inviter key in pinned epoch"
        );
        let root = self
            .ancestors(pin)
            .last()
            .context("missing sync genesis")?
            .to_owned();
        let trusted: BTreeSet<_> = self
            .epochs
            .keys()
            .filter(|hash| self.ancestors(hash).last() == Some(root.as_str()))
            .cloned()
            .collect();
        self.epochs.retain(|hash, _| trusted.contains(hash));
        // The inviter vouched for this epoch.
        self.settled = Some(pin.to_owned());
        self.choose(Some(&root));
        Ok(root)
    }

    pub fn load_keys(
        &self,
        store: &impl Store,
        group: &str,
        identity: &PrivateKeys,
        device: &str,
        keys: &mut Keyring,
    ) -> Result<()> {
        // Old branches can carry files of our own that need to be rewrapped.
        for (hash, entry) in &self.epochs {
            let epoch = &entry.epoch;
            if self
                .ancestors(hash)
                .all(|h| keys.contains_key(&self.epochs[h].epoch.key))
            {
                continue;
            }
            let Some(package) = entry.packages.get(device) else {
                continue;
            };
            let writer_epoch = epoch
                .parent
                .as_deref()
                .and_then(|p| self.epoch(p))
                .unwrap_or(epoch);
            let writer = &writer_epoch.members[&epoch.writer];
            let path = epoch.key_path(device);
            let context = epoch.package_context()?;
            let open = |bytes: &[u8]| -> Result<Keyring> {
                let ring: Keyring =
                    crypto::open_box(group, &path, identity, &context, writer, bytes)?;
                ensure!(
                    ring.contains_key(&epoch.key),
                    "sync keyring missing epoch key"
                );
                let expected: BTreeSet<_> = self
                    .ancestors(hash)
                    .map(|h| &self.epochs[h].epoch.key)
                    .collect();
                ensure!(
                    ring.keys().collect::<BTreeSet<_>>() == expected,
                    "wrong sync keyring history"
                );
                ensure!(
                    ring.iter().all(|(id, key)| *id == crypto::hash(key)),
                    "invalid sync epoch keys"
                );
                Ok(ring)
            };
            let embedded = crypto::decode(package)
                .ok()
                .and_then(|bytes| open(&bytes).ok());
            let ring = match embedded {
                Some(ring) => Some(ring),
                None => store.get(&path)?.and_then(|bytes| open(&bytes).ok()),
            };
            if let Some(ring) = ring {
                keys.extend(ring);
            }
        }
        Ok(())
    }

    pub fn publish(
        &mut self,
        store: &mut impl Store,
        group: &str,
        identity: &PrivateKeys,
        membership_key: &Key,
        epoch: Epoch,
        keyring: &Keyring,
    ) -> Result<String> {
        let path = epoch.path();
        if let Some(bytes) = store.get(&path)?
            && let Ok(file) = File::parse(&bytes)
        {
            // Our own epoch from a branch that lost (for example to a veto)
            // may be replaced; peers keep authenticated epochs cached. Never
            // replace one on the winning branch.
            ensure!(
                file.verify(group, &path, &identity.public()?).is_err()
                    || !self.winning.contains(&crypto::hash(&bytes)),
                "sync epoch writer slot is already occupied"
            );
        }
        let recipients: Vec<_> = match &epoch.change {
            Change::Join { device, .. } => vec![device.clone()],
            _ => epoch.members.keys().cloned().collect(),
        };
        let mut packages = BTreeMap::new();
        let context = epoch.package_context()?;
        for device in recipients {
            let path = epoch.key_path(&device);
            let header = Header {
                ephemeral: None,
                writer: epoch.writer.clone(),
                epoch: context.clone(),
            };
            let bytes = crypto::seal_box(
                group,
                &path,
                identity,
                header,
                &epoch.members[&device],
                keyring,
            )?;
            store.put(&path, bytes.clone())?;
            packages.insert(device, crypto::encode(&bytes));
        }
        let header = Header {
            ephemeral: None,
            writer: epoch.writer.clone(),
            epoch: epoch.parent.clone().unwrap_or_else(|| "genesis".into()),
        };
        let entry = PublishedEpoch { epoch, packages };
        let bytes = crypto::seal(group, &path, identity, header, membership_key, &entry)?;
        let hash = crypto::hash(&bytes);
        store.put(&path, bytes)?;
        self.epochs.insert(hash.clone(), entry);
        self.choose(self.winning.first().cloned().as_deref().or(Some(&hash)));
        Ok(hash)
    }
}
