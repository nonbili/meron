//! Telegram, over the grammers crates' transport and update bookkeeping.
//!
//! - [`rpc`]: calling Telegram's methods. Tests put a server of their own here.
//! - [`session`]: login keys and where the servers are, in the account's store.
//! - [`receiver`]: the update loop, which owns the account's place in
//!   Telegram's update sequences.
//! - [`convert`]: Telegram's types into Meron's.
//! - [`sign_in`], [`history`], [`send`] and [`actions`]: the rest of the adapter.
//!
//! No grammers type leaves this module.

mod actions;
mod convert;
mod files;
mod history;
mod receiver;
mod relay;
mod rpc;
mod send;
mod session;
mod sign_in;
#[cfg(test)]
pub(super) mod test_server;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result};
use async_trait::async_trait;
use grammers_mtsender::{ConnectionParams, NoRetries, SenderPool};
use grammers_session::updates::UpdatesLike;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::{Mutex, mpsc};
use tokio::time::Instant;

use super::adapter::*;
use super::model::{Command, LinkPreview, Media, RemoteRef};
use super::store::ChatStore;
use relay::Relay;
use rpc::Rpc;
use session::{Peers, StoreSession};

pub const SERVICE: &str = "telegram";

/// How many updates may wait while earlier ones are stored. A full queue costs
/// a resync, not updates (see `receiver`).
const UPDATE_QUEUE: usize = 4096;

/// Meron's ID with Telegram. Not a secret, as every release holds it, and it
/// opens nobody's account. A fork needs one of its own:
/// <https://core.telegram.org/api/obtaining_api_id>
const API_ID: i32 = 37699007;
const API_HASH: &str = "b2a16d98f184ec5a9188e1259ab6b5b5";

/// What identifies Meron to Telegram, from <https://my.telegram.org>.
#[derive(Clone)]
pub struct ApiCredentials {
    pub id: i32,
    pub hash: String,
    /// Use Telegram's separate network for testing, where numbers such as
    /// 99966 2 0001 sign in with the code 22222: the digit after 99966, five
    /// times. An account stays on the network it signed in on.
    /// <https://core.telegram.org/api/auth#test-accounts>
    pub test_servers: bool,
}

impl ApiCredentials {
    /// Meron's own, or `MERON_TELEGRAM_API_ID` and `MERON_TELEGRAM_API_HASH`
    /// when both are set.
    pub fn from_env() -> Self {
        let own = std::env::var("MERON_TELEGRAM_API_ID")
            .ok()
            .and_then(|id| id.parse().ok())
            .zip(std::env::var("MERON_TELEGRAM_API_HASH").ok())
            .filter(|(_, hash)| !hash.is_empty());
        let (id, hash) = own.unwrap_or_else(|| (API_ID, API_HASH.into()));
        Self {
            id,
            hash,
            test_servers: std::env::var("MERON_TELEGRAM_TEST_SERVERS").is_ok_and(|on| on == "1"),
        }
    }
}

pub struct TelegramAdapter {
    store: Arc<ChatStore>,
    credentials: ApiCredentials,
    rpc: Arc<dyn Rpc>,
    peers: Peers,
    /// Taken by one run at a time.
    updates: Mutex<mpsc::Receiver<UpdatesLike>>,
    /// Channels whose place in their update sequence recovery learned.
    channel_states: ChannelStates,
    /// Counts the times messages turned out to be missing. Held while storing
    /// that, and while storing an answer said to be complete: an answer asked
    /// for before the count went up isn't.
    missed: Mutex<u64>,
    /// Channels Telegram wants left alone, and until when. Outlives a failed
    /// run, or the next would ask right away.
    resting: std::sync::Mutex<HashMap<i64, Instant>>,
    sign_in: Mutex<sign_in::Progress>,
    /// How many times each of Telegram's other servers was told of the account.
    /// Held while telling one.
    introduced: Mutex<HashMap<i32, u64>>,
    /// Drives the connections; stops with the adapter.
    connection: Option<tokio::task::AbortHandle>,
}

struct ChannelStates {
    sender: mpsc::UnboundedSender<(i64, i32)>,
    receiver: Mutex<mpsc::UnboundedReceiver<(i64, i32)>>,
}

impl TelegramAdapter {
    /// Connects on the first request.
    pub fn new(store: Arc<ChatStore>, credentials: ApiCredentials) -> Result<Self> {
        let session = Arc::new(StoreSession::load(store.clone(), credentials.test_servers)?);
        let relay = crate::proxy::global().map(Relay::start).transpose()?;
        let params = ConnectionParams {
            device_model: "Meron".into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            // Waiting is up to the callers: a send has its place in the outbox
            // to wait in.
            retry_policy: Box::new(NoRetries),
            updates_channel_capacity: NonZeroUsize::new(UPDATE_QUEUE).expect("not zero"),
            proxy_url: relay.as_ref().map(|relay| relay.url.clone()),
            ..ConnectionParams::default()
        };
        let pool = SenderPool::with_configuration(session.clone(), credentials.id, params);
        let connection = tokio::spawn(async move {
            let _relay = relay;
            pool.runner.run().await
        })
        .abort_handle();
        let rpc = Arc::new(rpc::Network {
            handle: pool.handle.thin.clone(),
            session,
        });
        Self::with_rpc(store, credentials, rpc, pool.updates, Some(connection))
    }

    fn with_rpc(
        store: Arc<ChatStore>,
        credentials: ApiCredentials,
        rpc: Arc<dyn Rpc>,
        updates: mpsc::Receiver<UpdatesLike>,
        connection: Option<tokio::task::AbortHandle>,
    ) -> Result<Self> {
        let peers = Peers::load(&store)?;
        let (sender, receiver) = mpsc::unbounded_channel();
        Ok(Self {
            store,
            credentials,
            rpc,
            peers,
            updates: Mutex::new(updates),
            channel_states: ChannelStates {
                sender,
                receiver: Mutex::new(receiver),
            },
            missed: Mutex::default(),
            resting: Default::default(),
            sign_in: Mutex::default(),
            introduced: Mutex::default(),
            connection,
        })
    }

    /// Store a batch that was made with a `Converter`.
    async fn commit(&self, sink: &Sink, batch: ChangeBatch) -> Result<()> {
        let private = batch.private.clone();
        sink.commit(batch).await?;
        self.peers.stored(&private);
        Ok(())
    }

    pub fn is_signed_in(&self) -> Result<bool> {
        Ok(session::self_id(&self.store)?.is_some())
    }

    /// This account's user id, once signed in.
    fn self_id(&self) -> Result<i64> {
        session::self_id(&self.store)?.context("not signed in to Telegram")
    }
}

impl Drop for TelegramAdapter {
    fn drop(&mut self) {
        if let Some(connection) = &self.connection {
            connection.abort();
        }
    }
}

#[async_trait]
impl ChatAdapter for TelegramAdapter {
    fn service(&self) -> &'static str {
        SERVICE
    }

    fn identity(&self) -> Result<Option<String>> {
        Ok(session::self_id(&self.store)?.map(convert::user_key))
    }

    fn is_signed_out(&self, err: &anyhow::Error) -> bool {
        err.chain()
            .filter_map(|err| err.downcast_ref::<grammers_mtsender::InvocationError>())
            .any(|err| matches!(err, grammers_mtsender::InvocationError::Rpc(rpc) if rpc.code == 401))
    }

    fn is_session(&self, space: &str) -> bool {
        space == session::AUTH
    }

    fn sync_mode(&self) -> SyncMode {
        SyncMode::Checkpoint
    }

    async fn authenticate(&self, input: AuthInput) -> Result<AuthStep> {
        self.take_sign_in_step(input).await
    }

    async fn run(&self, checkpoint: Option<Vec<u8>>, sink: Sink) -> Result<()> {
        self.receive(checkpoint, sink).await
    }

    async fn recover(&self, job: RecoveryJob, sink: Sink) -> Result<()> {
        anyhow::ensure!(job.key == history::DIALOGS_JOB, "unknown job {:?}", job.key);
        self.load_dialogs(sink).await
    }

    async fn load_history(
        &self,
        conversation: &str,
        before: Option<i64>,
        limit: u32,
        sink: Sink,
    ) -> Result<()> {
        self.load_messages(conversation, before, limit, sink).await
    }

    /// A chat with one person can't be left, only deleted.
    fn offers(&self) -> Offers {
        Offers {
            join: true,
            mute: true,
            pin: true,
            archive: true,
            leave: true,
            leave_direct: false,
            blocks: true,
            forward: true,
            edit_for: Some(send::EDIT_FOR),
            delete_for: None,
        }
    }

    async fn act(&self, action: Action, sink: Sink) -> Result<Option<String>> {
        self.do_action(action, sink).await
    }

    async fn typing(&self, conversation: &str, active: bool) -> Result<()> {
        use grammers_tl_types as tl;
        let peer = self.peers.input_peer(conversation);
        let request = tl::functions::messages::SetTyping {
            peer: peer.context("the conversation can't be addressed yet")?,
            top_msg_id: None,
            action: match active {
                true => tl::enums::SendMessageAction::SendMessageTypingAction,
                false => tl::enums::SendMessageAction::SendMessageCancelAction,
            },
        };
        // Late, it would be wrong: no waiting and trying again.
        rpc::call(&*self.rpc, &request).await?;
        Ok(())
    }

    async fn members(
        &self,
        conversation: &str,
        typed: &str,
        many: bool,
        sink: Sink,
    ) -> Result<(Vec<Member>, bool)> {
        self.find_members(conversation, typed, many, sink).await
    }

    fn can_download(&self) -> bool {
        true
    }

    async fn download(
        &self,
        conversation: &str,
        message: &RemoteRef,
        media: &Media,
        to: &Path,
    ) -> Result<()> {
        self.download_file(conversation, message, media, to).await
    }

    async fn picture(&self, known: &str) -> Result<Picture> {
        self.own_picture(known).await
    }

    async fn picture_of(&self, name: &str, source: Option<&str>, known: &str) -> Result<Picture> {
        self.picture_of_peer(name, source, known).await
    }

    fn looks_up_links(&self) -> bool {
        true
    }

    /// Telegram has read the page. Looking is for messages from before Meron
    /// showed previews, or from before Telegram had finished.
    async fn preview(
        &self,
        conversation: &str,
        message: &RemoteRef,
        _url: &str,
    ) -> Result<Option<LinkPreview>> {
        self.find_preview(conversation, message).await
    }

    fn prepare(&self, txn: &str, command: Command) -> Result<Prepared> {
        send::prepare(&self.store, txn, command)
    }

    async fn execute(&self, prepared: &Prepared) -> Result<Outcome> {
        self.send(prepared).await
    }

    async fn sign_out(&self) -> Result<()> {
        rpc::call(&*self.rpc, &grammers_tl_types::functions::auth::LogOut {}).await?;
        Ok(())
    }
}
