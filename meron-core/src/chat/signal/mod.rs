//! Signal, over libsignal-service.
//!
//! Meron links to an account as another device, the way Signal's own desktop
//! app does. Signal keeps no history: what other devices have from before
//! stays there, and a message is gone from the server once Meron says it has
//! it.
//!
//! - `network`: the servers.
//! - `keys`: keys and sessions, in the account's private state.
//! - `account`: the rest of that state.
//! - `receive`, `convert`: from an encrypted envelope to a stored batch.
//! - `send`: carrying out commands.
//! - `files`: attachments.
//! - `contact`: beginning a chat, and answering strangers who did.
//! - `library`: contacts, groups, names and repairs.
//! - `sign_in`: linking.
//!
//! No Signal type leaves this module.

mod account;
mod contact;
mod convert;
mod files;
mod keys;
mod library;
mod network;
mod receive;
mod send;
mod sign_in;
#[cfg(test)]
pub(super) mod test_server;
#[cfg(test)]
mod tests;
mod typing;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use libsignal_service::configuration::SignalServers;
use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::adapter::*;
use super::model::{Command, Media, RemoteRef};
use super::store::ChatStore;
use account::{Account, Group};
use network::{Link, Network, Servers, Unlinked};

pub const SERVICE: &str = "signal";

/// Sending waits for a server that may have gone quiet; meanwhile nothing can
/// be received.
const SEND_TIMEOUT: Duration = Duration::from_secs(60);
/// The same for work that asks for more.
const RECOVER_TIMEOUT: Duration = Duration::from_secs(120);

pub struct SignalAdapter {
    shared: Arc<Shared>,
}

struct Shared {
    store: Arc<ChatStore>,
    network: Arc<dyn Network>,
    /// While a run is connected.
    link: Mutex<Option<Arc<dyn Link>>>,
    /// Whether the account no longer has this device.
    unlinked: AtomicBool,
    linking: tokio::sync::Mutex<Option<sign_in::Linking>>,
    /// When the last message was sent: no two may be at the same time.
    last_sent: Mutex<u64>,
    /// When others were last told that this account is writing, by conversation.
    typing: Mutex<HashMap<String, Instant>>,
}

impl Shared {
    fn new(store: Arc<ChatStore>, network: Arc<dyn Network>) -> Arc<Self> {
        Arc::new(Self {
            store,
            network,
            link: Mutex::default(),
            unlinked: AtomicBool::default(),
            linking: tokio::sync::Mutex::default(),
            last_sent: Mutex::default(),
            typing: Mutex::default(),
        })
    }

    fn account(&self) -> Result<Account> {
        Account::load(&self.store)?.context("the account isn't signed in to Signal")
    }

    fn is_signed_in(&self) -> Result<bool> {
        Ok(Account::load(&self.store)?.is_some())
    }
}

impl SignalAdapter {
    /// `staging` picks Signal's separate network for testing, which has
    /// accounts of its own. An account stays on the network it signed in on.
    pub fn new(store: Arc<ChatStore>, staging: bool) -> Self {
        let servers = if staging {
            SignalServers::Staging
        } else {
            SignalServers::Production
        };
        Self::with_network(store, Arc::new(Servers { servers }))
    }

    fn with_network(store: Arc<ChatStore>, network: Arc<dyn Network>) -> Self {
        let shared = Shared::new(store, network);
        if let Err(err) = shared.forget_uploaded() {
            crate::mlog!(
                crate::log::Level::Warn,
                "chat",
                "signal: forgetting uploads: {err:#}"
            );
        }
        Self { shared }
    }

    pub fn is_signed_in(&self) -> Result<bool> {
        self.shared.is_signed_in()
    }
}

/// Run something that can't move between threads, which is most of what
/// libsignal does, on a thread of its own. It stops when this is dropped.
async fn on_thread<T: Send + 'static, F: Future<Output = Result<T>>>(
    work: impl FnOnce() -> F + Send + 'static,
) -> Result<T> {
    let runtime = tokio::runtime::Handle::current();
    let (alive, gone) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::task::spawn_blocking(move || {
        runtime.block_on(async move {
            tokio::select! {
                biased;
                _ = gone => bail!("stopped"),
                result = work() => result,
            }
        })
    });
    let result = task.await?;
    drop(alive);
    result
}

#[async_trait]
impl ChatAdapter for SignalAdapter {
    fn service(&self) -> &'static str {
        SERVICE
    }

    fn identity(&self) -> Result<Option<String>> {
        Ok(Account::load(&self.shared.store)?.map(|account| account.me()))
    }

    fn name(&self) -> Result<Option<String>> {
        match Account::load(&self.shared.store)? {
            Some(account) => self.shared.store.actor_name(&account.me()),
            None => Ok(None),
        }
    }

    fn is_signed_out(&self, err: &anyhow::Error) -> bool {
        err.is::<Unlinked>()
    }

    /// As a new device it has keys and sessions of its own. Those of other
    /// people stay, to notice when they change.
    fn is_session(&self, space: &str) -> bool {
        keys::is_session(space)
            || [account::ACCOUNT, account::STORAGE, account::ASKED].contains(&space)
    }

    fn sync_mode(&self) -> SyncMode {
        SyncMode::Queue
    }

    async fn authenticate(&self, input: AuthInput) -> Result<AuthStep> {
        self.shared.sign_in(input).await
    }

    async fn run(&self, _checkpoint: Option<Vec<u8>>, sink: Sink) -> Result<()> {
        let shared = self.shared.clone();
        on_thread(move || async move { shared.receive(sink).await }).await
    }

    async fn recover(&self, job: RecoveryJob, sink: Sink) -> Result<()> {
        let shared = self.shared.clone();
        on_thread(move || async move {
            tokio::time::timeout(RECOVER_TIMEOUT, shared.recover(job, sink))
                .await
                .context("Signal took too long to answer")?
        })
        .await
    }

    /// Signal has none to give.
    async fn load_history(
        &self,
        _conversation: &str,
        _before: Option<i64>,
        _limit: u32,
        _sink: Sink,
    ) -> Result<()> {
        Ok(())
    }

    /// The rest belongs to the phone: it is kept in records of which Meron
    /// knows only a part, and would lose the others by changing one.
    fn offers(&self) -> Offers {
        Offers {
            join: true,
            edit_for: Some(send::CHANGE_FOR),
            delete_for: Some(send::CHANGE_FOR),
            ..Offers::default()
        }
    }

    async fn act(&self, action: Action, sink: Sink) -> Result<Option<String>> {
        let shared = self.shared.clone();
        on_thread(move || async move {
            let act = async {
                match action {
                    Action::Join { address } => shared.write_to(&address, sink).await,
                    Action::WriteTo { actor } => shared.write_to_actor(&actor, None, sink).await,
                    Action::Accept { conversation } => {
                        shared.accept(&conversation, sink).await?;
                        Ok(Some(conversation))
                    }
                    Action::Decline {
                        conversation,
                        block,
                    } => {
                        shared.decline(&conversation, block, sink).await?;
                        Ok(None)
                    }
                    _ => bail!("Meron can't do this here yet"),
                }
            };
            tokio::time::timeout(RECOVER_TIMEOUT, act)
                .await
                .context("Signal took too long to answer")?
        })
        .await
    }

    async fn typing(&self, conversation: &str, active: bool) -> Result<()> {
        let shared = self.shared.clone();
        let conversation = conversation.to_string();
        on_thread(move || async move { shared.tell_typing(&conversation, active).await }).await
    }

    async fn members(
        &self,
        conversation: &str,
        _typed: &str,
        _many: bool,
        _sink: Sink,
    ) -> Result<(Vec<Member>, bool)> {
        let store = &self.shared.store;
        let group = Group::load(store, conversation)?;
        let mut members = Vec::new();
        for id in group.context("nobody knows who is in it")?.members {
            // Who has no name yet isn't suggested, only listed.
            members.push(Member {
                name: store.actor_name(&id)?.unwrap_or_default(),
                id,
                ..Member::default()
            });
        }
        Ok((members, true))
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
        self.shared.download(media, to).await
    }

    async fn picture(&self, known: &str) -> Result<Picture> {
        let me = self.shared.account()?.me();
        self.picture_of(&me, None, known).await
    }

    /// Signal doesn't tell of new pictures, so it is always asked.
    async fn picture_of(&self, name: &str, _source: Option<&str>, known: &str) -> Result<Picture> {
        let shared = self.shared.clone();
        let (name, known) = (name.to_string(), known.to_string());
        on_thread(move || async move {
            tokio::time::timeout(RECOVER_TIMEOUT, shared.find_picture(&name, &known))
                .await
                .context("Signal took too long to answer")?
        })
        .await
    }

    fn prepare(&self, txn: &str, command: Command) -> Result<Prepared> {
        self.shared.prepare(txn, command)
    }

    async fn execute(&self, prepared: &Prepared) -> Result<Outcome> {
        let shared = self.shared.clone();
        let prepared = prepared.clone();
        on_thread(move || async move {
            // Receiving goes on meanwhile.
            if let Some(outcome) = shared.upload(&prepared).await? {
                return Ok(outcome);
            }
            tokio::time::timeout(SEND_TIMEOUT, shared.execute(prepared))
                .await
                .context("Signal took too long to answer")?
        })
        .await
    }

    async fn sign_out(&self) -> Result<()> {
        let shared = self.shared.clone();
        on_thread(move || async move {
            let link = match shared.link() {
                Ok(link) => link,
                Err(_) => match shared.network.connect(&shared.account()?).await {
                    Ok(connection) => connection.link,
                    // There is nothing left to end.
                    Err(err) if err.is::<Unlinked>() => return Ok(()),
                    Err(err) => return Err(err),
                },
            };
            link.unlink().await
        })
        .await
    }
}
