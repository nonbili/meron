//! Every chat account of the profile, running: what the `chat.*` commands
//! work on.

use anyhow::{Context, Result, bail};
use futures::{StreamExt, TryStreamExt};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{RwLock, broadcast, watch};

use super::accounts::Accounts;
use super::adapter::{
    Action, AuthInput, AuthStep, ChatAdapter, Ephemeral, Member, Offers, Picture, Trust,
    VerifyInput, VerifyStep,
};
use super::members;
use super::model::{ConversationKind, LinkPreview};
use super::runtime::{AccountRuntime, expire, now_ms};
use super::store::{ChatEvent, ChatStore, MessageRow, Want, source_id};
use super::telegram::{self, ApiCredentials, TelegramAdapter};
use super::text::link_to_look_up;
use super::view::{ChatMember, ChatMembers, ChatPreview, file_key, picture_key, preview};
use crate::log::Level;
use crate::store::ChatWallpaper;

/// What the user calls the account, or the service does.
const NAME: &str = "name";
/// Set while the user wants no notifications of the account.
const MUTED: &str = "muted";
/// Set while the user wants the account to stay disconnected.
const PAUSED: &str = "paused";
/// The background of the account's chats, as JSON.
const WALLPAPER: &str = "wallpaper";
const IS_PAUSED: &str = "This account is paused";
/// The account whose session a finished sign-in is to replace.
const JOINS: &str = "joins";
/// Set in a new account's store until it is known whether it is a new account:
/// which ones its session may be for, as theirs had ended when it began.
const ADDING: &str = "adding";
/// Set there instead once its session is only to be ended. It must never become
/// an account, not even when the one it doubles was removed.
const DUPLICATE: &str = "duplicate";
const GIVEN_UP: &str = "signing in was given up";
const DOWNLOADS: usize = 4;
/// How many pictures and links to look up at once, for each account.
const LOOKUPS: usize = 4;
/// Changes this close together are told as one: a first sync brings thousands.
const GATHER: Duration = Duration::from_millis(100);
/// How long a message has to be read, in an open chat or on another device,
/// before it is announced.
const ANNOUNCE_AFTER: Duration = Duration::from_secs(1);
/// How often to see whether an account's picture is still the same.
const PICTURE_EVERY: Duration = Duration::from_secs(12 * 60 * 60);
/// When to try again if it couldn't be asked for: at first soon, as the account
/// may still be connecting, and ever later up to the longest.
const PICTURE_AGAIN: Duration = Duration::from_secs(5);
const PICTURE_AGAIN_AT_MOST: Duration = Duration::from_secs(60 * 60);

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
        vec![
            telegram::SERVICE,
            super::signal::SERVICE,
            super::matrix::SERVICE,
        ]
    }

    fn adapter(
        &self,
        service: &str,
        store: &Arc<ChatStore>,
    ) -> Result<(Arc<dyn ChatAdapter>, bool)> {
        match service {
            telegram::SERVICE => {
                let adapter = TelegramAdapter::new(store.clone(), ApiCredentials::from_env())?;
                let signed_in = adapter.is_signed_in()?;
                Ok((Arc::new(adapter), signed_in))
            }
            super::signal::SERVICE => {
                let staging = std::env::var("MERON_SIGNAL_STAGING").is_ok_and(|on| on == "1");
                let adapter = super::signal::SignalAdapter::new(store.clone(), staging);
                let signed_in = adapter.is_signed_in()?;
                Ok((Arc::new(adapter), signed_in))
            }
            super::matrix::SERVICE => {
                let adapter = super::matrix::MatrixAdapter::new(store.clone());
                let signed_in = adapter.is_signed_in()?;
                Ok((Arc::new(adapter), signed_in))
            }
            _ => bail!("this build of Meron doesn't support {service}"),
        }
    }
}

/// Those of others that are named, for a host that can't run the rest.
pub struct Only<S>(pub S, pub &'static [&'static str]);

impl<S: Services> Services for Only<S> {
    fn names(&self) -> Vec<&'static str> {
        let mut names = self.0.names();
        names.retain(|name| self.1.contains(name));
        names
    }

    fn adapter(
        &self,
        service: &str,
        store: &Arc<ChatStore>,
    ) -> Result<(Arc<dyn ChatAdapter>, bool)> {
        if !self.1.contains(&service) {
            bail!("{service} isn't available here");
        }
        self.0.adapter(service, store)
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
        /// Whether it can be answered as it is: not one that waits to be let in.
        can_send: bool,
    },
    /// Messages that were announced in a chat are read or gone, and these are
    /// left. For chat 0, that goes for the whole account.
    Settled {
        account: String,
        chat: i64,
        left: Vec<i64>,
        /// The last message it knows of: one that came later, which may be
        /// heard of first, isn't settled by it. 0 for chat 0.
        until: i64,
    },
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

impl News {
    /// As windows get it: a name, and the details. `is_quiet` says whether it is
    /// a time without notifications.
    pub fn event(self, is_quiet: impl FnOnce() -> bool) -> (&'static str, Value) {
        match self {
            Self::Changed { account, chats } => (
                "chat.changed",
                json!({ "account_id": account, "chat_ids": chats }),
            ),
            Self::Arrived {
                account,
                chat,
                title,
                count,
                message,
                sender,
                text,
                kind,
                can_send,
            } => (
                "chat.arrived",
                json!({
                    "account_id": account, "chat_id": chat, "title": title, "count": count,
                    "message_id": message, "sender": sender, "text": text, "kind": kind,
                    "quiet": is_quiet(), "can_send": can_send,
                }),
            ),
            Self::Settled {
                account,
                chat,
                left,
                until,
            } => (
                "chat.settled",
                json!({ "account_id": account, "chat_id": chat, "left": left, "until": until }),
            ),
            Self::Typing {
                account,
                chat,
                name,
            } => (
                "chat.typing",
                json!({ "account_id": account, "chat_id": chat, "name": name }),
            ),
            Self::Refused {
                account,
                chat,
                text,
                reason,
            } => (
                "chat.refused",
                json!({
                    "account_id": account, "chat_id": chat, "text": text, "reason": reason,
                }),
            ),
        }
    }
}

/// What passes on the changes in an account's store. It goes on while the
/// account sleeps, as it knows which messages were announced.
struct Listening {
    task: tokio::task::AbortHandle,
    /// Whether to leave out its notifications.
    muted: watch::Sender<bool>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Account {
    service: String,
    store: Arc<ChatStore>,
    /// `None` when it is paused or asleep, or couldn't be started, for
    /// `problem`.
    runtime: RwLock<Option<AccountRuntime>>,
    adapter: Option<Arc<dyn ChatAdapter>>,
    /// Whether it is to have neither of those. Some adapters stay connected for
    /// as long as they exist.
    paused: bool,
    /// Whose account it is, while there is no adapter to say so.
    identity: Option<String>,
    problem: String,
    /// How many are signing it out.
    leaving: AtomicUsize,
    /// Whether it was to connect anew meanwhile, which waits for that.
    put_off: AtomicBool,
    listening: Arc<Listening>,
    /// Keeps the account's own picture up to date, and fetches others.
    picture: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Done here when there is no runtime to do it.
    expiring: Option<tokio::task::AbortHandle>,
    /// Whether it is being removed or paused, which nothing should hold up.
    closing: watch::Sender<bool>,
}

impl Drop for Account {
    fn drop(&mut self) {
        let picture = self.picture.get_mut();
        if let Some(picture) = picture.unwrap_or_else(|err| err.into_inner()) {
            picture.abort();
        }
        if let Some(expiring) = &self.expiring {
            expiring.abort();
        }
    }
}

impl Account {
    /// What to tell whoever was waiting for it when it closed.
    fn why_closed(&self) -> &'static str {
        match is_set(&self.store, PAUSED) {
            Ok(true) => IS_PAUSED,
            _ => "the chat account is gone",
        }
    }

    /// Returns once nothing writes the picture any more.
    async fn stop_picture(&self) {
        let picture = {
            let mut held = self.picture.lock().unwrap_or_else(|err| err.into_inner());
            held.take()
        };
        if let Some(picture) = picture {
            picture.abort();
            let _ = picture.await;
        }
    }
}

/// An account being signed out, which must not be started anew meanwhile.
struct Leaving(Arc<Account>);

impl Drop for Leaving {
    fn drop(&mut self) {
        self.0.leaving.fetch_sub(1, Ordering::SeqCst);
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
    /// Whether its messages come without notifications.
    pub muted: bool,
    /// Whether it is disconnected because the user wants that.
    pub paused: bool,
    pub can_download: bool,
    pub offers: Offers,
    pub trust: Trust,
    pub locked: bool,
    /// Where windows find its picture, or empty.
    pub avatar: String,
    pub wallpaper: Option<ChatWallpaper>,
}

pub struct Chats {
    accounts: Accounts,
    services: Box<dyn Services>,
    listener: Listener,
    running: Mutex<BTreeMap<String, Arc<Account>>>,
    /// By the account's id. One given up is no longer here, though a step of
    /// it may still be on its way. With when it was last heard of.
    sign_ins: Mutex<HashMap<String, (Attempt, Instant)>>,
    /// Held while a signed-in account joins the others, or one leaves.
    adding: tokio::sync::Mutex<()>,
    /// How many files may be fetched at once.
    downloads: tokio::sync::Semaphore,
    /// Those being fetched, by account, message and file: who asks for one
    /// again waits for it.
    fetching: Mutex<HashMap<(String, i64, String), Weak<tokio::sync::Mutex<()>>>>,
    members: Mutex<members::Known>,
    /// Whether nothing is to stay connected, as in an app nobody looks at.
    asleep: AtomicBool,
}

/// After this long it is no longer true.
const TELL_TYPING: Duration = Duration::from_secs(8);
/// How long to wait for who is in a chat.
const LIST_MEMBERS: Duration = Duration::from_secs(30);

/// A file being fetched, removed unless it was moved to its place.
struct Unfinished(PathBuf);

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Chats {
    /// Start every account. One that can't start is still listed, with the
    /// reason, and holds up none of the others.
    pub async fn start(
        accounts: Accounts,
        services: Box<dyn Services>,
        listener: Listener,
    ) -> Result<Arc<Self>> {
        Self::start_as(accounts, services, listener, false).await
    }

    /// [`Chats::start`], but if `asleep` without connecting: see
    /// [`Chats::set_asleep`].
    pub async fn start_as(
        accounts: Accounts,
        services: Box<dyn Services>,
        listener: Listener,
        asleep: bool,
    ) -> Result<Arc<Self>> {
        let chats = Arc::new(Self {
            accounts,
            services,
            listener,
            running: Mutex::default(),
            sign_ins: Mutex::default(),
            members: Mutex::default(),
            adding: Default::default(),
            downloads: tokio::sync::Semaphore::new(DOWNLOADS),
            fetching: Mutex::default(),
            asleep: AtomicBool::new(asleep),
        });
        let ids = chats.accounts.list()?;
        // Before the accounts they are for are started.
        let mut unfinished = Vec::new();
        let mut duplicates = Vec::new();
        for id in &ids {
            match chats.finish_joining(id) {
                Ok(false) => {}
                Ok(true) => {
                    unfinished.push(id);
                    duplicates.push(id.clone());
                }
                Err(err) => {
                    crate::mlog!(Level::Warn, "chat", "sign-in {id}: {err:#}");
                    // Not an account of its own. The next start tries again.
                    unfinished.push(id);
                }
            }
        }
        // Not while the others are still compared with what is here. It may take
        // long to find out that there is no network.
        for id in duplicates {
            let chats = chats.clone();
            tokio::spawn(async move {
                if let Err(err) = chats.end_duplicate(&id).await {
                    crate::mlog!(Level::Warn, "chat", "sign-in {id}: {err:#}");
                }
            });
        }
        for id in chats.accounts.list()? {
            if unfinished.contains(&&id) {
                continue;
            }
            if let Err(err) = chats.open(&id).await {
                crate::mlog!(Level::Warn, "chat", "account {id}: {err:#}");
            }
        }
        Ok(chats)
    }

    /// End a session that an account here has no use for. If the service can't be
    /// told, the next start tries again.
    async fn end_duplicate(&self, id: &str) -> Result<()> {
        let (service, store) = self.accounts.open_account(id)?;
        let (adapter, _) = self.services.adapter(&service, &store)?;
        if let Err(err) = adapter.sign_out().await
            // Somebody else may have ended it.
            && !adapter.is_signed_out(&err)
        {
            return Err(err);
        }
        drop((adapter, store));
        self.accounts.remove(id)
    }

    /// Finish what [`Chats::join`] began before Meron went away. True if it is a
    /// second session of an account whose first still works.
    fn finish_joining(&self, id: &str) -> Result<bool> {
        let (service, store) = self.accounts.open_account(id)?;
        let adding = store.meta(ADDING)?.unwrap_or_default();
        let account = match store.meta(JOINS)? {
            Some(account) => account,
            None if adding.is_empty() => return Ok(false),
            None if adding == DUPLICATE => return Ok(true),
            // Signed in, but nobody was told.
            None => match self.same_person(id, &service, &store)? {
                // The session it has still works, and what is on its way to
                // that would be lost with it.
                Some(account) if !adding.split(' ').any(|ended| ended == account) => {
                    store.set_meta(ADDING, DUPLICATE)?;
                    return Ok(true);
                }
                Some(account) => {
                    store.set_meta(JOINS, &account)?;
                    account
                }
                None => {
                    store.set_meta(ADDING, "")?;
                    return Ok(false);
                }
            },
        };
        if self.accounts.list()?.contains(&account) {
            let (_, old) = self.accounts.open_account(&account)?;
            let (adapter, _) = self.services.adapter(&service, &store)?;
            old.adopt_session(&store, id, |space| adapter.is_session(space))?;
        }
        drop(store);
        self.accounts.remove(id)?;
        Ok(false)
    }

    /// The accounts that were signed out elsewhere.
    async fn ended(&self) -> Vec<String> {
        let running: Vec<_> = self
            .running()
            .iter()
            .map(|(id, account)| (id.clone(), account.clone()))
            .collect();
        let mut ended = Vec::new();
        for (id, account) in running {
            let runtime = account.runtime.read().await;
            if runtime
                .as_ref()
                .is_some_and(|runtime| runtime.is_signed_out())
            {
                ended.push(id);
            }
        }
        ended
    }

    /// Another account here that is the same person's.
    fn same_person(
        &self,
        id: &str,
        service: &str,
        store: &Arc<ChatStore>,
    ) -> Result<Option<String>> {
        let (adapter, signed_in) = self.services.adapter(service, store)?;
        let Some(identity) = adapter.identity()?.filter(|_| signed_in) else {
            return Ok(None);
        };
        for other in self.accounts.list()? {
            if other == id {
                continue;
            }
            let (its_service, store) = self.accounts.open_account(&other)?;
            // Not another that nobody knows about yet.
            let pending = store.meta(ADDING)?.is_some_and(|adding| !adding.is_empty());
            if its_service == service
                && !pending
                && let Ok((adapter, _)) = self.services.adapter(service, &store)
                && matches!(adapter.identity(), Ok(Some(known)) if known == identity)
            {
                return Ok(Some(other));
            }
        }
        Ok(None)
    }

    async fn open(&self, id: &str) -> Result<()> {
        let (service, store) = self.accounts.open_account(id)?;
        // Before anyone can read them.
        store.remove_expired(now_ms())?;
        store.sweep_files()?;
        match self.services.adapter(&service, &store) {
            Ok((adapter, true)) => self.run(id, service, store, Ok(adapter), None).await,
            // Signing in was cut short, so there is nothing in it yet.
            Ok((adapter, false)) => {
                drop((adapter, store));
                self.accounts.remove(id)
            }
            Err(err) => self.run(id, service, store, Err(err), None).await,
        }
    }

    /// With `heard`, whatever listened to the account before goes on doing so.
    async fn run(
        &self,
        id: &str,
        service: String,
        store: Arc<ChatStore>,
        adapter: Result<Arc<dyn ChatAdapter>>,
        heard: Option<Arc<Listening>>,
    ) -> Result<()> {
        let paused = is_set(&store, PAUSED)?;
        let asleep = self.asleep.load(Ordering::SeqCst);
        let muted = watch::Sender::new(is_set(&store, MUTED)?);
        // Before it runs, to miss nothing.
        let listen = {
            let (id, listener) = (id.to_string(), self.listener.clone());
            let changes = listen(
                id.clone(),
                store.clone(),
                store.subscribe(),
                listener.clone(),
            );
            let arrivals = announce(
                id,
                store.clone(),
                store.subscribe(),
                muted.subscribe(),
                listener,
            );
            async { tokio::join!(changes, arrivals) }
        };
        // For while there is no adapter to say it.
        if let Ok(adapter) = &adapter
            && let Some(name) = adapter.name()?
        {
            store.set_meta(NAME, &name)?;
        }
        let mut identity = None;
        let (adapter, runtime, problem) = match adapter {
            Ok(adapter) if paused || asleep => {
                identity = adapter.identity()?;
                (None, None, String::new())
            }
            Ok(adapter) => {
                let runtime = AccountRuntime::start(store.clone(), adapter.clone()).await?;
                (Some(adapter), Some(runtime), String::new())
            }
            Err(err) => (None, None, format!("{err:#}")),
        };
        // Only now that nothing can fail: they would go on without an account.
        let listening = heard.unwrap_or_else(|| {
            let task = tokio::spawn(listen).abort_handle();
            Arc::new(Listening { task, muted })
        });
        let picture = adapter.clone().map(|adapter| {
            let (id, listener) = (id.to_string(), self.listener.clone());
            let store = store.clone();
            tokio::spawn(async move {
                tokio::join!(
                    follow_picture(id, store.clone(), adapter.clone(), listener),
                    fetch_wanted(store, adapter),
                );
            })
        });
        let expiring = match runtime {
            Some(_) => None,
            None => Some(tokio::spawn(expire(store.clone())).abort_handle()),
        };
        let account = Account {
            service,
            store,
            runtime: RwLock::new(runtime),
            adapter,
            paused,
            identity,
            problem,
            leaving: AtomicUsize::new(0),
            put_off: AtomicBool::new(false),
            listening,
            picture: Mutex::new(picture),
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

    fn sign_ins(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Attempt, Instant)>> {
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
            let adapter = account.adapter.as_ref();
            let can_download = adapter.is_some_and(|adapter| adapter.can_download());
            let offers = adapter.map(|adapter| adapter.offers()).unwrap_or_default();
            let trust = adapter.map_or(Trust::None, |adapter| adapter.trust());
            let locked = adapter.is_some_and(|adapter| adapter.is_locked());
            let (problem, signed_out) = match &*account.runtime.read().await {
                Some(runtime) => (runtime.problem(), runtime.is_signed_out()),
                None => (account.problem.clone(), false),
            };
            let adapter = account.adapter.clone();
            let store = account.store.clone();
            let of = id.clone();
            let (name, unread, avatar, muted, wallpaper) = tokio::task::spawn_blocking(move || {
                let name = match adapter.map(|adapter| adapter.name()).transpose()? {
                    Some(Some(name)) => name,
                    _ => store.meta(NAME)?.unwrap_or_default(),
                };
                let avatar = picture_key(&store, &of)?;
                anyhow::Ok((
                    name,
                    store.unread_messages()?,
                    avatar,
                    is_set(&store, MUTED)?,
                    // One from a newer version isn't worth failing for.
                    store
                        .meta(WALLPAPER)?
                        .and_then(|json| serde_json::from_str(&json).ok()),
                ))
            })
            .await??;
            infos.push(AccountInfo {
                id,
                service: account.service.clone(),
                name,
                unread,
                problem,
                signed_out,
                muted,
                paused: account.paused,
                can_download,
                offers,
                trust,
                locked,
                avatar,
                wallpaper,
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

    /// An error if the account is paused, for what only the service can do.
    pub fn refuse_paused(&self, account: &str) -> Result<()> {
        if self.account(account)?.paused {
            bail!(IS_PAUSED);
        }
        Ok(())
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
        self.while_running(account, async |runtime| {
            runtime.load_history(conversation, before, limit).await
        })
        .await
    }

    /// Fetch a thread, by its name.
    pub async fn load_thread(&self, account: &str, conversation: &str, thread: &str) -> Result<()> {
        self.while_running(account, async |runtime| {
            runtime.load_thread(conversation, thread).await
        })
        .await
    }

    /// Returns the chat it is about, if there is one to show.
    pub async fn act(&self, account: &str, action: Action) -> Result<Option<i64>> {
        let act = async |runtime: &AccountRuntime| runtime.act(action).await;
        match self.while_running(account, act).await? {
            Some(conversation) => self.store(account)?.conversation_id(&conversation),
            None => Ok(None),
        }
    }

    /// Tell the others in a chat that this account is writing, or has stopped.
    /// Nothing depends on whether that works.
    pub async fn typing(&self, id: &str, conversation: &str, active: bool) {
        let tell = self.while_running(id, async |runtime| {
            runtime.typing(conversation, active).await
        });
        let told = tokio::time::timeout(TELL_TYPING, tell).await;
        if let Err(err) = told.map_err(anyhow::Error::from).flatten() {
            crate::mlog!(Level::Debug, "chat", "telling about typing: {err:#}");
        }
    }

    /// Whether messages there can have links and quotes in them.
    pub fn has_blocks(&self, account: &str) -> Result<bool> {
        let account = self.account(account)?;
        Ok(account
            .adapter
            .as_ref()
            .is_some_and(|adapter| adapter.offers().blocks))
    }

    /// Whether its service forwards messages itself.
    pub fn forwards(&self, account: &str) -> Result<bool> {
        let account = self.account(account)?;
        let adapter = account.adapter.as_ref();
        Ok(adapter.is_some_and(|adapter| adapter.offers().forward))
    }

    pub fn offers(&self, account: &str) -> Result<Offers> {
        let account = self.account(account)?;
        let adapter = account.adapter.as_ref();
        Ok(adapter.map_or(Offers::default(), |adapter| adapter.offers()))
    }

    /// Whether its service has to be asked what links lead to.
    pub fn looks_up_links(&self, account: &str) -> Result<bool> {
        let account = self.account(account)?;
        let adapter = account.adapter.as_ref();
        Ok(adapter.is_some_and(|adapter| adapter.looks_up_links()))
    }

    /// Whom to mention in a chat for what was typed so far, each with what to
    /// type for them.
    pub async fn members(
        &self,
        id: &str,
        chat: i64,
        typed: &str,
    ) -> Result<Vec<(Member, String, bool)>> {
        self.refuse_paused(id)?;
        let account = self.account(id)?;
        let store = account.store.clone();
        let (conversation, recent) = tokio::task::spawn_blocking(move || {
            let row = store.conversation(chat)?.context("The chat is gone")?;
            anyhow::Ok((row.remote_id, members::from_senders(&store, chat)?))
        })
        .await??;
        let me = match &account.adapter {
            Some(adapter) => adapter.identity()?,
            None => None,
        };
        let suggest = |all: &[Member]| {
            let found = members::matching(all, &recent, typed, me.as_deref()).into_iter();
            found
                .map(|member| {
                    let (text, enough) = members::written(&member, all);
                    (member, text, enough)
                })
                .collect()
        };
        let known = || self.members.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(all) = known().get(id, &conversation) {
            return Ok(suggest(all));
        }
        let ask = self.while_running(id, async |runtime| {
            runtime.members(&conversation, typed, false).await
        });
        let answer = tokio::time::timeout(members::PATIENCE, ask).await;
        Ok(match answer.map_err(anyhow::Error::from).flatten() {
            Ok((all, true)) => {
                let found = suggest(&all);
                known().put(id, &conversation, all, false);
                found
            }
            Ok((some, false)) => suggest(&some),
            Err(err) => {
                crate::mlog!(
                    crate::log::Level::Warn,
                    "chat",
                    "asking who is in a chat: {err:#}"
                );
                let found = suggest(&recent);
                known().put(id, &conversation, recent.clone(), true);
                found
            }
        })
    }

    /// Who is in a chat, of those `typed` may mean.
    pub async fn everybody(&self, id: &str, chat: i64, typed: &str) -> Result<ChatMembers> {
        self.refuse_paused(id)?;
        let account = self.account(id)?;
        let store = account.store.clone();
        let find = move || store.conversation(chat)?.context("The chat is gone");
        let conversation = tokio::task::spawn_blocking(find).await??.remote_id;
        let me = match &account.adapter {
            Some(adapter) => adapter.identity()?,
            None => None,
        };
        let typed = typed.trim();
        let ask = self.while_running(id, async |runtime| {
            runtime.members(&conversation, typed, true).await
        });
        let answer = tokio::time::timeout(LIST_MEMBERS, ask).await;
        let (all, complete) = answer.context("The service took too long to answer")??;
        let store = account.store.clone();
        let (id, typed) = (id.to_string(), typed.to_string());
        let shown = move || {
            let found = members::listed(all, &typed, me.as_deref()).into_iter();
            let members = found.map(|member| {
                Ok(ChatMember {
                    is_self: Some(&*member.id) == me.as_deref(),
                    avatar: super::view::known_avatar(&store, &id, &member.id)?,
                    id: String::new(),
                    text: String::new(),
                    actor: member.id,
                    name: member.name,
                    handle: member.handle,
                })
            });
            let members = members.collect::<Result<Vec<_>>>()?;
            Ok(ChatMembers { members, complete })
        };
        tokio::task::spawn_blocking(shown).await?
    }

    /// The chat with somebody, begun if there is none.
    pub async fn write_to(&self, id: &str, actor: String) -> Result<i64> {
        self.refuse_paused(id)?;
        if let Some(adapter) = &self.account(id)?.adapter
            && adapter.identity()?.as_ref() == Some(&actor)
        {
            bail!("That is you.");
        }
        let chat = self.act(id, Action::WriteTo { actor }).await?;
        chat.context("The chat isn't there yet")
    }

    pub async fn verify(&self, account: &str, input: VerifyInput) -> Result<VerifyStep> {
        self.while_running(account, async |runtime| runtime.verify(input).await)
            .await
    }

    /// Do something with a connected account, until it is removed or paused.
    async fn while_running<T>(
        &self,
        account: &str,
        work: impl AsyncFnOnce(&AccountRuntime) -> Result<T>,
    ) -> Result<T> {
        self.refuse_paused(account)?;
        let account = self.account(account)?;
        let mut closing = account.closing.subscribe();
        let work = async {
            let runtime = account.runtime.read().await;
            let runtime = runtime.as_ref().context("the account isn't connected")?;
            work(runtime).await
        };
        tokio::select! {
            done = work => done,
            _ = closing.wait_for(|closing| *closing) => bail!(account.why_closed()),
        }
    }

    /// Fetch a message's file unless it is here, and say what windows find it
    /// under.
    pub async fn download(
        &self,
        id: &str,
        message: i64,
        index: usize,
        file: &str,
    ) -> Result<String> {
        let account = self.account(id)?;
        let store = &account.store;
        let row = store.message(message)?.context("The message is gone")?;
        let media = row
            .content
            .files()
            .nth(index)
            .context("no such attachment")?;
        if source_id(media) != file {
            bail!("The file was replaced by another");
        }
        let key = file_key(store, id, message, media);
        if !key.is_empty() {
            return Ok(key);
        }
        let one = {
            let mut fetching = self.fetching.lock().unwrap();
            fetching.retain(|_, one| one.strong_count() > 0);
            let known = fetching
                .entry((id.into(), message, file.into()))
                .or_default();
            known.upgrade().unwrap_or_else(|| {
                let one = Arc::default();
                *known = Arc::downgrade(&one);
                one
            })
        };
        let _only = one.lock().await;
        let key = file_key(store, id, message, media);
        if !key.is_empty() {
            return Ok(key);
        }
        self.refuse_paused(id)?;
        let conversation = store
            .conversation(row.conversation_id)?
            .context("The chat is gone")?;
        // One being forwarded is only where it was so far.
        let (conversation, target) = match (row.refs.first(), row.content.original()) {
            (Some(target), _) => (&conversation.remote_id, target),
            (None, Some(original)) => (&original.conversation, &original.message),
            (None, None) => bail!("The file is gone"),
        };
        let adapter = account
            .adapter
            .clone()
            .context("the account isn't connected")?;
        let mut closing = account.closing.subscribe();
        let to = Unfinished(store.new_download()?);
        let fetch = async {
            let _turn = self.downloads.acquire().await?;
            adapter.download(conversation, target, media, &to.0).await
        };
        tokio::select! {
            fetched = fetch => fetched?,
            _ = closing.wait_for(|closing| *closing) => bail!(account.why_closed()),
        }
        store.keep_download(message, media, &to.0)?;
        store.notify(ChatEvent::Changed(vec![row.conversation_id]));
        Ok(file_key(store, id, message, media))
    }

    /// Begin adding an account. Returns what to call the attempt in
    /// [`Chats::continue_sign_in`].
    pub async fn begin_sign_in(&self, service: &str) -> Result<(String, AuthStep)> {
        if !self.services().contains(&service) {
            bail!("this build of Meron doesn't support {service}");
        }
        let (id, store) = self.accounts.create(service)?;
        store.set_meta(ADDING, &format!("for {}", self.ended().await.join(" ")))?;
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
        self.sign_ins()
            .insert(id.clone(), (attempt.clone(), Instant::now()));
        let mut slot = attempt.lock().await;
        self.finish_if_done(&id, &mut slot, step).await
    }

    /// Returns the attempt's name again or, once done, the account's id.
    pub async fn continue_sign_in(&self, id: &str, input: AuthInput) -> Result<(String, AuthStep)> {
        let attempt = self.sign_ins().get_mut(id).map(|(attempt, heard)| {
            *heard = Instant::now();
            attempt.clone()
        });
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
            sign_in.store.set_meta(ADDING, "")?;
            let SignIn {
                service,
                store,
                adapter,
            } = sign_in;
            self.run(id, service, store, Ok(adapter), None).await?;
            return Ok((id.into(), step));
        };
        // It may have been connected anew since signing in began, and not have
        // found out again.
        let adding = sign_in.store.meta(ADDING)?.unwrap_or_default();
        let runtime = account.runtime.read().await;
        let ended = adding.split(' ').any(|ended| ended == known)
            || runtime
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
            let known = match &account.adapter {
                Some(adapter) => adapter.identity().ok().flatten(),
                None => account.identity.clone(),
            };
            account.service == service && known.as_deref() == Some(identity)
        });
        found.map(|(id, account)| (id.clone(), account.clone()))
    }

    /// Whether to leave out notifications of an account. Muting also takes away
    /// those that are there.
    pub async fn set_muted(&self, id: &str, muted: bool) -> Result<()> {
        let _adding = self.adding.lock().await;
        let account = self.account(id)?;
        set(&account.store, MUTED, muted)?;
        account
            .listening
            .muted
            .send_if_modified(|now| std::mem::replace(now, muted) != muted);
        self.changed(id);
        Ok(())
    }

    /// Pick the background of an account's chats.
    pub async fn set_wallpaper(&self, id: &str, wallpaper: &ChatWallpaper) -> Result<()> {
        let _adding = self.adding.lock().await;
        let account = self.account(id)?;
        account
            .store
            .set_meta(WALLPAPER, &serde_json::to_string(wallpaper)?)?;
        self.changed(id);
        Ok(())
    }

    /// Disconnect an account, or connect it again. Meanwhile everything in it
    /// stays, and what was still being sent waits.
    pub async fn set_paused(&self, id: &str, paused: bool) -> Result<()> {
        let _adding = self.adding.lock().await;
        let account = self.account(id)?;
        if account.paused == paused {
            return Ok(());
        }
        if account.leaving.load(Ordering::SeqCst) > 0 {
            bail!("The account is being signed out");
        }
        // From here on, that is how the next start finds it.
        set(&account.store, PAUSED, paused)?;
        account.listening.task.abort();
        self.restart(id, account, None).await?;
        if paused {
            // Whoever knew which messages were announced is gone.
            self.settled(id);
        }
        Ok(())
    }

    /// Let go of every connection, or take them up again, for an app that isn't
    /// on screen. Unlike pausing, it is not for the user to know: what they ask
    /// for meanwhile is kept, and done later.
    pub async fn set_asleep(&self, asleep: bool) {
        let _adding = self.adding.lock().await;
        if self.asleep.swap(asleep, Ordering::SeqCst) == asleep {
            return;
        }
        self.restart_all().await;
    }

    /// Have the accounts connect anew whenever the app's proxy is another one:
    /// connections made before go on past it. The changes are
    /// [`crate::proxy::changes`] from before the accounts were started.
    pub fn follow_proxy(
        self: &Arc<Self>,
        mut changes: tokio::sync::watch::Receiver<Option<crate::proxy::ProxyConfig>>,
    ) {
        let chats = Arc::downgrade(self);
        tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                let Some(chats) = chats.upgrade() else {
                    return;
                };
                let _adding = chats.adding.lock().await;
                // Otherwise they do once they are woken.
                if !chats.asleep.load(Ordering::SeqCst) {
                    chats.restart_all().await;
                }
            }
        });
    }

    /// For who holds `adding`.
    async fn restart_all(&self) {
        let accounts: Vec<_> = {
            let running = self.running();
            running
                .iter()
                .map(|(id, account)| (id.clone(), account.clone()))
                .collect()
        };
        let restarts = accounts.into_iter().map(|(id, account)| async move {
            // One being signed out needs its connection to say so.
            if account.paused {
                return;
            }
            if account.leaving.load(Ordering::SeqCst) > 0 {
                account.put_off.store(true, Ordering::SeqCst);
                return;
            }
            let heard = Some(account.listening.clone());
            if let Err(err) = self.restart(&id, account, heard).await {
                crate::mlog!(Level::Warn, "chat", "account {id}: {err:#}");
            }
        });
        futures::future::join_all(restarts).await;
    }

    /// Wait until everything the user sent has gone out, or for `limit`. What an
    /// account can't send for now, being paused or signed out, isn't waited for.
    pub async fn sends_done(&self, limit: Duration) {
        let waiting = async || {
            let accounts: Vec<_> = self.running().values().cloned().collect();
            let mut stores = Vec::new();
            for account in accounts {
                let runtime = account.runtime.read().await;
                if runtime.as_ref().is_some_and(|one| !one.is_signed_out()) {
                    stores.push(account.store.clone());
                }
            }
            let waiting = tokio::task::spawn_blocking(move || {
                let mut stores = stores.iter();
                stores.any(|store| store.has_sends().unwrap_or(false))
            });
            waiting.await.unwrap_or(false)
        };
        let done = async {
            while waiting().await {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        let _ = tokio::time::timeout(limit, done).await;
    }

    /// Take the account down and set it up as it is to be now.
    async fn restart(
        &self,
        id: &str,
        account: Arc<Account>,
        heard: Option<Arc<Listening>>,
    ) -> Result<()> {
        let store = account.store.clone();
        let service = account.service.clone();
        account.closing.send_replace(true);
        account.stop_picture().await;
        let runtime = account.runtime.write().await.take();
        let stopped = async {
            if let Some(runtime) = runtime {
                runtime.stop().await?;
            }
            // Nor may a send on its way out go on beside the next run.
            let _turn = store.private_turn.clone().lock_owned().await;
            anyhow::Ok(())
        };
        if let Err(err) = stopped.await {
            crate::mlog!(Level::Warn, "chat", "account {id}: stopping: {err:#}");
        }
        drop(account);
        let adapter = self.services.adapter(&service, &store);
        let adapter = adapter.map(|(adapter, _)| adapter);
        self.run(id, service, store, adapter, heard).await
    }

    /// No notification of an account is worth showing any more.
    fn settled(&self, account: &str) {
        (self.listener)(News::Settled {
            account: account.into(),
            chat: 0,
            left: Vec::new(),
            until: 0,
        });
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
        // Whoever knew which messages were announced goes with the account.
        self.settled(known);
        account.stop_picture().await;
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
            self.run(known, service, store, problem, None).await?;
            return Err(err);
        }
        drop((account, adapter, new));
        if let Err(err) = self.accounts.remove(id) {
            crate::mlog!(Level::Warn, "chat", "sign-in {id}: {err:#}");
        }
        let adapter = self.services.adapter(&service, &store);
        let adapter = adapter.map(|(adapter, _)| adapter);
        self.run(known, service, store, adapter, None).await
    }

    /// Give up on adding an account, leaving nothing of it.
    pub async fn cancel_sign_in(&self, id: &str) -> Result<()> {
        let Some((attempt, _)) = self.sign_ins().remove(id) else {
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

    /// Give up on the sign-ins not heard of for `idle`, as when the page they
    /// were on was closed.
    pub async fn expire_sign_ins(&self, idle: Duration) {
        let given_up: Vec<String> = self
            .sign_ins()
            .iter()
            // One with a step on its way is not idle.
            .filter(|(_, (attempt, heard))| heard.elapsed() >= idle && attempt.try_lock().is_ok())
            .map(|(id, _)| id.clone())
            .collect();
        for id in given_up {
            if let Err(err) = self.cancel_sign_in(&id).await {
                crate::mlog!(Level::Warn, "chat", "sign-in {id}: {err:#}");
            }
        }
    }

    /// End the account's session and remove everything stored for it. When the
    /// service can't be told, that is an error unless `anyway`: the session
    /// would stay open there.
    pub async fn sign_out(&self, id: &str, anyway: bool) -> Result<()> {
        let (account, leaving) = {
            // Not while it is being paused or resumed.
            let _adding = self.adding.lock().await;
            let account = self.account(id)?;
            account.leaving.fetch_add(1, Ordering::SeqCst);
            (account.clone(), Leaving(account))
        };
        let told = match &account.adapter {
            Some(adapter) => adapter.sign_out().await,
            // Paused or asleep, it connects for this only.
            None if account.problem.is_empty() => {
                match self.services.adapter(&account.service, &account.store) {
                    Ok((adapter, _)) => adapter.sign_out().await,
                    Err(err) => Err(err),
                }
            }
            None => Err(anyhow::anyhow!("{}", account.problem)),
        };
        if let Err(err) = told {
            if !anyway {
                let _adding = self.adding.lock().await;
                drop(leaving);
                let stays = account.leaving.load(Ordering::SeqCst) == 0
                    && self
                        .account(id)
                        .is_ok_and(|now| Arc::ptr_eq(&now, &account));
                if stays && account.put_off.load(Ordering::SeqCst) {
                    let heard = Some(account.listening.clone());
                    if let Err(err) = self.restart(id, account, heard).await {
                        crate::mlog!(Level::Warn, "chat", "account {id}: {err:#}");
                    }
                }
                return Err(err);
            }
            crate::mlog!(Level::Warn, "chat", "account {id}: signing out: {err:#}");
        }
        let _adding = self.adding.lock().await;
        if !Arc::ptr_eq(&account, &self.account(id)?) {
            bail!("the account was just signed in to again");
        }
        account.closing.send_replace(true);
        account.stop_picture().await;
        let runtime = account.runtime.write().await.take();
        if let Some(runtime) = runtime {
            runtime.stop().await?;
        }
        self.running().remove(id);
        drop((leaving, account));
        let removed = self.accounts.remove(id);
        self.changed(id);
        self.settled(id);
        removed
    }
}

fn is_set(store: &ChatStore, key: &str) -> Result<bool> {
    Ok(store.meta(key)?.is_some_and(|value| !value.is_empty()))
}

fn set(store: &ChatStore, key: &str, on: bool) -> Result<()> {
    store.set_meta(key, if on { "1" } else { "" })
}

/// Keep the account's own picture as it is on the service.
async fn follow_picture(
    account: String,
    store: Arc<ChatStore>,
    adapter: Arc<dyn ChatAdapter>,
    listener: Listener,
) {
    let mut again = PICTURE_AGAIN;
    loop {
        let wait = match update_picture(&store, &*adapter).await {
            Ok(changed) => {
                if changed {
                    listener(News::Changed {
                        account: account.clone(),
                        chats: Vec::new(),
                    });
                }
                again = PICTURE_AGAIN;
                PICTURE_EVERY
            }
            // Signing in again starts this anew.
            Err(err) if adapter.is_signed_out(&err) => return,
            Err(err) => {
                crate::mlog!(Level::Debug, "chat", "account {account}: picture: {err:#}");
                let wait = again;
                again = (again * 2).min(PICTURE_AGAIN_AT_MOST);
                wait
            }
        };
        // Or as soon as the service says so.
        let _ = tokio::time::timeout(wait, store.own_picture.notified()).await;
    }
}

/// Whether it is another one now.
async fn update_picture(store: &Arc<ChatStore>, adapter: &dyn ChatAdapter) -> Result<bool> {
    let known = store.picture_id()?;
    match adapter.picture(&known).await? {
        Picture::Same => return Ok(false),
        Picture::Without if known.is_empty() => return Ok(false),
        Picture::Without => store.set_picture(None)?,
        Picture::New { id, image } => store.set_picture(Some((&id, &image)))?,
    }
    Ok(true)
}

/// Fetch what windows show and isn't here, until the account is signed out.
async fn fetch_wanted(store: Arc<ChatStore>, adapter: Arc<dyn ChatAdapter>) {
    store.wants.restart();
    let wants = futures::stream::unfold(&store.wants, |wants| async move {
        Some((wants.next().await, wants))
    });
    // Ends with an error once the account is signed out. The rest waits for it
    // to be signed in again.
    let _ = wants
        .map(Ok::<Want, ()>)
        .try_for_each_concurrent(LOOKUPS, |want| async {
            let Err(err) = look_up(&store, &*adapter, &want).await else {
                return Ok(());
            };
            // Without the error, which can say what was written or whom the
            // user knows.
            let what = match want {
                Want::Picture(_) => "picture",
                Want::Preview { .. } => "link",
            };
            crate::mlog!(Level::Debug, "chat", "looking up a {what} failed");
            store.wants.failed(want);
            match adapter.is_signed_out(&err) {
                true => Err(()),
                false => Ok(()),
            }
        })
        .await;
}

async fn look_up(store: &ChatStore, adapter: &dyn ChatAdapter, want: &Want) -> Result<()> {
    match want {
        Want::Picture(name) => {
            // First, so that whatever is said from here on counts as newer.
            let version = store.picture_version(name)?;
            let (source, known) = store.picture_source(name)?;
            let found = match source.as_deref() {
                Some("") => Picture::Without,
                source => adapter.picture_of(name, source, &known).await?,
            };
            let changed = store.keep_picture(name, source.as_deref(), version, found)?;
            let chats = store.wants.finish(want);
            // The service may have said meanwhile that it is another one.
            let (source, here) = store.picture_source(name)?;
            if source != Some(here) {
                for chat in &chats {
                    store.want(want.clone(), *chat, true);
                }
            }
            if changed {
                store.changed(chats);
            }
        }
        Want::Preview { message, url } => {
            if let Some(row) = store.message(*message)?
                && let Some(chat) = store.conversation(row.conversation_id)?
                // It may have been edited since.
                && link_to_look_up(&row.content).as_ref() == Some(url)
            {
                let target = row.refs.first().context("the message isn't sent yet")?;
                let found = adapter.preview(&chat.remote_id, target, url).await?;
                let preview = found.unwrap_or_else(|| LinkPreview::nothing(url));
                store.keep_preview(*message, url, preview)?;
            }
            store.wants.finish(want);
        }
    }
    Ok(())
}

/// Tell of messages that come in and stay unread, and when they were read.
async fn announce(
    account: String,
    store: Arc<ChatStore>,
    mut events: broadcast::Receiver<ChatEvent>,
    mut muted: watch::Receiver<bool>,
    listener: Listener,
) {
    use broadcast::error::RecvError;
    // By chat: what the user was told of.
    let mut told: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    // By chat: the newest unread message there was as this began, which the
    // user may have been told of before.
    let mut earlier = store.newest_news().unwrap_or_default();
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
                    Err(RecvError::Lagged(_)) => told.keys().chain(earlier.keys()).copied().collect(),
                    Err(RecvError::Closed) => return,
                    Ok(_) => continue,
                };
                for chat in changed {
                    if let Some(&until) = earlier.get(&chat)
                        && !store.is_news(until).unwrap_or(true)
                    {
                        earlier.remove(&chat);
                        listener(News::Settled {
                            account: account.clone(),
                            chat,
                            left: told.get(&chat).cloned().unwrap_or_default(),
                            until,
                        });
                    }
                    let Some(ids) = told.get_mut(&chat) else {
                        continue;
                    };
                    let before = ids.len();
                    let until = ids.iter().copied().max().unwrap_or(0);
                    ids.retain(|id| store.is_news(*id).unwrap_or(true));
                    // One that is on screen may be read, or deleted.
                    if ids.len() < before {
                        listener(News::Settled {
                            account: account.clone(),
                            chat,
                            left: ids.clone(),
                            until,
                        });
                    }
                    if ids.is_empty() {
                        told.remove(&chat);
                    }
                }
            }
            changed = muted.changed() => {
                if changed.is_err() {
                    return;
                }
                // Those on screen go, and are not counted again later. Nor does
                // unmuting bring up what came before. It may have been muted
                // and unmuted since this last looked.
                told.clear();
                earlier.clear();
                arrived.clear();
                due = None;
                listener(News::Settled {
                    account: account.clone(),
                    chat: 0,
                    left: Vec::new(),
                    until: 0,
                });
            }
            () = wait => {
                due = None;
                if *muted.borrow() || is_set(&store, PAUSED).unwrap_or(false) {
                    arrived.clear();
                    continue;
                }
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
        can_send: row.capabilities.send && row.joined && !row.requested,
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
