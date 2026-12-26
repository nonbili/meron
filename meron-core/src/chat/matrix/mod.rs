//! Matrix, over matrix-sdk-crypto for encryption and ruma for its types.
//!
//! An account is on a homeserver of the user's choice. Meron signs in as
//! another device, and has the account vouch for it if the user has the
//! recovery key: otherwise others may not send it keys, and messages from
//! before stay closed.
//!
//! - `http`: the homeserver.
//! - `keys`: encryption keys and sessions, in the account's private state.
//! - `crypto`: encryption, the account's secrets and the backup of its keys.
//! - `room`: the rest of that state.
//! - `sync`, `convert`: from the server's answers to stored batches.
//! - `html`: formatted text.
//! - `send`: carrying out commands.
//! - `files`: attachments.
//! - `sign_in`: signing in.
//! - `verify`: having this device trusted.
//! - `join`: getting into rooms.
//!
//! No Matrix type leaves this module.

mod convert;
mod crypto;
mod files;
mod html;
mod http;
mod join;
mod keys;
mod room;
mod send;
mod sign_in;
mod sync;
#[cfg(test)]
pub(super) mod test_server;
#[cfg(test)]
mod tests;
mod verify;

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use super::adapter::*;
use super::model::{Command, LinkPreview, Media, RemoteRef};
use super::store::ChatStore;
use crypto::Crypto;
use http::{Client, Internet, Network, path, refused};
use matrix_sdk_crypto::VerificationRequest;

pub const SERVICE: &str = "matrix";

/// Who is signed in, and where.
const SESSION: &str = "session";
const ONE: &str = "one";
/// Whether the recovery key was given, and messages wait for what it opens.
const NEW_KEY: &str = "new_key";

/// Meanwhile nothing can be received.
const RECOVER_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Serialize, Deserialize)]
struct Session {
    user: String,
    device: String,
    token: String,
    /// The server's address.
    base: String,
}

pub struct MatrixAdapter {
    shared: Arc<Shared>,
}

struct Shared {
    store: Arc<ChatStore>,
    network: Arc<dyn Network>,
    /// Loaded when first needed, and again after a failure.
    crypto: Arc<tokio::sync::Mutex<Option<Crypto>>>,
    signing_in: tokio::sync::Mutex<sign_in::Progress>,
    /// The comparison with another device that is going on.
    verifying: Mutex<Option<VerificationRequest>>,
    trust: Mutex<Trust>,
    /// Whether the recovery key would open older messages.
    locked: AtomicBool,
    /// Rooms the user is leaving from here, until syncing knows, with how many
    /// times it had asked when the server agreed. The answer to the last of
    /// those may be from before. Not stored: with the next connection none is.
    leaving: Mutex<BTreeMap<String, Option<u64>>>,
    /// How many times syncing has asked for news.
    asked: AtomicU64,
    /// Whether what is known of the rooms is from this connection. Before that
    /// one may have become encrypted, or have others in it.
    fresh: tokio::sync::watch::Sender<bool>,
}

impl Shared {
    fn find_session(&self) -> Result<Option<Session>> {
        room::load(&self.store, SESSION, ONE)
    }

    fn session(&self) -> Result<Session> {
        self.find_session()?
            .context("the account isn't signed in to Matrix")
    }

    fn leaving(&self) -> MutexGuard<'_, BTreeMap<String, Option<u64>>> {
        self.leaving.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn verifying(&self) -> MutexGuard<'_, Option<VerificationRequest>> {
        self.verifying.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn trusted(&self) -> MutexGuard<'_, Trust> {
        self.trust.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn client(&self) -> Result<(Session, Client)> {
        let session = self.session()?;
        let client = Client {
            network: self.network.clone(),
            base: session.base.clone(),
            token: Some(session.token.clone()),
        };
        Ok((session, client))
    }
}

impl MatrixAdapter {
    pub fn new(store: Arc<ChatStore>) -> Self {
        Self::with_network(store, Arc::new(Internet))
    }

    fn with_network(store: Arc<ChatStore>, network: Arc<dyn Network>) -> Self {
        Self {
            shared: Arc::new(Shared {
                store,
                network,
                crypto: Arc::default(),
                signing_in: Default::default(),
                verifying: Mutex::default(),
                trust: Mutex::default(),
                locked: AtomicBool::default(),
                leaving: Mutex::default(),
                asked: AtomicU64::default(),
                fresh: Default::default(),
            }),
        }
    }

    pub fn is_signed_in(&self) -> Result<bool> {
        Ok(self.shared.find_session()?.is_some())
    }
}

#[async_trait]
impl ChatAdapter for MatrixAdapter {
    fn service(&self) -> &'static str {
        SERVICE
    }

    fn identity(&self) -> Result<Option<String>> {
        Ok(self.shared.find_session()?.map(|session| session.user))
    }

    fn is_signed_out(&self, err: &anyhow::Error) -> bool {
        refused(err).is_some_and(|refused| refused.is_signed_out())
    }

    fn is_session(&self, space: &str) -> bool {
        space == SESSION || keys::is_session(space)
    }

    fn sync_mode(&self) -> SyncMode {
        SyncMode::Checkpoint
    }

    async fn authenticate(&self, input: AuthInput) -> Result<AuthStep> {
        self.shared.sign_in(input).await
    }

    async fn run(&self, checkpoint: Option<Vec<u8>>, sink: Sink) -> Result<()> {
        self.shared.receive(checkpoint, sink).await
    }

    async fn recover(&self, job: RecoveryJob, sink: Sink) -> Result<()> {
        tokio::time::timeout(RECOVER_TIMEOUT, self.shared.find_key(job, sink))
            .await
            .context("the server took too long to answer")?
    }

    async fn load_history(
        &self,
        conversation: &str,
        before: Option<i64>,
        limit: u32,
        sink: Sink,
    ) -> Result<()> {
        self.shared
            .load_messages(conversation, before, limit, sink)
            .await
    }

    async fn load_thread(&self, conversation: &str, thread: &str, sink: Sink) -> Result<()> {
        self.shared
            .load_thread_messages(conversation, thread, sink)
            .await
    }

    /// There is no such thing as an archive.
    fn offers(&self) -> Offers {
        Offers {
            join: true,
            mute: true,
            pin: true,
            archive: false,
            leave: true,
            leave_direct: true,
            blocks: true,
            forward: false,
            edit_for: None,
            delete_for: None,
        }
    }

    async fn act(&self, action: Action, sink: Sink) -> Result<Option<String>> {
        self.shared.do_action(action, sink).await
    }

    async fn typing(&self, conversation: &str, active: bool) -> Result<()> {
        let (session, client) = self.shared.client()?;
        let to = path(&["rooms", conversation, "typing", &session.user]);
        let mut content = serde_json::json!({ "typing": active });
        if active {
            // Until it is said again, with time to spare.
            content["timeout"] = 10_000.into();
        }
        client.put(&to, &content).await.map(drop)
    }

    async fn members(
        &self,
        conversation: &str,
        _typed: &str,
        _many: bool,
        _sink: Sink,
    ) -> Result<(Vec<Member>, bool)> {
        let (_, client) = self.shared.client()?;
        let from = path(&["rooms", conversation, "joined_members"]);
        let answer = client.get(&from).await?;
        let joined = answer["joined"].as_object();
        let joined = joined.context("the server didn't say who is in it")?;
        let members = joined.iter().map(|(id, profile)| {
            let name = profile["display_name"].as_str().unwrap_or_default().trim();
            Member {
                id: id.clone(),
                name: if name.is_empty() { id } else { name }.into(),
                handle: id.clone(),
                handle_is_enough: false,
            }
        });
        Ok((members.collect(), true))
    }

    fn trust(&self) -> Trust {
        *self.shared.trusted()
    }

    fn is_locked(&self) -> bool {
        self.shared.locked.load(Ordering::Relaxed)
    }

    async fn verify(&self, input: VerifyInput, sink: Sink) -> Result<VerifyStep> {
        self.shared.verify_step(input, sink).await
    }

    fn can_download(&self) -> bool {
        true
    }

    async fn download(
        &self,
        _conversation: &str,
        _message: &RemoteRef,
        media: &Media,
        to: &Path,
    ) -> Result<()> {
        self.shared.download_file(media, to).await
    }

    async fn picture(&self, known: &str) -> Result<Picture> {
        self.shared.own_picture(known).await
    }

    async fn picture_of(&self, name: &str, source: Option<&str>, known: &str) -> Result<Picture> {
        self.shared.picture_of(name, source, known).await
    }

    fn looks_up_links(&self) -> bool {
        true
    }

    async fn preview(
        &self,
        conversation: &str,
        _message: &RemoteRef,
        url: &str,
    ) -> Result<Option<LinkPreview>> {
        self.shared.look_up_link(conversation, url).await
    }

    fn prepare(&self, txn: &str, command: Command) -> Result<Prepared> {
        self.shared.prepare_send(txn, command)
    }

    async fn execute(&self, prepared: &Prepared) -> Result<Outcome> {
        self.shared.carry_out(prepared).await
    }

    async fn sign_out(&self) -> Result<()> {
        let (_, client) = self.shared.client()?;
        let path = http::path(&["logout"]);
        match client.post(&path, &serde_json::json!({})).await {
            // There is nothing left to end.
            Err(err) if self.is_signed_out(&err) => Ok(()),
            answer => answer.map(drop),
        }
    }
}
