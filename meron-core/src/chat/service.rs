//! Every chat account of the profile, running: what the `chat.*` commands
//! work on.

use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{RwLock, broadcast, watch};

use super::accounts::Accounts;
use super::adapter::{AuthInput, AuthStep, ChatAdapter, Ephemeral};
use super::model::ConversationKind;
use super::runtime::{AccountRuntime, expire, now_ms};
use super::store::{ChatEvent, ChatStore, MessageRow};
use super::telegram::{self, ApiCredentials, TelegramAdapter};
use super::view::{ChatPreview, preview};
use crate::log::Level;

/// What the user calls the account, or the service does.
const NAME: &str = "name";
/// The account whose session a finished sign-in is to replace.
const JOINS: &str = "joins";
const GIVEN_UP: &str = "signing in was given up";
/// Changes this close together are told as one: a first sync brings thousands.
const GATHER: Duration = Duration::from_millis(100);
/// How long a message has to be read, in an open chat or on another device,
/// before it is announced.
const ANNOUNCE_AFTER: Duration = Duration::from_secs(1);

/// The services this build has, and how to reach them.
pub trait Services: Send + Sync {
    fn names(&self) -> Vec<&'static str>;
    /// The adapter for an account, and whether it is signed in.
    fn adapter(
        &self,
        service: &str,
        store: &Arc<ChatStore>,
    ) -> Result<(Arc<dyn ChatAdapter>, bool)>;
}

/// The real ones.
pub struct BuiltIn;

impl Services for BuiltIn {
    fn names(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if ApiCredentials::from_env().is_some() {
            names.push(telegram::SERVICE);
        }
        names.push(super::signal::SERVICE);
        names
    }

    fn adapter(
        &self,
        service: &str,
        store: &Arc<ChatStore>,
    ) -> Result<(Arc<dyn ChatAdapter>, bool)> {
        match service {
            telegram::SERVICE => {
                let credentials = ApiCredentials::from_env()
                    .context("this build of Meron has no Telegram API ID")?;
                let adapter = TelegramAdapter::new(store.clone(), credentials)?;
                let signed_in = adapter.is_signed_in()?;
                Ok((Arc::new(adapter), signed_in))
            }
            super::signal::SERVICE => {
                let staging = std::env::var("MERON_SIGNAL_STAGING").is_ok_and(|on| on == "1");
                let adapter = super::signal::SignalAdapter::new(store.clone(), staging);
                let signed_in = adapter.is_signed_in()?;
                Ok((Arc::new(adapter), signed_in))
            }
            _ => bail!("this build of Meron doesn't support {service}"),
        }
    }
}

/// Something a window showing chats wants to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// These chats changed; none named means any may have, or the account did.
    Changed { account: String, chats: Vec<i64> },
    /// Unread messages came in that the user should hear of. Replaces what was
    /// said of the chat before.
    Arrived {
        account: String,
        chat: i64,
        title: String,
        /// How many the user was told of and hasn't read.
        count: usize,
        /// The newest of them, and who wrote it if the title doesn't say.
        message: i64,
        sender: String,
        text: String,
        /// What it is when it has no words, as in a chat's preview.
        kind: String,
    },
    /// Nothing announced is unread any more in a chat, or, for 0, the account
    /// is gone.
    Settled { account: String, chat: i64 },
    Typing {
        account: String,
        chat: i64,
        name: String,
    },
    /// The service refused a change to a message, for this reason.
    Refused {
        account: String,
        chat: i64,
        /// What an edit would have made of the message.
        text: String,
        reason: String,
    },
}

pub type Listener = Arc<dyn Fn(News) + Send + Sync>;

struct Account {
    service: String,
    store: Arc<ChatStore>,
    /// `None` when it couldn't be started, for `problem`.
    runtime: RwLock<Option<AccountRuntime>>,
    adapter: Option<Arc<dyn ChatAdapter>>,
    problem: String,
    listening: tokio::task::AbortHandle,
    /// Done here when there is no runtime to do it.
    expiring: Option<tokio::task::AbortHandle>,
    /// Whether it is being removed, which nothing should hold up.
    closing: watch::Sender<bool>,
}

impl Drop for Account {
    fn drop(&mut self) {
        self.listening.abort();
        if let Some(expiring) = &self.expiring {
            expiring.abort();
        }
    }
}

/// One step at a time, and empty once it is over.
type Attempt = Arc<tokio::sync::Mutex<Option<SignIn>>>;

struct SignIn {
    service: String,
    store: Arc<ChatStore>,
    adapter: Arc<dyn ChatAdapter>,
}

/// An account, as a list of them shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountInfo {
    pub id: String,
    pub service: String,
    pub name: String,
    pub unread: i64,
    /// Why it isn't syncing, or empty.
    pub problem: String,
    /// Whether that is because its session has ended: it needs signing in to
    /// again.
    pub signed_out: bool,
}

pub struct Chats {
    accounts: Accounts,
    services: Box<dyn Services>,
    listener: Listener,
    running: Mutex<BTreeMap<String, Arc<Account>>>,
    /// By the account's id. One given up is no longer here, though a step of
    /// it may still be on its way.
    sign_ins: Mutex<HashMap<String, Attempt>>,
    /// Held while a signed-in account joins the others, or one leaves.
    adding: tokio::sync::Mutex<()>,
}

impl Chats {
    /// Start every account. One that can't start is still listed, with the
    /// reason, and holds up none of the others.
    pub async fn start(
        accounts: Accounts,
        services: Box<dyn Services>,
        listener: Listener,
    ) -> Result<Arc<Self>> {
        let chats = Arc::new(Self {
            accounts,
            services,
            listener,
            running: Mutex::default(),
            sign_ins: Mutex::default(),
            adding: Default::default(),
        });
        let ids = chats.accounts.list()?;
        // Before the accounts they are for are started.
        for id in &ids {
            if let Err(err) = chats.finish_joining(id) {
                crate::mlog!(Level::Warn, "chat", "sign-in {id}: {err:#}");
            }
        }
        for id in chats.accounts.list()? {
            if let Err(err) = chats.open(&id).await {
                crate::mlog!(Level::Warn, "chat", "account {id}: {err:#}");
            }
        }
        Ok(chats)
    }

    /// Finish what [`Chats::join`] began before Meron went away.
    fn finish_joining(&self, id: &str) -> Result<()> {
        let (service, store) = self.accounts.open_account(id)?;
        let Some(account) = store.meta(JOINS)? else {
            return Ok(());
        };
        if self.accounts.list()?.contains(&account) {
            let (_, old) = self.accounts.open_account(&account)?;
            let (adapter, _) = self.services.adapter(&service, &store)?;
            old.adopt_session(&store, id, |space| adapter.is_session(space))?;
        }
        drop(store);
        self.accounts.remove(id)
    }

    async fn open(&self, id: &str) -> Result<()> {
        let (service, store) = self.accounts.open_account(id)?;
        // Before anyone can read them.
        store.remove_expired(now_ms())?;
        match self.services.adapter(&service, &store) {
            Ok((adapter, true)) => self.run(id, service, store, Ok(adapter)).await,
            // Signing in was cut short, so there is nothing in it yet.
            Ok((adapter, false)) => {
                drop((adapter, store));
                self.accounts.remove(id)
            }
            Err(err) => self.run(id, service, store, Err(err)).await,
        }
    }

    async fn run(
        &self,
        id: &str,
        service: String,
        store: Arc<ChatStore>,
        adapter: Result<Arc<dyn ChatAdapter>>,
    ) -> Result<()> {
        // Before it runs, to miss nothing.
        let listening = {
            let (id, listener) = (id.to_string(), self.listener.clone());
            let changes = listen(
                id.clone(),
                store.clone(),
                store.subscribe(),
                listener.clone(),
            );
            let arrivals = announce(id, store.clone(), store.subscribe(), listener);
            tokio::spawn(async { tokio::join!(changes, arrivals) }).abort_handle()
        };
        let (adapter, runtime, problem) = match adapter {
            Ok(adapter) => {
                let runtime = AccountRuntime::start(store.clone(), adapter.clone()).await?;
                (Some(adapter), Some(runtime), String::new())
            }
            Err(err) => (None, None, format!("{err:#}")),
        };
        let expiring = match runtime {
            Some(_) => None,
            None => Some(tokio::spawn(expire(store.clone())).abort_handle()),
        };
        let account = Account {
            service,
            store,
            runtime: RwLock::new(runtime),
            adapter,
            problem,
            listening,
            expiring,
            closing: watch::Sender::new(false),
        };
        self.running().insert(id.to_string(), Arc::new(account));
        self.changed(id);
        Ok(())
    }

    fn running(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Arc<Account>>> {
        self.running.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn sign_ins(&self) -> std::sync::MutexGuard<'_, HashMap<String, Attempt>> {
        self.sign_ins.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn changed(&self, account: &str) {
        (self.listener)(News::Changed {
            account: account.into(),
            chats: Vec::new(),
        });
    }

    pub fn services(&self) -> Vec<&'static str> {
        self.services.names()
    }

    pub async fn accounts(&self) -> Result<Vec<AccountInfo>> {
        let accounts: Vec<_> = {
            let running = self.running();
            running
                .iter()
                .map(|(id, account)| (id.clone(), account.clone()))
                .collect()
        };
        let mut infos = Vec::new();
        for (id, account) in accounts {
            let (problem, signed_out) = match &*account.runtime.read().await {
                Some(runtime) => (runtime.problem(), runtime.is_signed_out()),
                None => (account.problem.clone(), false),
            };
            let store = account.store.clone();
            let (name, unread) = tokio::task::spawn_blocking(move || {
                anyhow::Ok((store.meta(NAME)?.unwrap_or_default(), store.unread_chats()?))
            })
            .await??;
            infos.push(AccountInfo {
                id,
                service: account.service.clone(),
                name,
                unread,
                problem,
                signed_out,
            });
        }
        Ok(infos)
    }

    /// The stores to read: one account's, or everyone's.
    pub fn stores(&self, account: Option<&str>) -> Result<Vec<(String, Arc<ChatStore>)>> {
        match account {
            Some(id) => Ok(vec![(id.to_string(), self.store(id)?)]),
            None => Ok(self
                .running()
                .iter()
                .map(|(id, account)| (id.clone(), account.store.clone()))
                .collect()),
        }
    }

    pub fn store(&self, account: &str) -> Result<Arc<ChatStore>> {
        Ok(self.account(account)?.store.clone())
    }

    fn account(&self, id: &str) -> Result<Arc<Account>> {
        let account = self.running().get(id).cloned();
        account.context("the chat account is gone")
    }

    /// Fetch about `limit` messages older than `before`, or the newest, from
    /// the service into the store.
    pub async fn load_history(
        &self,
        account: &str,
        conversation: &str,
        before: Option<i64>,
        limit: u32,
    ) -> Result<()> {
        let account = self.account(account)?;
        let mut closing = account.closing.subscribe();
        let fetch = async {
            let runtime = account.runtime.read().await;
            let runtime = runtime.as_ref().context("the account isn't connected")?;
            runtime.load_history(conversation, before, limit).await
        };
        tokio::select! {
            fetched = fetch => fetched,
            _ = closing.wait_for(|closing| *closing) => bail!("the chat account is gone"),
        }
    }

    /// Begin adding an account. Returns what to call the attempt in
    /// [`Chats::continue_sign_in`].
    pub async fn begin_sign_in(&self, service: &str) -> Result<(String, AuthStep)> {
        if !self.services().contains(&service) {
            bail!("this build of Meron doesn't support {service}");
        }
        let (id, store) = self.accounts.create(service)?;
        let begun = match self.services.adapter(service, &store) {
            Ok((adapter, _)) => match adapter.authenticate(AuthInput::Start).await {
                Ok(step) => Ok((adapter, step)),
                Err(err) => Err(err),
            },
            Err(err) => Err(err),
        };
        let (adapter, step) = match begun {
            Ok(begun) => begun,
            Err(err) => {
                drop(store);
                self.accounts.remove(&id)?;
                return Err(err);
            }
        };
        let sign_in = SignIn {
            service: service.into(),
            store,
            adapter,
        };
        let attempt = Arc::new(tokio::sync::Mutex::new(Some(sign_in)));
        self.sign_ins().insert(id.clone(), attempt.clone());
        let mut slot = attempt.lock().await;
        self.finish_if_done(&id, &mut slot, step).await
    }

    /// Returns the attempt's name again or, once done, the account's id.
    pub async fn continue_sign_in(&self, id: &str, input: AuthInput) -> Result<(String, AuthStep)> {
        let attempt = self.sign_ins().get(id).cloned();
        let attempt = attempt.context(GIVEN_UP)?;
        let mut slot = attempt.lock().await;
        let step = {
            let sign_in = slot.as_ref().context(GIVEN_UP)?;
            sign_in.adapter.authenticate(input).await?
        };
        self.finish_if_done(id, &mut slot, step).await
    }

    async fn finish_if_done(
        &self,
        id: &str,
        slot: &mut Option<SignIn>,
        step: AuthStep,
    ) -> Result<(String, AuthStep)> {
        let AuthStep::Done { remote_id, name } = &step else {
            return Ok((id.into(), step));
        };
        if self.sign_ins().remove(id).is_none() {
            // Given up while the service was letting us in. Whoever did waits
            // for the slot, to end the session and remove the account.
            bail!(GIVEN_UP);
        }
        let sign_in = slot.take().context(GIVEN_UP)?;
        // Two at once must not both find that they are the first.
        let _adding = self.adding.lock().await;
        let name = if name.is_empty() { remote_id } else { name };
        let Some((known, account)) = self.find(&sign_in.service, remote_id) else {
            sign_in.store.set_meta(NAME, name)?;
            self.run(id, sign_in.service, sign_in.store, Ok(sign_in.adapter))
                .await?;
            return Ok((id.into(), step));
        };
        let runtime = account.runtime.read().await;
        let ended = runtime
            .as_ref()
            .is_some_and(|runtime| runtime.is_signed_out());
        drop(runtime);
        if !ended {
            if let Err(err) = sign_in.adapter.sign_out().await {
                crate::mlog!(Level::Warn, "chat", "ending a second session: {err:#}");
            }
            drop(sign_in);
            self.accounts.remove(id)?;
            bail!("This account has already been added");
        }
        account.store.set_meta(NAME, name)?;
        self.join(id, sign_in, &known, account).await?;
        Ok((known, step))
    }

    /// This person's account, if it is here.
    fn find(&self, service: &str, identity: &str) -> Option<(String, Arc<Account>)> {
        let running = self.running();
        let found = running.iter().find(|(_, account)| {
            let known = account.adapter.as_ref().map(|adapter| adapter.identity());
            account.service == service
                && matches!(known, Some(Ok(Some(known))) if known == identity)
        });
        found.map(|(id, account)| (id.clone(), account.clone()))
    }

    /// Give an account whose session has ended the one just signed in to, so
    /// that everything in it stays.
    async fn join(
        &self,
        id: &str,
        sign_in: SignIn,
        known: &str,
        account: Arc<Account>,
    ) -> Result<()> {
        let SignIn {
            service,
            store: new,
            adapter,
        } = sign_in;
        // From here on, the next start finishes it if this doesn't.
        new.set_meta(JOINS, known)?;
        account.closing.send_replace(true);
        let runtime = account.runtime.write().await.take();
        let store = account.store.clone();
        let hand_over = async {
            if let Some(runtime) = runtime {
                runtime.stop().await?;
            }
            // Nor may a send on its way out write to the old session.
            let _turn = store.private_turn.clone().lock_owned().await;
            store.adopt_session(&new, id, |space| adapter.is_session(space))
        };
        if let Err(err) = hand_over.await {
            let problem = Err(anyhow::anyhow!("{err:#}"));
            self.run(known, service, store, problem).await?;
            return Err(err);
        }
        drop((account, adapter, new));
        if let Err(err) = self.accounts.remove(id) {
            crate::mlog!(Level::Warn, "chat", "sign-in {id}: {err:#}");
        }
        let adapter = self.services.adapter(&service, &store);
        self.run(known, service, store, adapter.map(|(adapter, _)| adapter))
            .await
    }

    /// Give up on adding an account, leaving nothing of it.
    pub async fn cancel_sign_in(&self, id: &str) -> Result<()> {
        let Some(attempt) = self.sign_ins().remove(id) else {
            return Ok(());
        };
        let Some(sign_in) = attempt.lock().await.take() else {
            return Ok(());
        };
        // The service may have let it in by now.
        if !matches!(sign_in.adapter.identity(), Ok(None))
            && let Err(err) = sign_in.adapter.sign_out().await
        {
            crate::mlog!(Level::Warn, "chat", "ending an unwanted session: {err:#}");
        }
        drop(sign_in);
        self.accounts.remove(id)
    }

    /// End the account's session and remove everything stored for it. When the
    /// service can't be told, that is an error unless `anyway`: the session
    /// would stay open there.
    pub async fn sign_out(&self, id: &str, anyway: bool) -> Result<()> {
        let account = self.account(id)?;
        let told = match &account.adapter {
            Some(adapter) => adapter.sign_out().await,
            None => Err(anyhow::anyhow!("{}", account.problem)),
        };
        if let Err(err) = told {
            if !anyway {
                return Err(err);
            }
            crate::mlog!(Level::Warn, "chat", "account {id}: signing out: {err:#}");
        }
        let _adding = self.adding.lock().await;
        if !Arc::ptr_eq(&account, &self.account(id)?) {
            bail!("the account was just signed in to again");
        }
        account.closing.send_replace(true);
        let runtime = account.runtime.write().await.take();
        if let Some(runtime) = runtime {
            runtime.stop().await?;
        }
        self.running().remove(id);
        drop(account);
        let removed = self.accounts.remove(id);
        self.changed(id);
        (self.listener)(News::Settled {
            account: id.into(),
            chat: 0,
        });
        removed
    }
}

/// Tell of messages that come in and stay unread, and when they were read.
async fn announce(
    account: String,
    store: Arc<ChatStore>,
    mut events: broadcast::Receiver<ChatEvent>,
    listener: Listener,
) {
    use broadcast::error::RecvError;
    // By chat: what the user was told of.
    let mut told: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut arrived = Vec::new();
    let mut due = None;
    loop {
        let wait = async {
            match due {
                Some(due) => tokio::time::sleep_until(due).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            event = events.recv() => {
                let changed = match event {
                    Ok(ChatEvent::Arrived(ids)) => {
                        arrived.extend(ids);
                        due.get_or_insert(tokio::time::Instant::now() + ANNOUNCE_AFTER);
                        continue;
                    }
                    Ok(ChatEvent::Changed(ids)) => ids,
                    Err(RecvError::Lagged(_)) => told.keys().copied().collect(),
                    Err(RecvError::Closed) => return,
                    Ok(_) => continue,
                };
                for chat in changed {
                    let Some(ids) = told.get_mut(&chat) else {
                        continue;
                    };
                    ids.retain(|id| store.is_news(*id).unwrap_or(true));
                    if ids.is_empty() {
                        told.remove(&chat);
                        listener(News::Settled { account: account.clone(), chat });
                    }
                }
            }
            () = wait => {
                due = None;
                let mut chats = BTreeSet::new();
                for id in std::mem::take(&mut arrived) {
                    let news = store.is_news(id).unwrap_or(false);
                    if news && let Ok(Some(message)) = store.message(id)
                        // Somebody joining is no message.
                        && message.content.notice.is_none()
                    {
                        told.entry(message.conversation_id).or_default().push(id);
                        chats.insert(message.conversation_id);
                    }
                }
                for chat in chats {
                    match arrival(&store, &account, chat, &told[&chat]) {
                        Ok(Some(news)) => listener(news),
                        Ok(None) => {}
                        Err(err) => crate::mlog!(Level::Warn, "chat", "a notification: {err:#}"),
                    }
                }
            }
        }
    }
}

fn arrival(store: &ChatStore, account: &str, chat: i64, messages: &[i64]) -> Result<Option<News>> {
    let mut newest = None;
    for id in messages {
        let message = store.message(*id)?;
        if message.as_ref().map(|row| row.position)
            > newest.as_ref().map(|row: &MessageRow| row.position)
        {
            newest = message;
        }
    }
    let (Some(row), Some(message)) = (store.conversation(chat)?, newest) else {
        return Ok(None);
    };
    let id = message.id;
    let ChatPreview {
        text,
        sender_name,
        kind,
        ..
    } = preview(message);
    Ok(Some(News::Arrived {
        account: account.into(),
        chat,
        count: messages.len(),
        message: id,
        sender: match row.kind {
            ConversationKind::Group => sender_name,
            _ => String::new(),
        },
        title: row.title,
        text,
        kind,
    }))
}

/// Pass on what happens in an account's store.
async fn listen(
    account: String,
    store: Arc<ChatStore>,
    mut events: broadcast::Receiver<ChatEvent>,
    listener: Listener,
) {
    use broadcast::error::RecvError;
    loop {
        let mut chats = BTreeSet::new();
        // Missed some: anything may have changed.
        let mut all = false;
        let mut take = |event| match event {
            Ok(ChatEvent::Changed(ids)) => {
                chats.extend(ids);
                true
            }
            Ok(ChatEvent::Ephemeral(Ephemeral::Typing {
                conversation,
                actor,
            })) => {
                if let Ok(Some(chat)) = store.conversation_id(&conversation) {
                    let name = store.actor_name(&actor).ok().flatten();
                    listener(News::Typing {
                        account: account.clone(),
                        chat,
                        name: name.unwrap_or_default(),
                    });
                }
                true
            }
            Ok(ChatEvent::Refused {
                conversation,
                text,
                reason,
            }) => {
                listener(News::Refused {
                    account: account.clone(),
                    chat: conversation,
                    text,
                    reason,
                });
                true
            }
            Ok(ChatEvent::Arrived(_)) => true,
            Ok(ChatEvent::Status) | Err(RecvError::Lagged(_)) => {
                all = true;
                true
            }
            Err(RecvError::Closed) => false,
        };
        if !take(events.recv().await) {
            return;
        }
        let gathered = tokio::time::sleep(GATHER);
        tokio::pin!(gathered);
        loop {
            tokio::select! {
                () = &mut gathered => break,
                event = events.recv() => if !take(event) { return },
            }
        }
        if all || !chats.is_empty() {
            listener(News::Changed {
                account: account.clone(),
                chats: if all {
                    Vec::new()
                } else {
                    chats.into_iter().collect()
                },
            });
        }
    }
}

#[cfg(test)]
mod tests;
