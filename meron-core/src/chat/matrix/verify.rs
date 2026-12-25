//! Having this device trusted: by comparing emoji with another device of the
//! account, or with its recovery key.
//!
//! Only the account's own devices are compared, not those of other people.

use anyhow::{Context, Result, bail};
use matrix_sdk_crypto::store::CryptoStore;
use matrix_sdk_crypto::types::requests::OutgoingVerificationRequest;
use matrix_sdk_crypto::{
    Sas, SasState, UserIdentity, Verification, VerificationRequest, VerificationRequestState,
};
use ruma::UserId;
use ruma::events::key::verification::VerificationMethod;
use ruma::events::secret::request::SecretName;
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use super::Shared;
use super::convert::{KEY_JOB, Waiting};
use super::crypto::{Turn, Vault, use_backup};
use super::http::{Client, found, path};
use super::room::{WAITING, pair};
use crate::chat::adapter::{ChangeBatch, RecoveryJob, Sink, Trust, VerifyInput, VerifyStep};
use crate::chat::store::ChatEvent;
use crate::log::Level;

const LOST: &str = "The connection was lost.";

impl Shared {
    pub(super) async fn verify_step(&self, input: VerifyInput, sink: Sink) -> Result<VerifyStep> {
        let (session, client) = self.client()?;
        if let VerifyInput::Key(typed) = &input {
            let vault = Vault::find(&client, &session.user).await?;
            let vault = vault.context("this account has no recovery key")?;
            let Some(key) = vault.open(typed).await? else {
                return Ok(VerifyStep::WrongKey);
            };
            self.unlock(&session, &client, &vault, &key).await?;
            let turn = self.turn(&session).await?;
            self.look_for_keys(&turn, &sink).await?;
            let verified = self.update_trust(&turn, &session.user).await?;
            turn.done();
            return Ok(match verified {
                true => VerifyStep::Done,
                false => VerifyStep::OnlyUnlocked,
            });
        }
        let me = UserId::parse(&session.user)?;
        let turn = self.turn(&session).await?;
        let step = self.compare(&turn, &client, &me, input).await;
        self.update_trust(&turn, &session.user).await?;
        // Whatever it did was stored at once, and what it is in the middle of
        // is only in memory.
        turn.done();
        step
    }

    async fn compare(
        &self,
        turn: &Turn,
        client: &Client,
        me: &UserId,
        input: VerifyInput,
    ) -> Result<VerifyStep> {
        let current = self.verifying().clone();
        if input == VerifyInput::Start {
            if let Some(old) = current {
                send(turn, client, old.cancel()).await?;
            }
            return self.begin(turn, client, me).await;
        }
        let Some(request) = current else {
            // Turning down one that wasn't answered.
            if input == VerifyInput::Cancel
                && let Some(request) = asking(turn, me)
            {
                send(turn, client, request.cancel()).await?;
            }
            return Ok(VerifyStep::Idle);
        };
        // The library forgets those that ended, and all of them if something
        // went wrong and what it had in memory couldn't be trusted.
        let known = turn
            .machine
            .get_verification_request(me, request.flow_id().as_str());
        if known.is_none() && !request.is_done() && !request.is_cancelled() {
            *self.verifying() = None;
            return Ok(VerifyStep::Cancelled(LOST.into()));
        }
        let sas = match request.state() {
            VerificationRequestState::Transitioned {
                verification: Verification::SasV1(sas),
                ..
            } => Some(sas),
            _ => None,
        };
        match (input, &sas) {
            (VerifyInput::Same, Some(sas)) => {
                let (requests, signatures) = sas.confirm().await?;
                for request in requests {
                    send(turn, client, Some(request)).await?;
                }
                if let Some(signatures) = signatures {
                    client.ask(signatures).await?;
                }
            }
            (VerifyInput::Different, Some(sas)) => {
                let code = ruma::events::key::verification::cancel::CancelCode::MismatchedSas;
                send(turn, client, sas.cancel_with_code(code)).await?;
            }
            (VerifyInput::Cancel | VerifyInput::Different, _) => {
                send(turn, client, request.cancel()).await?;
            }
            _ => {}
        }
        let step = advance(turn, client, &request).await?;
        if step == VerifyStep::Done {
            // The other device can give this one the keys to the account now,
            // and to the backup.
            turn.machine
                .query_missing_secrets_from_other_sessions()
                .await?;
            turn.settle(client).await?;
        }
        if matches!(step, VerifyStep::Done | VerifyStep::Cancelled(_)) {
            *self.verifying() = None;
        }
        Ok(step)
    }

    async fn begin(&self, turn: &Turn, client: &Client, me: &UserId) -> Result<VerifyStep> {
        let (request, message) = match asking(turn, me) {
            Some(request) => {
                let answer = request.accept_with_methods(vec![VerificationMethod::SasV1]);
                (request, answer)
            }
            None => {
                turn.settle(client).await?;
                let identity = turn.machine.get_identity(me, None).await?;
                let Some(UserIdentity::Own(identity)) = identity else {
                    bail!("this account has no keys to verify devices with");
                };
                let methods = vec![VerificationMethod::SasV1];
                let (request, message) =
                    identity.request_verification_with_methods(methods).await?;
                (request, Some(message))
            }
        };
        send(turn, client, message).await?;
        *self.verifying() = Some(request.clone());
        advance(turn, client, &request).await
    }

    /// Say so if it changed whether this device is trusted. Returns whether it
    /// is, whatever else goes on.
    pub(super) async fn update_trust(&self, turn: &Turn, user: &str) -> Result<bool> {
        let me = UserId::parse(user)?;
        let device = turn.machine.get_device(&me, turn.machine.device_id(), None);
        let device = device.await?;
        // The account's keys can be replaced, and those that were are to be
        // verified first.
        let verified = device.is_some_and(|device| device.is_cross_signing_trusted());
        let trust = if asking(turn, &me).is_some() {
            Trust::Asked
        } else if verified {
            Trust::Verified
        } else if turn.machine.get_identity(&me, None).await?.is_some() {
            Trust::Unverified
        } else {
            Trust::None
        };
        let old = std::mem::replace(&mut *self.trusted(), trust);
        let unlocked = turn.has_backup().await && self.locked.swap(false, Ordering::Relaxed);
        if old != trust || unlocked {
            self.store.notify(ChatEvent::Status);
        }
        Ok(verified)
    }

    /// Find out whether the account's recovery key would open older messages.
    pub(super) async fn update_locked(
        &self,
        turn: &Turn,
        client: &Client,
        user: &str,
    ) -> Result<()> {
        let locked = !turn.has_backup().await
            && found(client.get(&path(&["room_keys", "version"])).await)?.is_some()
            && Vault::find(client, user).await?.is_some();
        if self.locked.swap(locked, Ordering::Relaxed) != locked {
            self.store.notify(ChatEvent::Status);
        }
        Ok(())
    }

    /// Another device may have sent the key to the backup, which the library
    /// leaves to be looked at.
    pub(super) async fn take_backup(
        &self,
        turn: &Turn,
        client: &Client,
        sink: &Sink,
    ) -> Result<()> {
        let name = SecretName::RecoveryKey;
        let secrets = turn.keys.get_secrets_from_inbox(&name).await?;
        let Some(secret) = secrets.last() else {
            return Ok(());
        };
        if !turn.has_backup().await {
            // If the server can't be asked now, the next run does.
            if !use_backup(turn, client, secret).await? {
                crate::mlog!(
                    Level::Warn,
                    "chat",
                    "matrix: that key is for another backup"
                );
            }
            self.look_for_keys(turn, sink).await?;
        }
        turn.keys.delete_secrets_from_inbox(&name).await?;
        Ok(())
    }

    /// Have the backup asked for the keys that messages wait for.
    pub(super) async fn look_for_keys(&self, turn: &Turn, sink: &Sink) -> Result<()> {
        if !turn.has_backup().await {
            return Ok(());
        }
        let mut wanted = BTreeSet::new();
        for (key, waiting) in self.store.private_all(WAITING)? {
            let waiting: Waiting = serde_json::from_slice(&waiting)?;
            if let Some((session, _)) = key.split_once('\n') {
                wanted.insert((waiting.room, session.to_string()));
            }
        }
        let mut batch = ChangeBatch::default();
        for wanted in wanted {
            batch.jobs.push(RecoveryJob {
                key: pair(KEY_JOB, &wanted.1),
                payload: serde_json::to_vec(&wanted)?,
            });
        }
        sink.commit(batch).await
    }
}

/// A device of the account that asks to compare, and has no answer yet.
fn asking(turn: &Turn, me: &UserId) -> Option<VerificationRequest> {
    let requests = turn.machine.get_verification_requests(me).into_iter();
    let mut asking = requests.filter(|request| {
        matches!(request.state(), VerificationRequestState::Requested { .. })
            && request.is_self_verification()
            && !request.timed_out()
    });
    asking.next()
}

/// Do what needs no user, and say where that leads.
async fn advance(
    turn: &Turn,
    client: &Client,
    request: &VerificationRequest,
) -> Result<VerifyStep> {
    if request.timed_out() && !request.is_done() && !request.is_cancelled() {
        send(turn, client, request.cancel()).await?;
    }
    Ok(match request.state() {
        VerificationRequestState::Created { .. } | VerificationRequestState::Requested { .. } => {
            VerifyStep::Waiting
        }
        VerificationRequestState::Ready { their_methods, .. } => {
            if !their_methods.contains(&VerificationMethod::SasV1) {
                send(turn, client, request.cancel()).await?;
                return Ok(VerifyStep::Cancelled(
                    "The other device can't compare emoji.".into(),
                ));
            }
            if let Some((_, start)) = request.start_sas().await? {
                send(turn, client, Some(start)).await?;
            }
            VerifyStep::Waiting
        }
        VerificationRequestState::Transitioned {
            verification: Verification::SasV1(sas),
            ..
        } => advance_sas(turn, client, &sas).await?,
        VerificationRequestState::Transitioned { .. } => VerifyStep::Waiting,
        VerificationRequestState::Done => VerifyStep::Done,
        VerificationRequestState::Cancelled(info) => VerifyStep::Cancelled(info.reason().into()),
    })
}

async fn advance_sas(turn: &Turn, client: &Client, sas: &Sas) -> Result<VerifyStep> {
    Ok(match sas.state() {
        SasState::Started { .. } => {
            send(turn, client, sas.accept()).await?;
            VerifyStep::Waiting
        }
        SasState::Created { .. } | SasState::Accepted { .. } => VerifyStep::Waiting,
        SasState::KeysExchanged { emojis, decimals } => VerifyStep::Compare(match emojis {
            Some(emojis) => {
                let emojis = emojis.emojis.iter();
                emojis
                    .map(|emoji| (emoji.symbol.into(), emoji.description.into()))
                    .collect()
            }
            // An app without emoji shows numbers.
            None => [decimals.0, decimals.1, decimals.2]
                .map(|number| (number.to_string(), String::new()))
                .into(),
        }),
        SasState::Confirmed => VerifyStep::Confirming,
        SasState::Done { .. } => VerifyStep::Done,
        SasState::Cancelled(info) => VerifyStep::Cancelled(info.reason().into()),
    })
}

async fn send(
    turn: &Turn,
    client: &Client,
    message: Option<OutgoingVerificationRequest>,
) -> Result<()> {
    match message {
        Some(OutgoingVerificationRequest::ToDevice(request)) => {
            turn.to_device(client, &request).await
        }
        // Only between different people.
        Some(OutgoingVerificationRequest::InRoom(_)) | None => Ok(()),
    }
}
