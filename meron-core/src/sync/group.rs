use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use ring::signature::KeyPair;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    Choices, DeviceDirectory, Platform, Store,
    crypto::{self, File, Header, Key, PrivateKeys, PublicKeys},
    folder,
    membership::{
        CLOCK_SKEW_MS, Chain, Change, Epoch, Grant, INVITE_LIFETIME_MS, Keyring, Removal,
        SignedGrant,
    },
};

/// The QR payload and the join code carry the same information. A folder is
/// selected independently by each device.
#[derive(Deserialize, Serialize)]
pub struct InvitePayload {
    pub location: StoreLocation,
    pub group_id: String,
    pub invite_id: String,
    pub secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StoreLocation {
    Folder,
    #[serde(rename = "webdav")]
    WebDav {
        url: String,
        username: String,
    },
}

impl InvitePayload {
    pub fn join_code(&self) -> Result<String> {
        self.validate()?;
        Ok(format!(
            "meron1-{}",
            crypto::encode(&serde_json::to_vec(self)?)
        ))
    }

    pub fn parse(code: &str) -> Result<Self> {
        let text = code
            .trim()
            .strip_prefix("meron1-")
            .context("invalid sync join code")?;
        ensure!(text.len() <= 16_384, "sync join code is too long");
        let value: Self = serde_json::from_slice(&crypto::decode(text)?)
            .map_err(|_| anyhow::anyhow!("invalid sync join code payload"))?;
        value.validate()?;
        Ok(value)
    }

    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            folder::id(&self.group_id, 32) && folder::id(&self.invite_id, 32),
            "invalid sync group or invite id"
        );
        self.key()?;
        Ok(())
    }

    fn key(&self) -> Result<Key> {
        let secret = Zeroizing::new(crypto::decode(&self.secret)?);
        ensure!(secret.len() == 16, "invalid sync invite secret");
        crypto::derive(
            &secret,
            format!("invite/{}/{}", self.group_id, self.invite_id).as_bytes(),
        )
    }
}

#[derive(Serialize, Deserialize)]
struct InviteFile {
    metadata: String,
    sealed: String,
}

#[derive(Serialize, Deserialize)]
struct InviteBody {
    inviter: PublicKeys,
    inviter_name: String,
    keys: Keyring,
    membership_key: Key,
    metadata_hash: String,
    grant: SignedGrant,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Claim {
    keys: PublicKeys,
    grant: SignedGrant,
    proof: Vec<u8>,
}

impl Claim {
    fn proof_data(&self, group: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            "meron-sync/claim/v1",
            group,
            &self.keys,
            &self.grant,
        ))?)
    }
}

#[derive(Serialize, Deserialize)]
struct Redemption {
    claim: Claim,
    inviter_name: String,
}

#[derive(Serialize, Deserialize)]
enum Intent {
    Join { claim: Claim, confirmed_ms: u64 },
    Remove { device: String, first: Removal },
}

#[derive(Serialize, Deserialize)]
pub(super) struct Group {
    pub id: String,
    pub device: String,
    pub name: String,
    pub platform: Platform,
    root: String,
    membership_key: Key,
    pub chain: Chain,
    keys: Keyring,
    redemption: Option<Redemption>,
    invites: BTreeMap<String, u64>,
    intents: Vec<Intent>,
}

impl Group {
    pub fn create(
        store: &mut impl Store,
        id: String,
        identity: &PrivateKeys,
        name: String,
        platform: Platform,
    ) -> Result<Self> {
        let public = identity.public()?;
        let device = public.id();
        let key = crypto::random()?;
        let membership_key = crypto::derive(&key, b"membership")?;
        let key_id = crypto::hash(&key);
        let mut chain = Chain::default();
        let keys = BTreeMap::from([(key_id.clone(), key)]);
        let epoch = Epoch {
            n: 0,
            writer: device.clone(),
            parent: None,
            key: key_id,
            members: BTreeMap::from([(device.clone(), public)]),
            removed: BTreeMap::new(),
            change: Change::Genesis,
        };
        let root = chain.publish(store, &id, identity, &membership_key, epoch, &keys)?;
        Ok(Self {
            id,
            device,
            name,
            platform,
            root,
            membership_key,
            chain,
            keys,
            redemption: None,
            invites: BTreeMap::new(),
            intents: Vec::new(),
        })
    }

    pub fn join(
        store: &impl Store,
        payload: InvitePayload,
        identity: &PrivateKeys,
        name: String,
        platform: Platform,
        now: u64,
    ) -> Result<Self> {
        payload.validate()?;
        let path = invite_path(&payload.invite_id);
        let bytes = store.get(&path)?.context("sync invite is unavailable")?;
        let file: InviteFile =
            serde_json::from_slice(&bytes).context("sync invite has not arrived intact")?;
        let key = Zeroizing::new(payload.key()?);
        let ciphertext = crypto::decode(&file.sealed)?;
        let sealed = File::parse(&ciphertext)?;
        let body: InviteBody = sealed.open(&payload.group_id, &path, &key)?;
        let grant = &body.grant.grant;
        sealed.verify(&payload.group_id, &path, &body.inviter)?;
        body.grant.verify(&payload.group_id, &body.inviter)?;
        ensure!(
            sealed.header.writer == grant.inviter
                && sealed.header.epoch == grant.pin
                && grant.invite == payload.invite_id
                && body.metadata_hash == crypto::hash(&crypto::decode(&file.metadata)?),
            "invalid sync invite"
        );
        ensure!(grant.valid_at(now), "sync invite has expired");
        let mut chain = Chain::default();
        chain.refresh(store, &payload.group_id, &body.membership_key, None)?;
        let root = chain.trust_pin(&grant.pin, &body.inviter)?;
        ensure!(
            chain
                .tip()
                .is_some_and(|(_, epoch)| epoch.members.contains_key(&grant.inviter)),
            "sync inviter was removed"
        );
        ensure!(
            !chain.used_invite(&payload.invite_id),
            "sync invite was already redeemed"
        );
        ensure!(
            body.keys.iter().all(|(id, key)| *id == crypto::hash(key))
                && chain
                    .ancestors(&grant.pin)
                    .all(|hash| body.keys.contains_key(&chain.epochs[hash].epoch.key)),
            "invalid sync invite keyring"
        );
        let public = identity.public()?;
        let device = public.id();
        let mut claim = Claim {
            keys: public,
            grant: body.grant,
            proof: Vec::new(),
        };
        let signer = crypto::signer(&crypto::derive(&*key, b"claim signing")?)?;
        ensure!(
            signer.public_key().as_ref() == claim.grant.grant.claim_signing,
            "wrong sync invite secret"
        );
        claim.proof = signer
            .sign(&claim.proof_data(&payload.group_id)?)
            .as_ref()
            .to_vec();
        Ok(Self {
            id: payload.group_id,
            device,
            name,
            platform,
            root,
            membership_key: body.membership_key,
            chain,
            keys: body.keys,
            redemption: Some(Redemption {
                claim,
                inviter_name: body.inviter_name,
            }),
            invites: BTreeMap::new(),
            intents: Vec::new(),
        })
    }

    pub fn refresh(&mut self, store: &impl Store) -> Result<bool> {
        let previous = self.chain.winning.clone();
        self.chain
            .refresh(store, &self.id, &self.membership_key, Some(&self.root))?;
        Ok(!self.chain.winning.starts_with(&previous))
    }

    pub fn load_keys(&mut self, store: &impl Store, identity: &PrivateKeys) -> Result<()> {
        self.chain
            .load_keys(store, &self.id, identity, &self.device, &mut self.keys)
    }

    pub fn active(&self) -> bool {
        self.chain
            .tip()
            .is_some_and(|(_, epoch)| epoch.members.contains_key(&self.device))
    }

    pub fn can_push(&self) -> bool {
        self.chain.tip().is_some_and(|(_, epoch)| {
            epoch.members.contains_key(&self.device) && self.keys.contains_key(&epoch.key)
        })
    }

    pub fn removed(&self) -> bool {
        self.chain
            .tip()
            .is_some_and(|(_, epoch)| epoch.removed.contains_key(&self.device))
    }

    pub fn has_pending_exchange(&self, now: u64) -> bool {
        self.invites
            .values()
            .any(|&expiry| now < expiry.saturating_add(CLOCK_SKEW_MS))
            || self
                .waiting_for()
                .is_some_and(|_| self.check_redemption(now).is_ok())
    }

    pub fn waiting_for(&self) -> Option<&str> {
        if self.active() || self.removed() {
            return None;
        }
        self.redemption.as_ref().map(|r| r.inviter_name.as_str())
    }

    pub fn check_redemption(&self, now: u64) -> Result<()> {
        if self.active() || self.removed() {
            return Ok(());
        }
        let Some(redemption) = &self.redemption else {
            return Ok(());
        };
        let grant = &redemption.claim.grant.grant;
        let (_, tip) = self.chain.tip().context("sync membership unavailable")?;
        ensure!(
            tip.members.contains_key(&grant.inviter),
            "sync inviter was removed"
        );
        ensure!(
            !self.chain.used_invite(&grant.invite),
            "sync invite was redeemed by another device"
        );
        // If our confirmation was published on a losing branch, the inviter
        // can still reassert it after the original grant has expired.
        ensure!(
            grant.valid_at(now)
                || self.chain.epochs.values().any(|entry| {
                    matches!(&entry.epoch.change, Change::Join { device, grant: added, .. }
                if device == &self.device && added.grant.invite == grant.invite)
                }),
            "sync invite has expired"
        );
        Ok(())
    }

    pub fn prepare_invite(&mut self, now: u64) -> Result<(InvitePayload, Grant)> {
        ensure!(self.can_push(), "sync device is not ready to invite");
        let (pin, _) = self.chain.tip().context("sync membership unavailable")?;
        let invite = uuid::Uuid::new_v4().simple().to_string();
        let payload = InvitePayload {
            location: StoreLocation::Folder,
            password: None,
            group_id: self.id.clone(),
            invite_id: invite.clone(),
            secret: crypto::encode(&crypto::random::<16>()?),
        };
        let grant = Grant {
            invite: invite.clone(),
            inviter: self.device.clone(),
            pin: pin.into(),
            claim_signing: crypto::signer(&crypto::derive(&payload.key()?, b"claim signing")?)?
                .public_key()
                .as_ref()
                .try_into()?,
            issued_ms: now,
            expires_ms: now
                .checked_add(INVITE_LIFETIME_MS)
                .context("sync invite clock overflow")?,
        };
        self.invites.insert(invite, grant.expires_ms);
        Ok((payload, grant))
    }

    pub fn publish_invite(
        &self,
        store: &mut impl Store,
        identity: &PrivateKeys,
        payload: &InvitePayload,
        grant: Grant,
    ) -> Result<()> {
        let path = invite_path(&grant.invite);
        let key = Zeroizing::new(payload.key()?);
        let header = Header {
            ephemeral: None,
            writer: self.device.clone(),
            epoch: grant.pin.clone(),
        };
        let grant = SignedGrant::new(&self.id, grant, identity)?;
        let metadata = crypto::seal(
            &self.id,
            &path,
            identity,
            header.clone(),
            &self.membership_key,
            &grant,
        )?;
        let body = InviteBody {
            inviter: identity.public()?,
            inviter_name: self.name.clone(),
            keys: self.chain.winning_keys(&self.keys)?,
            membership_key: self.membership_key,
            metadata_hash: crypto::hash(&metadata),
            grant,
        };
        let sealed = crypto::seal(&self.id, &path, identity, header, &key, &body)?;
        store.put(
            &path,
            serde_json::to_vec(&InviteFile {
                metadata: crypto::encode(&metadata),
                sealed: crypto::encode(&sealed),
            })?,
        )
    }

    pub fn remove_intent(&mut self, device: String, first: Removal) -> Result<()> {
        let (_, tip) = self.chain.tip().context("sync membership unavailable")?;
        ensure!(
            self.can_push(),
            "sync device is not ready to change membership"
        );
        ensure!(device != self.device, "use sync.disable for this device");
        ensure!(tip.members.contains_key(&device), "unknown sync device");
        if !self
            .intents
            .iter()
            .any(|i| matches!(i, Intent::Remove { device: id, .. } if id == &device))
        {
            self.intents.push(Intent::Remove { device, first });
        }
        Ok(())
    }

    pub fn stage_invites(
        &mut self,
        store: &mut impl Store,
        identity: &PrivateKeys,
        now: u64,
    ) -> Result<()> {
        if !self.can_push() {
            return Ok(());
        }
        let (_, tip) = self.chain.tip().context("sync membership unavailable")?;
        let mut pending = BTreeMap::new();
        let mut inspected = false;
        let mut invites = self.invites.clone();
        invites.retain(|_, expiry| now < expiry.saturating_add(CLOCK_SKEW_MS));
        for path in store.list("invites/")? {
            let Some(id) = folder::invite_path(&path) else {
                continue;
            };
            let Some(bytes) = store.get(&path)? else {
                continue;
            };
            let Ok(signed_grant) = self.read_invite_metadata(&path, id, &bytes) else {
                continue;
            };
            let grant = &signed_grant.grant;
            if grant.expired_for(&self.device, now)
                || !tip.members.contains_key(&grant.inviter)
                || self.chain.used_invite(id)
            {
                store.delete(&path)?;
                invites.remove(id);
                continue;
            }
            if grant.inviter != self.device
                || !grant.valid_at(now)
                || self.intents.iter().any(
                    |i| matches!(i, Intent::Join { claim, .. } if claim.grant.grant.invite == id),
                )
            {
                continue;
            }
            if !inspected {
                for device_path in store.list("devices/")? {
                    let Some((device, "device.bin")) = folder::device_path(&device_path) else {
                        continue;
                    };
                    if tip.members.contains_key(device) || tip.removed.contains_key(device) {
                        continue;
                    }
                    if let Some((claim, _)) = self.read_claim(store, identity, &device_path)? {
                        pending
                            .entry(claim.grant.grant.invite.clone())
                            .or_insert_with(Vec::new)
                            .push(claim);
                    }
                }
                inspected = true;
            }
            let winner = pending
                .get(id)
                .into_iter()
                .flatten()
                .filter(|claim| claim.grant.signature_bytes() == signed_grant.signature_bytes())
                .min_by_key(|claim| claim.keys.id());
            if let Some(claim) = winner {
                self.intents.push(Intent::Join {
                    claim: claim.clone(),
                    confirmed_ms: now,
                });
            }
        }
        self.invites = invites;
        Ok(())
    }

    fn read_invite_metadata(&self, path: &str, id: &str, bytes: &[u8]) -> Result<SignedGrant> {
        let invite: InviteFile = serde_json::from_slice(bytes)?;
        let metadata = crypto::decode(&invite.metadata)?;
        let file = File::parse(&metadata)?;
        let epoch = self
            .chain
            .epoch(&file.header.epoch)
            .context("unknown invite epoch")?;
        let inviter = epoch
            .members
            .get(&file.header.writer)
            .context("unknown sync inviter")?;
        file.verify(&self.id, path, inviter)?;
        let grant: SignedGrant = file.open(&self.id, path, &self.membership_key)?;
        grant.verify(&self.id, inviter)?;
        ensure!(
            grant.grant.invite == id && grant.grant.pin == file.header.epoch,
            "wrong sync invite metadata"
        );
        Ok(grant)
    }

    pub fn apply_intents(
        &mut self,
        store: &mut impl Store,
        identity: &PrivateKeys,
        accepted_files: impl Fn(&str) -> Result<Removal>,
        now: u64,
    ) -> Result<()> {
        for intent in &self.intents {
            if !self.can_push() {
                break;
            }
            let (parent, tip) = self.chain.tip().context("sync membership unavailable")?;
            let mut keyring = self.chain.winning_keys(&self.keys)?;
            let epoch = match intent {
                Intent::Join {
                    claim,
                    confirmed_ms,
                } => {
                    let device = claim.keys.id();
                    let grant = &claim.grant.grant;
                    if tip.members.contains_key(&device)
                        || tip.removed.contains_key(&device)
                        || self.chain.used_invite(&grant.invite)
                    {
                        continue;
                    }
                    if !grant.valid_at(now) && !self.chain.epochs.values().any(|entry| {
                        matches!(&entry.epoch.change, Change::Join { device: added, grant: old, .. }
                            if added == &device && old.grant.invite == grant.invite)
                    }) {
                        continue;
                    }
                    let mut epoch = tip.child(
                        parent.into(),
                        self.device.clone(),
                        Change::Join {
                            device: device.clone(),
                            grant: claim.grant.clone(),
                            confirmed_ms: *confirmed_ms,
                        },
                    )?;
                    epoch.members.insert(device, claim.keys.clone());
                    epoch
                }
                Intent::Remove { device, first } => {
                    if !tip.members.contains_key(device) {
                        continue;
                    }
                    let previously_removed = self.chain.epochs.values().any(|entry| {
                        entry.epoch.writer == self.device
                            && matches!(&entry.epoch.change, Change::Remove { device: removed, .. } if removed == device)
                    });
                    let accepted = if previously_removed {
                        accepted_files(device)?
                    } else {
                        first.clone()
                    };
                    let mut epoch = tip.child(
                        parent.into(),
                        self.device.clone(),
                        Change::Remove {
                            device: device.clone(),
                            accepted: accepted.clone(),
                        },
                    )?;
                    let key = crypto::random()?;
                    epoch.key = crypto::hash(&key);
                    epoch.members.remove(device);
                    epoch.removed.insert(device.clone(), accepted);
                    keyring.insert(epoch.key.clone(), key);
                    epoch
                }
            };
            self.chain.publish(
                store,
                &self.id,
                identity,
                &self.membership_key,
                epoch,
                &keyring,
            )?;
            self.keys.extend(keyring);
        }
        Ok(())
    }

    pub fn cleanup_invites(&mut self, store: &mut impl Store) -> Result<()> {
        for intent in &self.intents {
            if let Intent::Join { claim, .. } = intent
                && self.chain.used_invite(&claim.grant.grant.invite)
            {
                store.delete(&invite_path(&claim.grant.grant.invite))?;
                self.invites.remove(&claim.grant.grant.invite);
            }
        }
        Ok(())
    }

    pub fn key(&self, epoch: &Epoch) -> Option<&Key> {
        self.keys.get(&epoch.key)
    }

    pub fn publish_claim(
        &self,
        store: &mut impl Store,
        identity: &PrivateKeys,
        directory: &DeviceDirectory,
    ) -> Result<()> {
        let Some(redemption) = &self.redemption else {
            return Ok(());
        };
        let grant = &redemption.claim.grant.grant;
        let path = format!("devices/{}/device.bin", self.device);
        let epoch = self
            .chain
            .epoch(&grant.pin)
            .context("missing sync invite pin")?;
        let inviter = epoch
            .members
            .get(&grant.inviter)
            .context("missing pinned inviter")?;
        // A joiner may know only retired group keys. Seal the pending profile
        // to the inviter so its name and choices do not leak to removed peers.
        if let Some(bytes) = store.get(&path)?
            && let Ok(file) = File::parse(&bytes)
            && file.header.epoch == grant.pin
            && file.header.writer == self.device
            && file.header.ephemeral.is_some()
            && file.verify(&self.id, &path, &redemption.claim.keys).is_ok()
        {
            return Ok(());
        }
        let header = Header {
            ephemeral: None,
            writer: self.device.clone(),
            epoch: grant.pin.clone(),
        };
        let bytes = crypto::seal_box(
            &self.id,
            &path,
            identity,
            header,
            inviter,
            &(&redemption.claim, directory),
        )?;
        store.put(&path, bytes)
    }

    pub fn read_claim(
        &self,
        store: &impl Store,
        identity: &PrivateKeys,
        path: &str,
    ) -> Result<Option<(Claim, DeviceDirectory)>> {
        Ok(store
            .get(path)?
            .and_then(|bytes| self.decode_claim(identity, path, &bytes).ok()))
    }

    fn decode_claim(
        &self,
        identity: &PrivateKeys,
        path: &str,
        bytes: &[u8],
    ) -> Result<(Claim, DeviceDirectory)> {
        let (device, "device.bin") =
            folder::device_path(path).context("invalid sync device claim")?
        else {
            anyhow::bail!("invalid sync device claim path")
        };
        let file = File::parse(bytes)?;
        let epoch = self
            .chain
            .epoch(&file.header.epoch)
            .context("unknown sync claim epoch")?;
        let (claim, directory): (Claim, DeviceDirectory) =
            crypto::open_sealed(&self.id, path, identity, &file)?;
        let grant = &claim.grant.grant;
        ensure!(
            file.header.writer == device
                && claim.keys.id() == device
                && directory.device_id == device
                && grant.pin == file.header.epoch
                && grant.inviter == self.device
                && crypto::valid_agreement(&claim.keys),
            "invalid sync device claim"
        );
        let inviter = epoch
            .members
            .get(&grant.inviter)
            .context("unknown sync inviter")?;
        claim.grant.verify(&self.id, inviter)?;
        crypto::verify_signature(
            &grant.claim_signing,
            &claim.proof_data(&self.id)?,
            &claim.proof,
        )?;
        file.verify(&self.id, path, &claim.keys)?;
        Ok((claim, directory))
    }

    pub fn claim_pending(&self, claim: &Claim, now: u64) -> bool {
        let grant = &claim.grant.grant;
        let device = claim.keys.id();
        grant.valid_at(now)
            && !self.chain.used_invite(&grant.invite)
            && self.chain.tip().is_some_and(|(_, tip)| {
                tip.members.contains_key(&grant.inviter) && !tip.removed.contains_key(&device)
            })
    }

    pub fn directory(
        &self,
        choices: Choices,
        accounts: Vec<super::AccountDirectoryEntry>,
    ) -> DeviceDirectory {
        DeviceDirectory {
            device_id: self.device.clone(),
            platform: self.platform,
            choices,
            accounts,
            name: self.name.clone(),
        }
    }
}

fn invite_path(id: &str) -> String {
    format!("invites/{id}.bin")
}
