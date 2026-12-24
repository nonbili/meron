//! Work owed besides receiving: the contacts and groups Signal keeps for the
//! account, names, fresh keys, and repairing conversations that stopped
//! decrypting.

use anyhow::{Context, Result, bail};
use libsignal_service::ServiceIdExt;
use libsignal_service::content::{
    ContentBody, DataMessage, GroupContextV2, NullMessage, SyncMessage,
};
use libsignal_service::prelude::{ProfileKey, ProtobufMessage};
use libsignal_service::proto::account_record::pinned_conversation::Identifier as Pinned;
use libsignal_service::proto::storage_record::Record;
use libsignal_service::proto::{ContactRecord, GroupV2Record};
use libsignal_service::protocol::{Aci, DeviceId, ServiceId, SessionStore};
use libsignal_service::session_store::SessionStoreExt;
use std::collections::{BTreeMap, BTreeSet};

use super::Shared;
use super::account::{
    self, ACCEPTED, ASKED, Account, BLOCKED, BY_NUMBER, GROUPS, Group, PROFILE_KEYS, RESETS, SENT,
    STORAGE, TIMERS, Timer,
};
use super::convert::{
    Fetched, aci, capabilities, direct, group_id, job, message_ref, parse_ref, set_blocked,
};
use super::files;
use super::keys::{Identity, Keys};
use super::network::{Recipient, Records, SendError};
use super::send::identity_notices;
use crate::chat::adapter::{ChangeBatch, Picture, RecoveryJob, Sink};
use crate::chat::model::*;
use crate::chat::runtime::now_ms;
use crate::chat::store::{ChatStore, PrivateWrite};

/// Starting over with a device costs it a key, so not for every message of a
/// burst that can't be read.
const RESET_EVERY: i64 = 60 * 60 * 1000;
/// How often to send somebody the same message because they can't read it.
const RESENDS: u8 = 3;
/// And for how long after sending it.
const RESEND_FOR: i64 = 24 * 60 * 60 * 1000;

pub(super) fn storage_job() -> RecoveryJob {
    job("storage".into(), [])
}

pub(super) fn keys_job() -> RecoveryJob {
    job("keys".into(), [])
}

pub(super) fn group_job(id: &str, master_key: &[u8]) -> RecoveryJob {
    job(id.to_string(), master_key)
}

pub(super) fn profile_job(aci: &str) -> RecoveryJob {
    job(format!("profile:{aci}"), [])
}

/// Start over with a device whose messages can't be decrypted.
pub(super) fn reset_job(aci: &str, device: DeviceId) -> RecoveryJob {
    job(format!("reset:{aci}:{}", u8::from(device)), [])
}

/// Ask for a group message that came without its key.
pub(super) fn ask_job(aci: &str, device: DeviceId, sent: u64) -> RecoveryJob {
    job(format!("ask:{aci}:{}:{sent}", u8::from(device)), [])
}

/// Tell those in a group that this account has left it.
pub(super) fn left_job(
    id: &str,
    change: &GroupContextV2,
    members: &[String],
) -> Result<RecoveryJob> {
    let payload = serde_json::to_vec(&(change.encode_to_vec(), members))?;
    Ok(job(format!("left:{id}"), payload))
}

/// Send `aci` one of our messages again, which they couldn't decrypt.
pub(super) fn resend_job(aci: &str, sent: u64) -> RecoveryJob {
    job(format!("resend:{aci}:{sent}"), [])
}

impl Shared {
    pub(super) async fn recover(&self, job: RecoveryJob, sink: Sink) -> Result<()> {
        let link = self.link()?;
        let direct = |identity, own| Keys::direct(self.store.clone(), identity, Some(own));
        let mut batch = ChangeBatch::default();
        let (kind, name) = job.key.split_once(':').unwrap_or((&job.key, ""));
        // Everything below may change what a message being received also reads.
        let _turn = self.store.private_turn.clone().lock_owned().await;
        let account = self.account()?;
        match kind {
            "storage" => {
                let me = account.me();
                // An earlier Meron didn't look at all there is.
                let known = match account.typing_indicators {
                    Some(_) => account::load(&self.store, STORAGE, "version")?,
                    None => None,
                };
                if let Some(key) = account.storage_key()
                    && let Some(records) = link.records(key, known).await?
                {
                    batch = apply_records(&self.store, account, records)?;
                }
                // Those records may lack the user's own name, or be out of
                // reach.
                if account::is_nameless(&self.store, &me)? {
                    batch.jobs.push(profile_job(&me));
                }
                for (id, _) in self.store.private_all(GROUPS)? {
                    if self.store.private(ASKED, &id)?.is_none()
                        && let Some(group) = Group::load(&self.store, &id)?
                    {
                        batch.jobs.push(group_job(&id, &group.master_key));
                    }
                }
            }
            "keys" => {
                let aci = direct(Identity::Aci, account.own_aci()?);
                let pni = direct(Identity::Pni, account.own_pni()?);
                link.refresh_keys(aci, pni).await?;
                let old = |at: &str| at.parse().is_ok_and(|at: i64| now_ms() - at > RESEND_FOR);
                for (at, _) in self.store.private_all(SENT)? {
                    if old(&at) {
                        batch.private.push(account::write::<()>(SENT, &at, None)?);
                    }
                }
            }
            "group" => {
                let found = link.group(&job.payload).await?;
                batch = fetched_group(&self.store, &account, &job.payload, found)?.batch;
            }
            "profile" => {
                let id = Aci::parse_from_service_id_string(name).context("not an account id")?;
                let key = match name == account.me() {
                    true => Some(ProfileKey::create(account.profile_key)),
                    false => account::profile_key(&self.store, name)?,
                };
                if let Some(key) = key
                    && let Some(name_) = link.name(id, key).await?
                    && account::is_nameless(&self.store, name)?
                {
                    let found = account::write::<()>(account::LOOKED_UP, name, None)?;
                    batch.private.push(found);
                    batch.changes.push(Change::Actor(ActorPatch {
                        name: Some(name_),
                        ..ActorPatch::new(name)
                    }));
                }
            }
            "reset" => {
                let last: Option<i64> = account::load(&self.store, RESETS, name)?;
                if last.is_none_or(|last| now_ms() - last > RESET_EVERY) {
                    let (id, device) = name.rsplit_once(':').context("not a device")?;
                    let id = account::service_id(id)?;
                    let device = DeviceId::try_from(device.parse::<u8>()?)?;
                    let keys = direct(Identity::Aci, account.own_aci()?);
                    keys.delete_session(&id.to_protocol_address(device)?)
                        .await?;
                    // Says nothing, but makes them use the new session.
                    let mut rng = rand_09::rng();
                    let nothing = if id == ServiceId::from(account.aci()) {
                        SyncMessage::with_padding(&mut rng).into()
                    } else {
                        ContentBody::NullMessage(NullMessage::generate(&mut rng))
                    };
                    let to = vec![self.recipient(&id.service_id_string())?];
                    let timestamp = self.timestamps(1);
                    let results = link
                        .send(keys.clone(), to, nothing, timestamp, false)
                        .await?;
                    settled(&results).context("starting over with a device")?;
                    self.tell(&keys, &mut batch)?;
                    batch
                        .private
                        .push(account::write(RESETS, name, Some(&now_ms()))?);
                }
            }
            "ask" => {
                let mut parts = name.split(':');
                let id = account::service_id(parts.next().unwrap_or(""))?;
                let device = parts.next().context("no device")?.parse::<u8>()?;
                let sent = parts.next().context("no message")?.parse()?;
                let keys = direct(Identity::Aci, account.own_aci()?);
                link.ask_again(keys.clone(), id, DeviceId::try_from(device)?, sent)
                    .await?;
                self.tell(&keys, &mut batch)?;
            }
            "resend" => {
                let (to, sent) = parse_ref(&RemoteRef::new("", name))
                    .map(|(to, sent)| (to.to_string(), sent))
                    .context("not a message")?;
                if let Some(body) = self.sent_to(&account, &to, sent)? {
                    let times: u8 = account::load(&self.store, RESETS, &job.key)?.unwrap_or(0);
                    if times < RESENDS {
                        let keys = direct(Identity::Aci, account.own_aci()?);
                        let to = vec![self.recipient(&to)?];
                        let body = ContentBody::DataMessage(body);
                        let results = link.send(keys.clone(), to, body, sent, false).await?;
                        settled(&results).context("sending a message again")?;
                        self.tell(&keys, &mut batch)?;
                        batch
                            .private
                            .push(account::write(RESETS, &job.key, Some(&(times + 1)))?);
                    }
                }
            }
            "left" => {
                let (change, members): (Vec<u8>, Vec<String>) =
                    serde_json::from_slice(&job.payload)?;
                let mut to = Vec::new();
                for id in &members {
                    if self.store.private(BLOCKED, id)?.is_none() {
                        to.push(self.recipient(id)?);
                    }
                }
                let sent = self.timestamps(1);
                // Without the key to this account's profile.
                let body = DataMessage {
                    timestamp: Some(sent),
                    group_v2: Some(GroupContextV2::decode(&*change)?),
                    ..DataMessage::default()
                };
                let keys = direct(Identity::Aci, account.own_aci()?);
                // Whom it doesn't reach learns it from the server.
                link.send(keys.clone(), to, body.into(), sent, true).await?;
                self.tell(&keys, &mut batch)?;
            }
            // From a newer Meron.
            _ => {}
        }
        batch.finished_jobs.push(job.key);
        sink.commit(batch).await
    }

    /// Say whose keys turned out to be new ones.
    fn tell(&self, keys: &Keys, batch: &mut ChangeBatch) -> Result<()> {
        let (notices, told) = identity_notices(&self.store, keys, now_ms())?;
        batch.changes.extend(notices);
        batch.private.extend(told);
        Ok(())
    }

    /// A message of ours that reached `to` not long ago.
    fn sent_to(&self, account: &Account, to: &str, sent: u64) -> Result<Option<DataMessage>> {
        let reached: Option<BTreeSet<String>> =
            account::load(&self.store, SENT, &sent.to_string())?;
        if !reached.is_some_and(|all| all.contains(to))
            || now_ms().saturating_sub(sent as i64) > RESEND_FOR
        {
            return Ok(None);
        }
        let Some(found) = self.store.find_message(&message_ref(&account.me(), sent))? else {
            return Ok(None);
        };
        if !self.knows_members(&found.conversation)? {
            bail!("nobody knows yet who is in the group");
        }
        let theirs = found.conversation == to
            || Group::load(&self.store, &found.conversation)?.is_some_and(|group| group.has(to));
        if !theirs || found.content.text.is_empty() && files::pointers(&found.content).is_empty() {
            return Ok(None);
        }
        let body = self.data_message(account, &found.conversation, sent)?;
        self.with_words(body, &found.content, found.reply_to.as_ref())
            .map(Some)
    }

    pub(super) async fn find_picture(&self, name: &str, known: &str) -> Result<Picture> {
        let link = self.link()?;
        if name.starts_with("group:") {
            let group = Group::load(&self.store, name)?.context("the group isn't known yet")?;
            return link.group_picture(&group.master_key, known).await;
        }
        // The account's own key may have changed since it connected.
        let account = self.account()?;
        let key = match name == account.me() {
            true => Some(ProfileKey::create(account.profile_key)),
            false => account::profile_key(&self.store, name)?,
        };
        // Who hasn't shared theirs shows no picture.
        let Some(key) = key else {
            return Ok(Picture::Without);
        };
        let id = Aci::parse_from_service_id_string(name).context("not an account id")?;
        link.profile_picture(id, key, known).await
    }

    pub(super) fn recipient(&self, aci: &str) -> Result<Recipient> {
        Ok(Recipient {
            id: account::service_id(aci)?,
            profile_key: account::profile_key(&self.store, aci)?,
            // Not to a stranger whom the user hasn't answered: some things are
            // sent without being asked for, or to all in a group.
            prove_number: self.may_prove(aci)? && self.store.private(ACCEPTED, aci)?.is_some(),
        })
    }

    /// Whether somebody wrote to the phone number, doesn't know whose it is, and
    /// isn't blocked.
    pub(super) fn may_prove(&self, aci: &str) -> Result<bool> {
        Ok(self.store.private(BY_NUMBER, aci)?.is_some()
            && self.store.private(BLOCKED, aci)?.is_none())
    }
}

/// `Err` when sending should be tried again.
fn settled(results: &[std::result::Result<(), SendError>]) -> Result<()> {
    match results
        .iter()
        .any(|result| matches!(result, Err(SendError::Again(_))))
    {
        true => bail!("not everybody could be reached"),
        false => Ok(()),
    }
}

/// Keep the key to somebody's profile. With another one their picture can be
/// another too, or be seen at last.
pub(super) fn learn_key(
    store: &ChatStore,
    batch: &mut ChangeBatch,
    aci: &str,
    key: &[u8],
) -> Result<()> {
    if store.private(PROFILE_KEYS, aci)?.as_deref() == Some(key) {
        return Ok(());
    }
    batch.changes.push(Change::Picture {
        of: aci.into(),
        source: None,
    });
    batch.private.push(PrivateWrite {
        space: PROFILE_KEYS.into(),
        key: aci.into(),
        value: Some(key.to_vec()),
    });
    Ok(())
}

/// What the server says about a group. `None` when the account isn't in it.
pub(super) fn fetched_group(
    store: &ChatStore,
    account: &Account,
    master_key: &[u8],
    found: Option<(Group, Vec<(String, ProfileKey)>)>,
) -> Result<Fetched> {
    let id = group_id(master_key)?;
    let mut batch = ChangeBatch::default();
    batch.private.push(PrivateWrite {
        space: ASKED.into(),
        key: id.clone(),
        value: Some(Vec::new()),
    });
    let Some((group, keys)) = found else {
        let mut known = Group::load(store, &id)?;
        if let Some(group) = &mut known {
            group.members.clear();
            batch
                .private
                .push(account::write(GROUPS, &id, Some(&*group))?);
        }
        batch
            .changes
            .push(Change::ConversationUpdated(ConversationPatch {
                joined: Some(false),
                capabilities: Some(Capabilities::default()),
                ..ConversationPatch::new(&id)
            }));
        // There is nothing left to answer.
        if store.is_request(&id)? == Some(true) {
            batch.changes.push(Change::ConversationLeft(id.clone()));
        }
        return Ok(Fetched {
            id,
            group: known,
            batch,
        });
    };
    for (member, key) in keys {
        learn_key(store, &mut batch, &member, &key.get_bytes())?;
    }
    let patch = group_patch(&id, &group, account);
    batch
        .changes
        .push(match store.private(BLOCKED, &id)?.is_some() {
            true => Change::ConversationUpdated(patch),
            false => Change::Conversation(patch),
        });
    // This is asked for when something about it changes.
    batch.changes.push(Change::Picture {
        of: id.clone(),
        source: None,
    });
    let timer = Timer {
        seconds: group.timer,
        version: 0,
    };
    batch.private.extend([
        account::write(GROUPS, &id, Some(&group))?,
        account::write(TIMERS, &id, Some(&timer))?,
    ]);
    Ok(Fetched {
        id,
        group: Some(group),
        batch,
    })
}

fn group_patch(id: &str, group: &Group, account: &Account) -> ConversationPatch {
    let me = account.me();
    let joined = group.has(&me);
    let may_write = group.may_write(&me);
    ConversationPatch {
        kind: Some(ConversationKind::Group),
        title: Some(group.title.clone()),
        joined: Some(joined),
        capabilities: Some(match joined && !group.ended {
            true => Capabilities {
                send: may_write,
                reply: may_write,
                edit_own: may_write,
                ..capabilities()
            },
            false => Capabilities::default(),
        }),
        ..ConversationPatch::new(id)
    }
}

fn until(muted: u64) -> Option<i64> {
    Some(i64::try_from(muted).unwrap_or(i64::MAX))
}

fn apply_records(
    store: &ChatStore,
    mut account: Account,
    Records { version, records }: Records,
) -> Result<ChangeBatch> {
    let me = account.me();
    let mut batch = ChangeBatch::default();
    let mut blocked = BTreeSet::new();
    let mut accepted = BTreeSet::new();
    let mut pinned = BTreeSet::new();
    let mut patches = BTreeMap::new();
    for record in records.into_iter().filter_map(|record| record.record) {
        match record {
            Record::Contact(contact) => {
                let id = aci(Some(&contact.aci_binary), Some(&contact.aci));
                // Without one it is a phone number that isn't on Signal.
                let Some(id) = id else {
                    continue;
                };
                if contact.blocked {
                    blocked.insert(id.clone());
                }
                // Who is in the phone's address book is no stranger.
                let known = contact.whitelisted
                    || !contact.hidden
                        && join(&contact.system_given_name, &contact.system_family_name).is_some();
                let requested = match known || store.private(ACCEPTED, &id)?.is_some() {
                    true => Some(false),
                    // They wrote before this list was here.
                    false => store.newest_position(&id)?.map(|_| !contact.blocked),
                };
                if known {
                    accepted.insert(id.clone());
                }
                if contact.profile_key.len() == 32 {
                    learn_key(store, &mut batch, &id, &contact.profile_key)?;
                }
                // The account's own record has the user's name.
                let name = contact_name(&contact).filter(|_| id != me);
                if name.is_none()
                    && contact.profile_key.len() == 32
                    && account::is_nameless(store, &id)?
                {
                    batch.jobs.push(profile_job(&id));
                }
                if name.is_some() {
                    // Better than the one they give themselves.
                    let found = account::write::<()>(account::LOOKED_UP, &id, None)?;
                    batch.private.push(found);
                }
                batch.changes.push(Change::Actor(ActorPatch {
                    name,
                    username: (!contact.username.is_empty()).then_some(contact.username),
                    ..ActorPatch::new(&id)
                }));
                if id == me {
                    continue;
                }
                let patch = ConversationPatch {
                    archived: Some(contact.archived),
                    muted_until: until(contact.muted_until_timestamp),
                    requested,
                    ..direct(&id)
                };
                let talked_to = contact.whitelisted
                    && !contact.blocked
                    && !contact.hidden
                    && contact.unregistered_at_timestamp == 0;
                patches.insert(id, (patch, talked_to));
            }
            Record::GroupV2(GroupV2Record {
                master_key,
                blocked: is_blocked,
                whitelisted,
                archived,
                muted_until_timestamp,
                ..
            }) => {
                let Ok(id) = group_id(&master_key) else {
                    continue;
                };
                if is_blocked {
                    blocked.insert(id.clone());
                }
                if whitelisted {
                    accepted.insert(id.clone());
                }
                let was_blocked = store.private(BLOCKED, &id)?.is_some();
                if !is_blocked && (was_blocked || Group::load(store, &id)?.is_none()) {
                    batch.jobs.push(group_job(&id, &master_key));
                }
                // Who adds the user to one again may be somebody else.
                let was_left =
                    store.conversation_id(&id)?.is_some() && store.is_request(&id)?.is_none();
                let known = whitelisted || store.private(ACCEPTED, &id)?.is_some();
                let patch = ConversationPatch {
                    kind: Some(ConversationKind::Group),
                    archived: Some(archived),
                    muted_until: until(muted_until_timestamp),
                    requested: Some(!known && !is_blocked && !was_left),
                    ..ConversationPatch::new(&id)
                };
                patches.insert(id, (patch, !is_blocked));
            }
            Record::Account(record) => {
                account.read_receipts = record.read_receipts;
                account.typing_indicators = Some(record.typing_indicators);
                // The phone makes a new one when somebody is blocked.
                if let Ok(key) = record.profile_key.try_into() {
                    account.profile_key = key;
                }
                batch.private.push(account.write()?);
                let name = join(&record.given_name, &record.family_name);
                batch.changes.push(Change::Actor(ActorPatch {
                    name,
                    is_self: Some(true),
                    ..ActorPatch::new(&me)
                }));
                if record.avatar_url_path != store.picture_id()? {
                    batch.changes.push(Change::Picture {
                        of: me.clone(),
                        source: None,
                    });
                }
                let notes = ConversationPatch {
                    archived: Some(record.note_to_self_archived),
                    ..direct(&me)
                };
                patches.insert(me.clone(), (notes, true));
                for conversation in record.pinned_conversations {
                    pinned.extend(match conversation.identifier {
                        Some(Pinned::Contact(contact)) => {
                            aci(Some(&contact.service_id_binary), Some(&contact.service_id))
                        }
                        Some(Pinned::GroupMasterKey(key)) => group_id(&key).ok(),
                        _ => None,
                    });
                }
            }
            _ => {}
        }
    }
    for (id, (mut patch, show)) in patches {
        patch.pinned = Some(pinned.contains(&id));
        batch.changes.push(if show {
            Change::Conversation(patch)
        } else {
            Change::ConversationUpdated(patch)
        });
    }
    for id in accepted {
        batch.private.push(PrivateWrite {
            space: ACCEPTED.into(),
            key: id,
            value: Some(Vec::new()),
        });
    }
    set_blocked(store, &mut batch, blocked)?;
    batch
        .private
        .push(account::write(STORAGE, "version", Some(&version))?);
    Ok(batch)
}

/// What the user calls them comes before what they call themselves.
fn contact_name(contact: &ContactRecord) -> Option<String> {
    let nickname = contact.nickname.as_ref();
    nickname
        .and_then(|name| join(&name.given, &name.family))
        .or_else(|| join(&contact.system_given_name, &contact.system_family_name))
        .or_else(|| join(&contact.given_name, &contact.family_name))
}

fn join(given: &str, family: &str) -> Option<String> {
    let name = format!("{given} {family}");
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// They couldn't read a message of ours. If it was sent in the session we
/// still have with them, that session is broken.
pub(super) async fn forget_broken_session(
    keys: &mut Keys,
    address: &libsignal_service::protocol::ProtocolAddress,
    ratchet_key: &[u8],
) -> Result<()> {
    let Ok(key) = libsignal_service::protocol::PublicKey::deserialize(ratchet_key) else {
        return Ok(());
    };
    if let Some(mut session) = keys.load_session(address).await?
        && session.current_ratchet_key_matches(&key)?
    {
        session.archive_current_state()?;
        keys.store_session(address, &session).await?;
    }
    Ok(())
}
