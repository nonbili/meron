use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::json;

use super::{
    crypto::{self, File, Header, PrivateKeys},
    group::Group,
    membership::{CLOCK_SKEW_MS, INVITE_LIFETIME_MS, Removal},
    *,
};
use crate::{
    engine::{Engine, EngineHost},
    imap,
    openpgp::keys,
    secrets::Secrets,
    store,
};

struct TempFolder(PathBuf);

impl TempFolder {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("meron-sync-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path)?;
        Ok(Self(path.canonicalize()?))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn group(&self, id: &str) -> PathBuf {
        self.0.join("meron-sync").join(id)
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn group_id() -> String {
    "1".repeat(32)
}

fn log_path(device: &str, number: u64) -> String {
    format!("devices/{device}/seg-{number}.bin")
}

fn directory_path(device: &str) -> String {
    format!("devices/{device}/device.bin")
}

struct Peer {
    key: PrivateKeys,
    group: Group,
}

impl Peer {
    fn create(store: &mut impl Store, key: PrivateKeys) -> Result<Self> {
        let group = Group::create(store, group_id(), &key, "Founder".into(), Platform::Desktop)?;
        Ok(Self { key, group })
    }

    fn begin_join(
        store: &mut impl Store,
        payload: InvitePayload,
        key: PrivateKeys,
        now: u64,
    ) -> Result<Self> {
        let group = Group::join(
            store,
            payload,
            &key,
            "New device".into(),
            Platform::Desktop,
            now,
        )?;
        let peer = Self { key, group };
        peer.group.publish_claim(
            store,
            &peer.key,
            &peer.group.directory(Choices::default(), vec![]),
        )?;
        Ok(peer)
    }

    fn invite(&mut self, store: &mut impl Store, now: u64) -> Result<InvitePayload> {
        let (payload, grant) = self.group.prepare_invite(now)?;
        self.group
            .publish_invite(store, &self.key, &payload, grant)?;
        Ok(payload)
    }

    fn join(&mut self, store: &mut impl Store, key: PrivateKeys, now: u64) -> Result<Self> {
        self.refresh(store)?;
        let payload = self.invite(store, now)?;
        let mut peer = Self::begin_join(store, payload, key, now)?;
        self.housekeeping(store, now)?;
        peer.refresh(store)?;
        assert!(peer.group.can_push());
        Ok(peer)
    }

    fn housekeeping(&mut self, store: &mut impl Store, now: u64) -> Result<()> {
        self.group.stage_invites(store, &self.key, now)?;
        self.group
            .apply_intents(store, &self.key, |_| Ok(Removal::default()), now)?;
        self.group.cleanup_invites(store)
    }

    fn refresh(&mut self, store: &impl Store) -> Result<bool> {
        let reorg = self.group.refresh(store)?;
        self.group.load_keys(store, &self.key)?;
        Ok(reorg)
    }

    fn write(&self, store: &mut impl Store, n: u64, bytes: &[u8]) -> Result<()> {
        self.group
            .protected(&self.key, store)
            .put(&log_path(&self.group.device, n), bytes.to_vec())
    }

    fn tip(&self) -> &str {
        self.group.chain.tip().unwrap().0
    }
}

fn copy(source: &impl Store, target: &mut impl Store, path: &str) -> Result<()> {
    target.put(path, source.get(path)?.unwrap())
}

#[test]
fn signed_envelopes_and_sealed_boxes_bind_every_context() -> Result<()> {
    let writer = PrivateKeys::generate()?;
    let receiver = PrivateKeys::generate()?;
    let other = PrivateKeys::generate()?;
    let public = writer.public()?;
    let header = Header {
        writer: public.id(),
        epoch: "epoch-a".into(),
        ephemeral: None,
    };
    let key = crypto::random()?;
    let path = "devices/device/seg-1.bin";
    let data = "fictional sentinel";
    let bytes = crypto::seal("group", path, &writer, header.clone(), &key, &data)?;
    let second = crypto::seal("group", path, &writer, header.clone(), &key, &data)?;
    assert_ne!(bytes, second);
    let file = File::parse(&bytes)?;
    file.verify("group", path, &public)?;
    assert_eq!(file.open::<String>("group", path, &key)?, data);
    assert!(file.verify("group", path, &other.public()?).is_err());
    assert!(file.verify("another", path, &public).is_err());
    assert!(
        file.verify("group", "devices/device/seg-2.bin", &public)
            .is_err()
    );
    assert!(file.open::<String>("group", path, &[0; 32]).is_err());
    let mut tampered = bytes.clone();
    let idx = tampered.windows(7).position(|w| w == b"epoch-a").unwrap();
    tampered[idx + 6] = b'b';
    let changed = File::parse(&tampered)?;
    assert!(changed.verify("group", path, &public).is_err());
    assert!(changed.open::<String>("group", path, &key).is_err());
    let mut tampered = bytes;
    let ciphertext = tampered.len() - 65;
    tampered[ciphertext] ^= 1;
    let changed = File::parse(&tampered)?;
    assert!(changed.verify("group", path, &public).is_err());
    assert!(changed.open::<String>("group", path, &key).is_err());

    let path = "keys/1/receiver.key";
    let mut boxed = crypto::seal_box("group", path, &writer, header, &receiver.public()?, &data)?;
    assert_eq!(
        crypto::open_box::<String>("group", path, &receiver, "epoch-a", &public, &boxed)?,
        data
    );
    assert!(crypto::open_box::<String>("group", path, &other, "epoch-a", &public, &boxed).is_err());
    assert!(
        crypto::open_box::<String>("group", path, &receiver, "epoch-b", &public, &boxed).is_err()
    );
    let last = boxed.len() - 1;
    boxed[last] ^= 1;
    assert!(
        crypto::open_box::<String>("group", path, &receiver, "epoch-a", &public, &boxed).is_err()
    );
    Ok(())
}

#[test]
fn fork_choice_all_arrival_orders_reorg_and_reassert_removal() -> Result<()> {
    let mut base = MemoryStore::default();
    let mut lower = PrivateKeys::generate()?;
    let mut higher = PrivateKeys::generate()?;
    if lower.public()?.id() > higher.public()?.id() {
        std::mem::swap(&mut lower, &mut higher);
    }
    let mut low = Peer::create(&mut base, lower)?;
    let mut high = low.join(&mut base, higher, 10)?;
    let victim = low.join(&mut base, PrivateKeys::generate()?, 20)?;
    high.refresh(&base)?;
    let mut a = base.clone();
    let mut b = base.clone();
    let _new = low.join(&mut a, PrivateKeys::generate()?, 30)?;
    let left_tip = low.tip().to_owned();
    let left_path = low.group.chain.epoch(&left_tip).unwrap().path();
    high.group
        .remove_intent(victim.group.device.clone(), Removal::default())?;
    high.housekeeping(&mut b, 30)?;
    let right_tip = high.tip().to_owned();
    let right_epoch = high.group.chain.epoch(&right_tip).unwrap();
    let first_rotation = right_epoch.key.clone();
    let right_path = right_epoch.path();
    high.write(&mut b, 1, b"unpublished on other branch")?;

    // Extend the right branch on a separate view. The original remover
    // remains on the shorter view until it receives that epoch.
    let mut extension = b.clone();
    let payload = high.invite(&mut extension, 40)?;
    let _joiner = Peer::begin_join(&mut extension, payload, PrivateKeys::generate()?, 40)?;
    let mut extended = Peer {
        key: PrivateKeys {
            signing: high.key.signing,
            agreement: high.key.agreement,
            local_state: high.key.local_state,
        },
        group: serde_json::from_slice(&serde_json::to_vec(&high.group)?)?,
    };
    extended.housekeeping(&mut extension, 40)?;
    let child_tip = extended.tip().to_owned();
    let child_path = extended.group.chain.epoch(&child_tip).unwrap().path();

    let items = [
        (&a, &left_path),
        (&b, &right_path),
        (&extension, &child_path),
    ];
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut view = base.clone();
        let mut observer = Peer {
            key: PrivateKeys {
                signing: victim.key.signing,
                agreement: victim.key.agreement,
                local_state: victim.key.local_state,
            },
            group: serde_json::from_slice(&serde_json::to_vec(&victim.group)?)?,
        };
        let mut present = [false; 3];
        for i in order {
            let (from, path) = items[i];
            copy(from, &mut view, path)?;
            present[i] = true;
            observer.refresh(&view)?;
            if present[1] && present[2] {
                assert_eq!(observer.tip(), child_tip);
            } else if present[0] {
                assert_eq!(observer.tip(), left_tip);
            } else if present[1] {
                assert_eq!(observer.tip(), right_tip);
            } else {
                assert_ne!(observer.tip(), child_tip);
            }
        }
    }

    copy(&a, &mut b, &left_path)?;
    assert!(high.refresh(&b)?);
    assert_eq!(high.tip(), left_tip);
    let path = log_path(&high.group.device, 1);
    assert!(
        high.group
            .protected(&high.key, &mut b)
            .get(&path)?
            .is_none()
    );
    high.group.protected(&high.key, &mut b).repair_own()?;
    assert_eq!(
        high.group.protected(&high.key, &mut b).get(&path)?.unwrap(),
        b"unpublished on other branch"
    );
    high.housekeeping(&mut b, 45)?;
    let tip = high.group.chain.tip().unwrap().1;
    assert_eq!(tip.n, 4);
    assert!(tip.removed.contains_key(&victim.group.device));
    assert_ne!(tip.key, first_rotation);
    Ok(())
}

#[test]
fn removed_writer_cannot_win_with_a_longer_branch_in_either_arrival_order() -> Result<()> {
    for intervening_epochs in [0, 3] {
        let mut base = MemoryStore::default();
        let mut founder = Peer::create(&mut base, PrivateKeys::generate()?)?;
        let mut removed = founder.join(&mut base, PrivateKeys::generate()?, 10)?;
        let initial = serde_json::to_vec(&founder.group)?;
        let base_epochs = base.list("epochs/")?;

        let mut honest = base.clone();
        for i in 0..intervening_epochs {
            founder.join(&mut honest, PrivateKeys::generate()?, 20 + i)?;
        }
        founder
            .group
            .remove_intent(removed.group.device.clone(), Removal::default())?;
        founder.housekeeping(&mut honest, 30)?;
        let removal = founder.tip().to_owned();

        let mut stale = base.clone();
        let mut accomplice = removed.join(&mut stale, PrivateKeys::generate()?, 40)?;
        // Even when every later epoch was written by a different device, the
        // removed writer's first epoch still disqualifies the whole branch.
        for i in 0..=intervening_epochs {
            accomplice.join(&mut stale, PrivateKeys::generate()?, 50 + i)?;
        }
        let longer = accomplice.tip().to_owned();
        assert!(accomplice.group.chain.winning.len() > founder.group.chain.winning.len());

        for attack_first in [false, true] {
            let mut reader: Group = serde_json::from_slice(&initial)?;
            let mut view = base.clone();
            let sources = if attack_first {
                [&stale, &honest]
            } else {
                [&honest, &stale]
            };
            for (index, source) in sources.into_iter().enumerate() {
                for path in source.list("epochs/")? {
                    if !base_epochs.contains(&path) {
                        copy(source, &mut view, &path)?;
                    }
                }
                reader.refresh(&view)?;
                let expected = if index == 0 && attack_first {
                    &longer
                } else {
                    &removal
                };
                assert_eq!(reader.chain.tip().unwrap().0, expected);
            }
        }
    }
    Ok(())
}

#[test]
fn mutual_removals_use_the_writer_tie_break() -> Result<()> {
    let mut base = MemoryStore::default();
    let mut lower = PrivateKeys::generate()?;
    let mut higher = PrivateKeys::generate()?;
    if lower.public()?.id() > higher.public()?.id() {
        std::mem::swap(&mut lower, &mut higher);
    }
    let mut a = Peer::create(&mut base, lower)?;
    let mut b = a.join(&mut base, higher, 10)?;
    let initial = serde_json::to_vec(&a.group)?;
    let base_epochs = base.list("epochs/")?;
    let mut left = base.clone();
    let mut right = base.clone();
    a.group
        .remove_intent(b.group.device.clone(), Removal::default())?;
    b.group
        .remove_intent(a.group.device.clone(), Removal::default())?;
    a.housekeeping(&mut left, 20)?;
    b.housekeeping(&mut right, 20)?;
    b.join(&mut right, PrivateKeys::generate()?, 30)?;
    assert!(b.group.chain.winning.len() > a.group.chain.winning.len());

    for sources in [[&left, &right], [&right, &left]] {
        let mut view = base.clone();
        let mut reader: Group = serde_json::from_slice(&initial)?;
        for source in sources {
            for path in source.list("epochs/")? {
                if !base_epochs.contains(&path) {
                    copy(source, &mut view, &path)?;
                }
            }
            reader.refresh(&view)?;
        }
        assert_eq!(reader.chain.tip().unwrap().0, a.tip());
    }
    Ok(())
}

#[test]
fn dropped_join_is_reasserted_after_expiry_with_the_winning_key() -> Result<()> {
    let mut base = MemoryStore::default();
    let mut lower = PrivateKeys::generate()?;
    let mut higher = PrivateKeys::generate()?;
    if lower.public()?.id() > higher.public()?.id() {
        std::mem::swap(&mut lower, &mut higher);
    }
    let mut low = Peer::create(&mut base, lower)?;
    let mut high = low.join(&mut base, higher, 1)?;
    let removed = low.join(&mut base, PrivateKeys::generate()?, 2)?;
    high.refresh(&base)?;

    let mut left = base.clone();
    low.group
        .remove_intent(removed.group.device, Removal::default())?;
    low.housekeeping(&mut left, 3)?;
    let winner = low.tip().to_owned();
    let mut right = base;
    let mut newcomer = high.join(&mut right, PrivateKeys::generate()?, 3)?;
    newcomer.write(&mut right, 1, b"joined while partitioned")?;

    let epoch = low.group.chain.epoch(&winner).unwrap();
    copy(&left, &mut right, &epoch.path())?;
    assert!(high.refresh(&right)?);
    assert!(newcomer.refresh(&right)?);
    let after_expiry = 4 + INVITE_LIFETIME_MS + CLOCK_SKEW_MS;
    newcomer.group.check_redemption(after_expiry)?;
    assert!(!newcomer.group.can_push());
    high.housekeeping(&mut right, after_expiry)?;
    assert_eq!(high.group.chain.tip().unwrap().1.key, epoch.key);
    newcomer.refresh(&right)?;
    assert!(newcomer.group.can_push());
    let path = log_path(&newcomer.group.device, 1);
    let mut log = newcomer.group.protected(&newcomer.key, &mut right);
    assert!(log.get(&path)?.is_none());
    log.repair_own()?;
    assert_eq!(log.get(&path)?.unwrap(), b"joined while partitioned");
    Ok(())
}

#[test]
fn invite_replay_prefers_lowest_id_and_rejects_expired_or_removed_issuers() -> Result<()> {
    let mut store = MemoryStore::default();
    let mut founder = Peer::create(&mut store, PrivateKeys::generate()?)?;
    let payload = founder.invite(&mut store, 1)?;
    let code = payload.join_code()?;
    let a = Peer::begin_join(&mut store, payload, PrivateKeys::generate()?, 2)?;
    let b = Peer::begin_join(
        &mut store,
        InvitePayload::parse(&code)?,
        PrivateKeys::generate()?,
        2,
    )?;
    let invite_id = InvitePayload::parse(&code)?.invite_id;
    let invite_path = format!("invites/{invite_id}.bin");
    let saved_invite = store.get(&invite_path)?.unwrap();
    founder.housekeeping(&mut store, 3)?;
    let tip = founder.group.chain.tip().unwrap().1;
    let winner = std::cmp::min(&a.group.device, &b.group.device);
    let loser = std::cmp::max(&a.group.device, &b.group.device);
    assert!(tip.members.contains_key(winner));
    assert!(!tip.members.contains_key(loser));
    assert!(store.get(&invite_path)?.is_none());
    store.put(&invite_path, saved_invite)?;
    assert!(
        Group::join(
            &store,
            InvitePayload::parse(&code)?,
            &PrivateKeys::generate()?,
            "Again".into(),
            Platform::Desktop,
            4
        )
        .is_err()
    );
    founder.housekeeping(&mut store, 4)?;
    assert!(store.get(&invite_path)?.is_none());

    let expired = founder.invite(&mut store, 10)?;
    let expired_code = expired.join_code()?;
    let expired_path = format!("invites/{}.bin", expired.invite_id);
    let _claim = Peer::begin_join(&mut store, expired, PrivateKeys::generate()?, 11)?;
    let cutoff = 10 + INVITE_LIFETIME_MS + CLOCK_SKEW_MS;
    assert!(
        Group::join(
            &store,
            InvitePayload::parse(&expired_code)?,
            &PrivateKeys::generate()?,
            "Late".into(),
            Platform::Desktop,
            cutoff
        )
        .is_err()
    );
    let prior = founder.tip().to_owned();
    founder.housekeeping(&mut store, cutoff)?;
    assert_eq!(founder.tip(), prior);
    assert!(store.get(&expired_path)?.is_none());

    let mut issuer = founder.join(&mut store, PrivateKeys::generate()?, cutoff + 10)?;
    let payload = issuer.invite(&mut store, cutoff + 11)?;
    let code = payload.join_code()?;
    let path = format!("invites/{}.bin", payload.invite_id);
    let mut pending = Peer::begin_join(&mut store, payload, PrivateKeys::generate()?, cutoff + 12)?;
    founder
        .group
        .remove_intent(issuer.group.device.clone(), Removal::default())?;
    founder.group.apply_intents(
        &mut store,
        &founder.key,
        |_| Ok(Removal::default()),
        cutoff + 13,
    )?;
    assert!(
        Group::join(
            &store,
            InvitePayload::parse(&code)?,
            &PrivateKeys::generate()?,
            "Late".into(),
            Platform::Desktop,
            cutoff + 13
        )
        .is_err()
    );
    issuer.refresh(&store)?;
    issuer.housekeeping(&mut store, cutoff + 13)?;
    pending.refresh(&store)?;
    assert!(pending.group.check_redemption(cutoff + 13).is_err());
    founder.housekeeping(&mut store, cutoff + 13)?;
    assert!(store.get(&path)?.is_none());
    assert!(
        !founder
            .group
            .chain
            .tip()
            .unwrap()
            .1
            .members
            .contains_key(&pending.group.device)
    );
    Ok(())
}

#[test]
fn rotation_during_join_and_removed_writer_cutoff_with_forged_directory() -> Result<()> {
    let mut store = MemoryStore::default();
    let mut founder = Peer::create(&mut store, PrivateKeys::generate()?)?;
    let mut victim = founder.join(&mut store, PrivateKeys::generate()?, 2)?;
    victim.write(&mut store, 1, b"before removal")?;
    let payload = founder.invite(&mut store, 3)?;
    let mut pending = Peer::begin_join(&mut store, payload, PrivateKeys::generate()?, 4)?;
    let path = directory_path(&pending.group.device);
    let claim = store.get(&path)?.unwrap();
    assert!(
        victim
            .group
            .read_claim(&store, &victim.key, &path)?
            .is_none()
    );
    let forged_path = directory_path(&victim.group.device);
    store.put(&forged_path, claim.clone())?;
    assert!(
        founder
            .group
            .protected(&founder.key, &mut store)
            .get(&forged_path)?
            .is_none()
    );
    let (head, epoch) = founder.group.chain.tip().unwrap();
    let key = founder.group.key(epoch).unwrap();
    let forged = json!({
        "keys": founder.key.public()?,
        "directory": victim.group.directory(Choices::default(), Vec::new())
    });
    let header = Header {
        writer: victim.group.device.clone(),
        epoch: head.into(),
        ephemeral: None,
    };
    let bytes = crypto::seal(
        &founder.group.id,
        &forged_path,
        &founder.key,
        header.clone(),
        key,
        &forged,
    )?;
    store.put(&forged_path, bytes)?;
    assert!(
        founder
            .group
            .protected(&founder.key, &mut store)
            .get(&forged_path)?
            .is_none()
    );
    // Even a valid signature cannot substitute a different directory key.
    let bytes = crypto::seal(
        &founder.group.id,
        &forged_path,
        &victim.key,
        header,
        key,
        &forged,
    )?;
    store.put(&forged_path, bytes)?;
    assert!(
        founder
            .group
            .protected(&founder.key, &mut store)
            .get(&forged_path)?
            .is_none()
    );
    let mut bad = claim.clone();
    let last = bad.len() - 1;
    bad[last] ^= 1;
    store.put(&path, bad)?;
    founder.housekeeping(&mut store, 5)?;
    assert!(
        !founder
            .group
            .chain
            .tip()
            .unwrap()
            .1
            .members
            .contains_key(&pending.group.device)
    );
    store.put(&path, claim)?;

    let accepted_path = log_path(&victim.group.device, 1);
    let accepted_hash = crypto::hash(&store.get(&accepted_path)?.unwrap());
    founder.group.remove_intent(
        victim.group.device.clone(),
        Removal {
            cutoff: 1,
            files: [(accepted_path, accepted_hash)].into(),
        },
    )?;
    founder
        .group
        .apply_intents(&mut store, &founder.key, |_| Ok(Removal::default()), 6)?;
    let removal = founder.tip().to_owned();
    founder.housekeeping(&mut store, 7)?;
    // The signed epoch still carries a recipient package if the alias was
    // reordered or replaced by a conflicting branch.
    let key_path = format!(
        "keys/{}/{}.key",
        founder.group.chain.tip().unwrap().1.n,
        pending.group.device
    );
    store.put(&key_path, b"partial key package".to_vec())?;
    assert_ne!(founder.tip(), removal);
    founder.write(&mut store, 1, b"new epoch ciphertext")?;
    victim.write(&mut store, 2, b"after removal from stale view")?;
    pending.refresh(&store)?;
    victim.refresh(&store)?;
    assert!(pending.group.can_push());
    assert!(victim.group.removed());
    let new = log_path(&founder.group.device, 1);
    assert_eq!(
        pending
            .group
            .protected(&pending.key, &mut store)
            .get(&new)?
            .unwrap(),
        b"new epoch ciphertext"
    );
    assert!(
        victim
            .group
            .protected(&victim.key, &mut store)
            .get(&new)?
            .is_none()
    );
    assert_eq!(
        pending
            .group
            .protected(&pending.key, &mut store)
            .get(&log_path(&victim.group.device, 1))?
            .unwrap(),
        b"before removal"
    );
    assert!(
        pending
            .group
            .protected(&pending.key, &mut store)
            .get(&log_path(&victim.group.device, 2))?
            .is_none()
    );
    assert!(victim.write(&mut store, 3, b"rejected").is_err());
    Ok(())
}

#[test]
fn removal_rejects_same_path_rewrites_of_accepted_segments_and_snapshots() -> Result<()> {
    let mut store = MemoryStore::default();
    let mut founder = Peer::create(&mut store, PrivateKeys::generate()?)?;
    let victim = founder.join(&mut store, PrivateKeys::generate()?, 2)?;
    let origin = &victim.group.device;
    let record = |id: &str, time| {
        let mut record = Record::new(Kind::Setting, id.to_owned(), None, json!(time));
        record.hlc = Hlc {
            wall_ms: time,
            counter: 0,
            device_id: origin.clone(),
        };
        record
    };
    let original_snapshot = record("snapshot", 1);
    let original_segment = record("segment", 2);
    {
        let mut log = victim.group.protected(&victim.key, &mut store);
        super::log::write(&mut log, origin, 0, vec![original_snapshot.clone()])?;
        super::log::compact(&mut log, origin)?;
        super::log::write(&mut log, origin, 0, vec![original_segment.clone()])?;
        super::log::write_directory(
            &mut log,
            &victim.group.directory(Choices::default(), vec![]),
        )?;
    }
    let snapshot_path = format!("devices/{origin}/snap-1.bin");
    let segment_path = log_path(origin, 2);
    let snapshot = store.get(&snapshot_path)?.unwrap();
    let segment = store.get(&segment_path)?.unwrap();
    let mut positions = Default::default();
    let log = founder.group.protected(&founder.key, &mut store);
    assert!(
        super::log::read(&log, &mut positions)?
            == [original_snapshot.clone(), original_segment.clone()]
    );
    let accepted = positions[origin].accepted();
    assert_eq!(accepted.cutoff, 2);
    assert_eq!(accepted.files.len(), 2);
    assert_eq!(accepted.files[&snapshot_path], crypto::hash(&snapshot));
    assert_eq!(accepted.files[&segment_path], crypto::hash(&segment));
    founder.group.remove_intent(origin.clone(), accepted)?;
    founder.housekeeping(&mut store, 3)?;

    // The old local view can still make new authenticated bytes at either
    // path. Neither those rewrites nor unverified paths enter a fresh pull.
    let rewrite = serde_json::to_vec(&json!({"version":1,"records":[record("replacement", 999)]}))?;
    for (path, original, untouched) in [
        (&segment_path, &segment, &original_snapshot),
        (&snapshot_path, &snapshot, &original_segment),
    ] {
        victim
            .group
            .protected(&victim.key, &mut store)
            .put(path, rewrite.clone())?;
        let log = founder.group.protected(&founder.key, &mut store);
        assert!(log.get(path)?.is_none());
        assert!(log.get(&directory_path(origin))?.is_none());
        assert!(super::log::read(&log, &mut Default::default())? == [untouched.clone()]);
        store.put(path, original.clone())?;
    }
    victim
        .group
        .protected(&victim.key, &mut store)
        .put(&log_path(origin, 1), rewrite)?;
    let log = founder.group.protected(&founder.key, &mut store);
    assert!(log.get(&log_path(origin, 1))?.is_none());
    assert!(
        super::log::read(&log, &mut Default::default())? == [original_snapshot, original_segment]
    );
    Ok(())
}

#[test]
fn folder_ignores_conflict_names_and_retries_partial_out_of_order_logs() -> Result<()> {
    let tmp = TempFolder::new()?;
    let id = group_id();
    let mut store = FolderStore::create(tmp.path(), &id)?;
    let mut a = Peer::create(&mut store, PrivateKeys::generate()?)?;
    let mut b = a.join(&mut store, PrivateKeys::generate()?, 1)?;
    let record = |n| {
        let mut record = Record::new(Kind::Setting, format!("setting-{n}"), None, json!(n));
        record.hlc = Hlc {
            wall_ms: n,
            counter: 0,
            device_id: a.group.device.clone(),
        };
        record
    };
    let one = record(1);
    let two = record(2);
    {
        let mut log = a.group.protected(&a.key, &mut store);
        super::log::write(&mut log, &a.group.device, 0, vec![one.clone()])?;
        super::log::write(&mut log, &a.group.device, 0, vec![two.clone()])?;
    }
    let path = log_path(&a.group.device, 1);
    let intact = store.get(&path)?.unwrap();
    let root = tmp.group(&id);
    let directory = root.join("devices").join(&a.group.device);
    fs::write(directory.join(".interrupted.tmp"), &intact)?;
    fs::write(directory.join("seg-1 (conflicted copy).bin"), &intact)?;
    fs::write(directory.join("seg-03.bin"), &intact)?;
    fs::write(root.join(&path), &intact[..intact.len() / 2])?;
    assert_eq!(
        store.list(&format!("devices/{}/", a.group.device))?.len(),
        2
    );
    assert!(store.get("../outside")?.is_none());
    let mut cursors = Default::default();
    b.refresh(&store)?;
    let log = b.group.protected(&b.key, &mut store);
    assert!(super::log::read(&log, &mut cursors)? == vec![two]);
    assert_eq!(cursors[&a.group.device].through, 0);
    let snapshot_path = format!("devices/{}/snap-2.bin", a.group.device);
    store.put(&snapshot_path, b"partial snapshot".to_vec())?;
    super::log::compact(&mut a.group.protected(&a.key, &mut store), &a.group.device)?;
    assert!(store.get(&log_path(&a.group.device, 2))?.is_some());
    store.put(&path, intact)?;
    let log = b.group.protected(&b.key, &mut store);
    assert!(super::log::read(&log, &mut cursors)? == vec![one]);
    assert_eq!(cursors[&a.group.device].through, 2);
    assert!(super::log::read(&log, &mut cursors)?.is_empty());
    super::log::compact(&mut a.group.protected(&a.key, &mut store), &a.group.device)?;
    assert!(store.get(&path)?.is_none());
    assert!(store.get(&log_path(&a.group.device, 2))?.is_none());
    let log = b.group.protected(&b.key, &mut store);
    assert_eq!(super::log::read(&log, &mut Default::default())?.len(), 2);
    Ok(())
}

struct TestHost(PathBuf);

impl EngineHost for TestHost {
    fn open_db(&self) -> Result<Connection> {
        let db = Connection::open(&self.0)?;
        store::run_migrations(&db)?;
        Ok(db)
    }

    fn apply_secret(&self, db: &Connection, account: &str, creds: &mut imap::Creds) {
        self.load_sync_secret(db, account).unwrap().apply_to(creds);
    }

    fn store_secret(&self, db: &Connection, account: &str, secret: &Secrets) -> Result<()> {
        store::upsert_secret(db, account, &serde_json::to_string(secret)?)
    }

    fn load_sync_secret(&self, db: &Connection, id: &str) -> Result<Secrets> {
        Ok(store::load_secret(db, id)?
            .map(|secret| serde_json::from_str(&secret))
            .transpose()?
            .unwrap_or_default())
    }

    fn delete_secret(&self, db: &Connection, id: &str) -> Result<()> {
        store::delete_secret(db, id)
    }
}

fn engine(path: &Path) -> Result<Arc<Engine>> {
    Ok(Arc::new(Engine::new(Box::new(TestHost(path.to_owned())))?))
}

async fn invite(service: &SyncService) -> Result<SyncInvite> {
    let SyncReply::Invite(invitation) = service
        .request(SyncCommand::Invite {
            include_password: false,
        })
        .await?
    else {
        panic!("expected sync invite")
    };
    Ok(invitation)
}

async fn wait_for_status(
    service: &SyncService,
    condition: impl Fn(&SyncStatus) -> bool,
) -> Result<()> {
    let mut status = service.subscribe();
    tokio::time::timeout(Duration::from_secs(12), async {
        status.wait_for(condition).await.map(|_| ())
    })
    .await??;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runner_joins_syncs_every_category_persists_and_rotates() -> Result<()> {
    let tmp = TempFolder::new()?;
    let first_path = tmp.path().join("first.db");
    let first = engine(&first_path)?;
    let second = engine(&tmp.path().join("second.db"))?;
    let third = engine(&tmp.path().join("third.db"))?;
    let a = SyncService::start(&first, Platform::Desktop);
    let b = SyncService::start(&second, Platform::Desktop);
    let c = SyncService::start(&third, Platform::Desktop);
    let opts = Choices {
        passwords: true,
        appearance: true,
        pgp_own: true,
        ..Default::default()
    };
    for service in [&a, &b, &c] {
        service
            .request(SyncCommand::SetChoices {
                choices: opts.clone(),
                forwarding_device: None,
            })
            .await?;
    }
    let canary = "fictional-password-sync-canary";
    {
        let db = first.db.lock().unwrap();
        db.execute_batch("
            INSERT INTO accounts(id,email,display_name,config,prefs) VALUES
                ('mail','sender@example.test','Folder fixture','{\"host\":\"mail.example.test\"}','{\"signature\":\"Fixture signature\"}');
            INSERT INTO accounts(id,engine) VALUES('rss-fixture','rss');
            INSERT INTO subscriptions(id,account,url,title) VALUES('rss-feed','rss-fixture','https://example.test/feed','Fixture feed');
            INSERT INTO dav_accounts(id,server_url,username,display_name) VALUES('dav','https://dav.example.test','user','Fixture DAV');
            INSERT INTO dav_calendars(id,account,url,enabled) VALUES('cal','dav','/calendar/',0);
            INSERT INTO carddav_accounts(id,server,username) VALUES('card','https://card.example.test','user');
            INSERT INTO carddav_books(id,account,url,name,enabled) VALUES('book','card','/book/','Fixture book',0);
            INSERT INTO task_lists(id,title) VALUES('list','Fixture list');
            INSERT INTO tasks(id,list_id,title) VALUES('task','list','Fixture task');
            INSERT INTO events(id,title,start_at,end_at) VALUES('event','Fixture event',100,200);
            INSERT INTO openpgp_accounts VALUES('mail',1);
        ")?;
        first.host.store_secret(
            &db,
            "mail",
            &Secrets {
                password: canary.into(),
                ..Default::default()
            },
        )?;
        store::setting_set(&db, "tasks_enabled", &json!(true))?;
        store::setting_set(&db, "font_scale", &json!(118))?;
        store::set_rules(
            &db,
            vec![store::Rule {
                id: "fixture-rule".into(),
                mark_read: true,
                ..Default::default()
            }],
        )?;
        let key = keys::generate(&["sender@example.test".into()])?;
        let fingerprint = keys::fingerprint_hex(&key.primary_key);
        db.execute(
            "INSERT INTO openpgp_own_keys VALUES(?1,'mail',?2,1,1,0)",
            params![fingerprint, keys::binary_secret(&key)?.as_slice()],
        )?;
        db.execute(
            "INSERT INTO openpgp_peer_keys VALUES('sender@example.test',?1,?2,'imported',1,1,1)",
            params![fingerprint, keys::binary_public(&key.to_public_key())?],
        )?;
    }
    a.request(SyncCommand::Enable {
        target: super::SyncTarget::Folder(tmp.path().into()),
        device_name: "Fixture laptop".into(),
    })
    .await?;
    let original = a.status();
    assert!(original.enabled && original.last_sync_ms.is_some());
    let join = invite(&a).await?;
    b.request(SyncCommand::Join {
        target: Some(super::SyncTarget::Folder(tmp.path().into())),
        device_name: "Fixture desktop".into(),
        payload: InvitePayload::parse(&join.join_code)?,
    })
    .await?;
    assert!(b.status().waiting_for_confirmation);
    assert_eq!(b.status().waiting_for.as_deref(), Some("Fixture laptop"));
    let SyncReply::Devices { devices } = a.request(SyncCommand::Devices).await? else {
        panic!("expected devices")
    };
    assert!(
        devices
            .iter()
            .any(|d| d.pending && d.name == "Fixture desktop")
    );
    wait_for_status(&b, |status| {
        !status.waiting_for_confirmation && status.last_sync_ms.is_some()
    })
    .await?;
    let third_invite = invite(&a).await?;
    c.request(SyncCommand::Join {
        target: Some(super::SyncTarget::Folder(tmp.path().into())),
        device_name: "Fixture spare".into(),
        payload: third_invite.payload,
    })
    .await?;
    a.request(SyncCommand::Now).await?;
    c.request(SyncCommand::Now).await?;
    for peer in [&second, &third] {
        let db = peer.db.lock().unwrap();
        for (table, column, expected) in [
            ("accounts", "display_name", "Folder fixture"),
            ("subscriptions", "title", "Fixture feed"),
            ("dav_accounts", "display_name", "Fixture DAV"),
            ("dav_calendars", "enabled", "0"),
            ("carddav_books", "enabled", "0"),
            ("task_lists", "title", "Fixture list"),
            ("tasks", "title", "Fixture task"),
            ("events", "title", "Fixture event"),
            ("openpgp_accounts", "enabled", "1"),
            ("openpgp_peer_keys", "verified", "1"),
            ("openpgp_own_keys", "account_id", "sender@example.test"),
        ] {
            let matched: bool = db.query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE CAST({column} AS TEXT)=?1)"),
                [expected],
                |r| r.get(0),
            )?;
            assert!(matched, "missing {table}.{column} = {expected}");
        }
        let prefs: String = db.query_row("SELECT json_extract(prefs,'$.signature') FROM accounts WHERE email='sender@example.test'", [], |r| r.get(0))?;
        assert_eq!(prefs, "Fixture signature");
        assert_eq!(
            peer.host
                .load_sync_secret(&db, "sender@example.test")?
                .password,
            canary
        );
        assert_eq!(
            store::settings_get(&db, &["font_scale".into(), "tasks_enabled".into()])?,
            json!({"font_scale":118,"tasks_enabled":true})
        );
        assert_eq!(store::rules(&db)?[0].id, "fixture-rule");
    }

    let SyncReply::Accounts { accounts } = b.request(SyncCommand::AccountsDirectory).await? else {
        panic!("expected accounts directory")
    };
    assert!(
        accounts
            .iter()
            .any(|row| row.device_name == "Fixture laptop"
                && row.account.id == "sender@example.test")
    );

    let group = original.group_id.clone().unwrap();
    let raw = FolderStore::open(tmp.path(), &group)?;
    let device_id = c.status().device_id.unwrap();
    let first_id = original.device_id.unwrap();
    // Exercise the runner's compaction threshold under the first key.
    for n in 0..31 {
        let value = n % 2 == 1;
        store::setting_set(&first.db.lock().unwrap(), "tasks_enabled", &json!(value))?;
        a.request(SyncCommand::Now).await?;
    }
    let snapshot_path = raw
        .list(&format!("devices/{first_id}/snap-"))?
        .pop()
        .unwrap();
    let snapshot_before = raw.get(&snapshot_path)?.unwrap();
    a.request(SyncCommand::RemoveDevice {
        device_id: device_id.clone(),
    })
    .await?;
    assert_ne!(raw.get(&snapshot_path)?.unwrap(), snapshot_before);
    b.request(SyncCommand::Now).await?;
    assert!(c.request(SyncCommand::Now).await.is_err());
    assert!(c.status().removed);
    assert!(
        !raw.list("keys/")?
            .iter()
            .any(|path| path.starts_with("keys/3/") && path.ends_with(&format!("{device_id}.key")))
    );

    first.db.lock().unwrap().execute(
        "UPDATE tasks SET title='After rotation' WHERE id='task'",
        [],
    )?;
    // A database edit runs without an explicit request. The peer follows
    // the folder change and receives the rotated-key ciphertext.
    let prior = b.status().last_sync_ms;
    wait_for_status(&a, |s| s.last_sync_ms > prior).await?;
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let title: String = second
                .db
                .lock()
                .unwrap()
                .query_row("SELECT title FROM tasks WHERE id='task'", [], |r| r.get(0))
                .unwrap();
            if title == "After rotation" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await?;
    let stale: String =
        third
            .db
            .lock()
            .unwrap()
            .query_row("SELECT title FROM tasks WHERE id='task'", [], |r| r.get(0))?;
    assert_eq!(stale, "Fixture task");
    let mut directories = vec![tmp.group(&group)];
    while let Some(dir) = directories.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                directories.push(entry.path());
                continue;
            }
            let bytes = fs::read(entry.path())?;
            assert!(
                !bytes
                    .windows(canary.len())
                    .any(|part| part == canary.as_bytes())
            );
            assert!(
                !bytes
                    .windows(b"After rotation".len())
                    .any(|part| part == b"After rotation")
            );
        }
    }
    drop(a);
    drop(first);
    let restart = engine(&first_path)?;
    let resumed = SyncService::start(&restart, Platform::Desktop);
    wait_for_status(&resumed, |status| {
        status.enabled && status.last_sync_ms.is_some()
    })
    .await?;
    assert_eq!(
        resumed.status().device_id.as_deref(),
        Some(first_id.as_str())
    );
    assert!(resumed.status().last_error.is_none());
    resumed.request(SyncCommand::Disable).await?;
    assert!(!resumed.status().enabled);
    Ok(())
}

#[test]
fn settled_remover_survives_a_backdated_counter_removal() -> Result<()> {
    use super::membership::SETTLE_MS;
    let mut base = MemoryStore::default();
    let mut lower = PrivateKeys::generate()?;
    let mut higher = PrivateKeys::generate()?;
    if lower.public()?.id() > higher.public()?.id() {
        std::mem::swap(&mut lower, &mut higher);
    }
    // The removed device has the lower id, so it would win a plain tie-break.
    let mut honest = Peer::create(&mut base, higher)?;
    let mut attacker = honest.join(&mut base, lower, 10)?;
    let mut store = base.clone();
    honest
        .group
        .remove_intent(attacker.group.device.clone(), Removal::default())?;
    honest.housekeeping(&mut store, 20)?;
    let removal = honest.tip().to_owned();
    honest.group.chain.settle(20);
    honest.group.chain.settle(20 + SETTLE_MS);

    // Later, the removed device forks from its stale view.
    let mut forged = base.clone();
    attacker
        .group
        .remove_intent(honest.group.device.clone(), Removal::default())?;
    attacker.housekeeping(&mut forged, 30 + SETTLE_MS)?;
    for path in forged.list("epochs/")? {
        if store.get(&path)?.is_none() {
            copy(&forged, &mut store, &path)?;
        }
    }
    honest.refresh(&store)?;
    assert_eq!(honest.tip(), removal);
    assert!(honest.group.can_push());
    Ok(())
}

#[test]
fn writer_can_republish_its_slot_after_its_branch_was_vetoed() -> Result<()> {
    let mut base = MemoryStore::default();
    let mut founder = Peer::create(&mut base, PrivateKeys::generate()?)?;
    let mut b = founder.join(&mut base, PrivateKeys::generate()?, 1)?;
    let mut c = founder.join(&mut base, PrivateKeys::generate()?, 2)?;
    let d = founder.join(&mut base, PrivateKeys::generate()?, 3)?;
    let e = founder.join(&mut base, PrivateKeys::generate()?, 4)?;
    b.refresh(&base)?;
    c.refresh(&base)?;
    let remove = |peer: &mut Peer, store: &mut MemoryStore, device: &str| -> Result<()> {
        peer.refresh(store)?;
        peer.group
            .remove_intent(device.to_owned(), Removal::default())?;
        peer.housekeeping(store, 5)
    };

    // C and then the founder change membership on one side of a partition...
    let mut left = base.clone();
    remove(&mut c, &mut left, &d.group.device)?;
    remove(&mut founder, &mut left, &e.group.device)?;
    let vetoed = founder.group.chain.epoch(founder.tip()).unwrap().path();

    // ...while B removes C on the other, which vetoes C's branch.
    let mut right = base.clone();
    remove(&mut b, &mut right, &c.group.device)?;
    for path in left.list("epochs/")? {
        if right.get(&path)?.is_none() {
            copy(&left, &mut right, &path)?;
        }
    }
    founder.refresh(&right)?;
    assert_eq!(founder.tip(), b.tip());

    // The founder's next epoch lands on the slot its vetoed epoch holds.
    remove(&mut founder, &mut right, &e.group.device)?;
    let tip = founder.group.chain.epoch(founder.tip()).unwrap();
    assert_eq!(tip.path(), vetoed);
    assert!(tip.removed.contains_key(&e.group.device));
    b.refresh(&right)?;
    assert_eq!(b.tip(), founder.tip());
    Ok(())
}

#[test]
fn compacted_snapshot_is_accepted_when_its_writer_is_removed() -> Result<()> {
    let mut store = MemoryStore::default();
    let mut founder = Peer::create(&mut store, PrivateKeys::generate()?)?;
    let victim = founder.join(&mut store, PrivateKeys::generate()?, 2)?;
    let origin = &victim.group.device;
    let record = |id: &str, time| {
        let mut record = Record::new(Kind::Setting, id.to_owned(), None, json!(time));
        record.hlc = Hlc {
            wall_ms: time,
            counter: 0,
            device_id: origin.clone(),
        };
        record
    };
    {
        let mut log = victim.group.protected(&victim.key, &mut store);
        super::log::write(&mut log, origin, 0, vec![record("one", 1)])?;
        super::log::write(&mut log, origin, 0, vec![record("two", 2)])?;
    }
    let mut positions = Default::default();
    super::log::read(
        &founder.group.protected(&founder.key, &mut store),
        &mut positions,
    )?;
    super::log::compact(&mut victim.group.protected(&victim.key, &mut store), origin)?;
    let snapshot = format!("devices/{origin}/snap-2.bin");
    assert!(store.get(&snapshot)?.is_some());
    assert!(
        super::log::read(
            &founder.group.protected(&founder.key, &mut store),
            &mut positions
        )?
        .is_empty()
    );
    let accepted = positions[origin].accepted();
    assert_eq!(
        accepted.files.keys().collect::<Vec<_>>(),
        [&snapshot],
        "segments deleted by compaction are dropped"
    );
    founder.group.remove_intent(origin.clone(), accepted)?;
    founder.housekeeping(&mut store, 3)?;
    let replayed = super::log::read(
        &founder.group.protected(&founder.key, &mut store),
        &mut Default::default(),
    )?;
    assert_eq!(replayed.len(), 2);
    Ok(())
}

#[test]
fn invites_tolerate_clock_skew_between_devices() -> Result<()> {
    let mut store = MemoryStore::default();
    let mut founder = Peer::create(&mut store, PrivateKeys::generate()?)?;
    let mut other = founder.join(&mut store, PrivateKeys::generate()?, 1)?;
    // The joiner's clock runs a minute behind the inviter's.
    let payload = founder.invite(&mut store, 100_000)?;
    let path = format!("invites/{}.bin", payload.invite_id);
    let joiner = Peer::begin_join(&mut store, payload, PrivateKeys::generate()?, 40_000)?;
    // A member whose clock runs ahead must not delete a live invite.
    other.refresh(&store)?;
    other.housekeeping(&mut store, 100_000 + INVITE_LIFETIME_MS + CLOCK_SKEW_MS)?;
    assert!(store.get(&path)?.is_some());
    founder.housekeeping(&mut store, 100_002)?;
    let mut joiner = joiner;
    joiner.refresh(&store)?;
    assert!(joiner.group.can_push());
    Ok(())
}
