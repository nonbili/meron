//! Receiving. The server keeps each message until told that it arrived, and
//! it is told only once the message is stored along with the keys that
//! decrypting it changed. If anything fails before that, nothing of the
//! message is kept and it comes again.

use anyhow::{Context, Result, bail};
use futures::{FutureExt, StreamExt};
use libsignal_service::ServiceIdExt;
use libsignal_service::cipher::{SealedSenderDecryptionError, ServiceCipher};
use libsignal_service::content::ContentBody;
use libsignal_service::envelope::Envelope;
use libsignal_service::prelude::ServiceError;
use libsignal_service::protocol::{DeviceId, ServiceId, SignalProtocolError as ProtocolError};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::Shared;
use super::account::{self, Account, BY_NUMBER};
use super::convert::{Converter, Fetched, direct, message_ref, next_position, proof_arrived};
use super::keys::{Identity, Keys};
use super::library;
use super::network::{Incoming, Link, Unlinked};
use super::send::identity_notices;
use crate::chat::adapter::{ChangeBatch, Sink};
use crate::chat::model::*;
use crate::chat::runtime::now_ms;
use crate::log::Level;

/// How often to see to the account's keys and contacts on a connection that
/// lasts.
const TEND_EVERY: Duration = Duration::from_secs(12 * 60 * 60);
/// How long a message may wait to learn about its group.
const GROUP_TIMEOUT: Duration = Duration::from_secs(20);

/// Lets go of the connection when the run ends, however it does.
struct Connected<'a>(&'a Shared);

impl Drop for Connected<'_> {
    fn drop(&mut self) {
        self.0.set_link(None);
    }
}

impl Shared {
    pub(super) async fn receive(&self, sink: Sink) -> Result<()> {
        let account = self.account()?;
        let connected = self.network.connect(&account).await;
        let unlinked = connected.as_ref().is_err_and(|err| err.is::<Unlinked>());
        self.unlinked.store(unlinked, Ordering::Relaxed);
        let mut connection = connected?;
        self.set_link(Some(connection.link.clone()));
        let _connected = Connected(self);
        let mut tend = tokio::time::interval(TEND_EVERY);
        tend.tick().await;
        loop {
            tokio::select! {
                incoming = connection.incoming.next() => {
                    match incoming.context("the connection to Signal closed")?? {
                        Incoming::Envelope(envelope, ack) => {
                            self.envelope(*envelope, &sink).await?;
                            ack();
                        }
                        // Messages waiting on the server may be for the keys
                        // that this replaces.
                        Incoming::QueueEmpty => self.tend(&sink).await?,
                    }
                }
                _ = tend.tick() => self.tend(&sink).await?,
            }
        }
    }

    async fn tend(&self, sink: &Sink) -> Result<()> {
        sink.commit(ChangeBatch {
            jobs: vec![library::storage_job(), library::keys_job()],
            ..ChangeBatch::default()
        })
        .await
    }

    async fn envelope(&self, envelope: Envelope, sink: &Sink) -> Result<()> {
        let _turn = self.store.private_turn.clone().lock_owned().await;
        let account = self.account()?;
        let (aci, pni) = (
            ServiceId::from(account.aci()),
            ServiceId::from(account.pni()),
        );
        let (to, identity, own) = match envelope.parse_destination_service_id() {
            Some(to) if to == aci => (to, Identity::Aci, account.own_aci()?),
            Some(to) if to == pni => (to, Identity::Pni, account.own_pni()?),
            // Not for this account, and never will be.
            _ => return Ok(()),
        };
        // The server's own word that something arrived, where it knew who sent it.
        if envelope.is_receipt() {
            let Some(ServiceId::Aci(who)) = envelope.parse_source_service_id() else {
                return Ok(());
            };
            let times = [envelope.client_timestamp()];
            let known = proof_arrived(&self.store, &who.service_id_string(), &times)?;
            if known.is_none() {
                return Ok(());
            }
            return sink
                .commit(ChangeBatch {
                    private: known.into_iter().collect(),
                    ..ChangeBatch::default()
                })
                .await;
        }
        if envelope.content.is_none() {
            return Ok(());
        }
        let mut keys = Keys::pending(self.store.clone(), identity, Some(own));
        let mut cipher = ServiceCipher::new(
            keys.clone(),
            self.network.trust_roots(&account),
            to.to_protocol_address(account.device()?)?,
        );
        let received = match envelope.server_timestamp() {
            0 => now_ms(),
            at => at as i64,
        };
        let sent = envelope.client_timestamp();
        let from = envelope.parse_source_service_id();
        let from_device = u8::try_from(envelope.source_device_id())
            .ok()
            .and_then(|device| DeviceId::try_from(device).ok());
        // The library asserts what the server promises. Were it wrong, the
        // same message would stop the account at every start.
        let opened = AssertUnwindSafe(cipher.open_envelope(envelope, &mut rand_09::rng()))
            .catch_unwind()
            .await;
        if keys.failed() {
            bail!("the keys for a message couldn't be read or changed");
        }
        let mut batch = match opened {
            Ok(Ok(Some(content))) => {
                let mut converter = Converter::new(&self.store, account.clone(), received);
                if let Some(key) = converter.unknown_group(&content.metadata, &content.body)? {
                    converter.fetched = self.fetch_group(&account, &key).await;
                }
                if let ContentBody::DecryptionErrorMessage(error) = &content.body {
                    let ServiceId::Aci(sender) = content.metadata.sender else {
                        return Ok(());
                    };
                    let id = sender.service_id_string();
                    if error.device_id() == u32::from(account.device) && !converter.blocked(&id)? {
                        let address = sender.to_protocol_address(content.metadata.sender_device)?;
                        library::forget_broken_session(&mut keys, &address, error.ratchet_key())
                            .await?;
                        let job = library::resend_job(&id, error.timestamp());
                        converter.batch.jobs.push(job);
                    }
                } else {
                    converter.content(&content.metadata, content.body)?;
                }
                if identity == Identity::Pni
                    && let ServiceId::Aci(sender) = content.metadata.sender
                    && sender != account.aci()
                {
                    let id = sender.service_id_string();
                    // Whatever told them before, they don't seem to know.
                    let write = account::write(BY_NUMBER, &id, Some(&Vec::<u64>::new()))?;
                    converter.batch.private.push(write);
                }
                for event in converter.ephemeral {
                    sink.ephemeral(event);
                }
                converter.batch
            }
            Ok(Ok(None)) => ChangeBatch::default(),
            // It is already here: only its receipt got lost.
            Ok(Err(err)) if is_repeat(&err) => return Ok(()),
            Ok(Err(err)) => {
                crate::mlog!(
                    Level::Warn,
                    "chat",
                    "signal: can't decrypt a message: {err}"
                );
                // What a failed try did to the keys is of no use.
                keys.discard();
                let from = from.zip(from_device).or_else(|| sender_of(&err));
                unreadable(&self.store, &err, from, sent, received)?
            }
            Err(_) => {
                keys.discard();
                ChangeBatch::default()
            }
        };
        // Changed keys come before the message that brought them.
        let (notices, told) = identity_notices(&self.store, &keys, received - 1)?;
        batch.changes.splice(0..0, notices);
        batch.private.extend(keys.take());
        batch.private.extend(told);
        sink.commit(batch).await
    }

    /// The group a message is for, as it is now. Who may say something there
    /// can't be told without. `None` when the server doesn't answer.
    async fn fetch_group(&self, account: &Account, master_key: &[u8]) -> Option<Fetched> {
        let fetch = async {
            let found = self.link()?.group(master_key).await?;
            library::fetched_group(&self.store, account, master_key, found)
        };
        match tokio::time::timeout(GROUP_TIMEOUT, fetch).await {
            Ok(Ok(fetched)) => return Some(fetched),
            Ok(Err(err)) => {
                crate::mlog!(Level::Warn, "chat", "signal: looking up a group: {err:#}")
            }
            Err(_) => crate::mlog!(
                Level::Warn,
                "chat",
                "signal: looking up a group took too long"
            ),
        }
        None
    }

    pub(super) fn set_link(&self, link: Option<Arc<dyn Link>>) {
        *self.link.lock().unwrap_or_else(|err| err.into_inner()) = link;
    }

    pub(super) fn link(&self) -> Result<Arc<dyn Link>> {
        let link = self.link.lock().unwrap_or_else(|err| err.into_inner());
        link.clone().context("not connected to Signal")
    }
}

fn protocol_error(err: &ServiceError) -> Option<&ProtocolError> {
    match err {
        ServiceError::SignalProtocolError(err) => Some(err),
        ServiceError::SealedSenderDecryptionError(err) => Some(&err.inner),
        _ => None,
    }
}

fn is_repeat(err: &ServiceError) -> bool {
    matches!(
        protocol_error(err),
        // The second is this device's own message.
        Some(ProtocolError::DuplicatedMessage(..) | ProtocolError::SealedSenderSelfSend)
    )
}

fn sender_of(err: &ServiceError) -> Option<(ServiceId, DeviceId)> {
    let ServiceError::SealedSenderDecryptionError(SealedSenderDecryptionError {
        sender: Some(sender),
        ..
    }) = err
    else {
        return None;
    };
    let id = ServiceId::parse_from_service_id_string(sender.name())?;
    Some((id, sender.device_id()))
}

/// What to keep of a message that can't be decrypted, and do about it.
fn unreadable(
    store: &crate::chat::ChatStore,
    err: &ServiceError,
    from: Option<(ServiceId, DeviceId)>,
    sent: u64,
    received: i64,
) -> Result<ChangeBatch> {
    let mut batch = ChangeBatch::default();
    let Some((ServiceId::Aci(sender), device)) = from else {
        return Ok(batch);
    };
    let sender = sender.service_id_string();
    if store.private(super::account::BLOCKED, &sender)?.is_some() {
        return Ok(batch);
    }
    match protocol_error(err) {
        // Claims to be another device of this account.
        Some(ProtocolError::UntrustedIdentity(_)) => {}
        // The key to a group's messages goes to each member separately, and
        // this one's hasn't come. The sender sends the message again when asked.
        Some(
            ProtocolError::NoSenderKeyState { .. } | ProtocolError::InvalidSenderKeySession { .. },
        ) => batch.jobs.push(library::ask_job(&sender, device, sent)),
        Some(_) => {
            batch.jobs.push(library::reset_job(&sender, device));
            batch.changes = vec![
                Change::Conversation(direct(&sender)),
                Change::Message(RemoteMessage {
                    refs: vec![message_ref(&sender, sent)],
                    sender: Some(sender.clone()),
                    undecryptable: true,
                    live: true,
                    ..RemoteMessage::new(
                        &sender,
                        next_position(store, &message_ref(&sender, sent), &sender, received)?,
                        (sent as i64).min(received),
                        Content::default(),
                    )
                }),
            ];
        }
        // Decrypted, and not something Meron knows.
        None => {}
    }
    Ok(batch)
}
